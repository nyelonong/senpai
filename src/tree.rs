//! What Git will store for the reviewed files. A review and its commit put the
//! files into an index in the same way, so the approval can name the tree that
//! the commit must have.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::error::{os_error, Error, Result};
use crate::git::{self, Git, GitWith};
use crate::os;
use crate::pystr::PyStr;
use crate::request::encode_path;
use crate::snapshot::{absolute_path, is_reviewed, raw_changes, StatusEntry};

const PATHS_PER_CALL: usize = 500;

pub fn line(output: &[u8]) -> String {
    String::from_utf8_lossy(output).trim_end_matches(['\n', '\r']).to_string()
}

fn call_with_paths(git: &dyn Git, root: &[u8], command: &[&str], paths: &[Vec<u8>]) -> Result<()> {
    for paths in paths.chunks(PATHS_PER_CALL) {
        let mut args = git::args(command);
        args.push("--".into());
        args.extend(paths.iter().map(|path| os::os_string(path.clone())));
        git.run(root, &args, &[0])?;
    }
    Ok(())
}

/// Puts the files, given as `(path, old path)`, into the index and returns the tree of the whole index.
pub fn write<'a>(git: &dyn Git, root: &[u8], files: impl Iterator<Item = (&'a PyStr, Option<&'a PyStr>)>) -> Result<String> {
    let (mut gone, mut present) = (Vec::new(), Vec::new());
    for (path, old) in files {
        // A file that is back at the old path of a rename is a change nobody
        // reviewed, unless it has its own entry, so only an absent one is staged.
        if let Some(old) = old {
            if fs::symlink_metadata(os::os_path(&absolute_path(root, old)?)).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
                gone.push(encode_path(old)?);
            }
        }
        present.push(encode_path(path)?);
    }
    call_with_paths(git, root, &["update-index", "--force-remove"], &gone)?;
    call_with_paths(git, root, &["update-index", "--add", "--remove", "--replace"], &present)?;
    Ok(line(&git::run(git, root, &["write-tree"])?))
}

/// An index file and when it was written. Git takes an entry for unchanged by
/// its time stamp only when the index is newer, so a copy must keep the time.
pub struct IndexCopy(Option<(Vec<u8>, SystemTime)>);

impl IndexCopy {
    pub fn read(path: &[u8]) -> Result<Self> {
        let failed = |e: std::io::Error| Error::Other(os_error(&e, Some(path)));
        let mut file = match fs::File::open(os::os_path(path)) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(IndexCopy(None)),
            Err(e) => return Err(failed(e)),
        };
        let written = file.metadata().and_then(|m| m.modified()).map_err(failed)?;
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(failed)?;
        Ok(IndexCopy(Some((data, written))))
    }

    pub fn write(&self, path: &[u8]) -> Result<()> {
        let outcome = match &self.0 {
            Some((data, written)) => fs::File::create(os::os_path(path)).and_then(|mut file| {
                file.write_all(data)?;
                file.set_modified(*written)
            }),
            None => match fs::remove_file(os::os_path(path)) {
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                other => other,
            },
        };
        outcome.map_err(|e| Error::Other(os_error(&e, Some(path))))
    }
}

/// A folder that no other user can read. It is gone when this is dropped.
pub struct PrivateFolder(pub PathBuf);

impl PrivateFolder {
    pub fn create(prefix: &str) -> Result<Self> {
        // Git answers with paths without links, and those are compared with this one.
        let temporary = std::env::temp_dir();
        let temporary = fs::canonicalize(&temporary).map_err(|e| Error::Other(os_error(&e, Some(&os::path_bytes(&temporary)))))?;
        let path = temporary.join(format!("{prefix}{}", os::uuid4_hex()));
        create_folder(&path)?;
        Ok(PrivateFolder(path))
    }
}

impl Drop for PrivateFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Git's syntax for a path in a list that `:` separates.
fn quoted(path: &[u8]) -> Vec<u8> {
    let mut out = vec![b'"'];
    for &byte in path {
        if matches!(byte, b'"' | b'\\') {
            out.push(b'\\');
        }
        out.push(byte);
    }
    out.push(b'"');
    out
}

/// The tree that a commit of the reviewed files will have. Its new objects are
/// in a private folder until this is dropped, and the repository stays as it is.
pub struct PlannedTree {
    pub id: String,
    pub changes: BTreeMap<PyStr, StatusEntry>,
    pub git: GitWith,
    _folder: PrivateFolder,
}

impl PlannedTree {
    pub fn build(git: &dyn Git, root: &[u8], baseline: &str, entries: &[StatusEntry]) -> Result<Self> {
        let paths = git::run(git, root, &["rev-parse", "--path-format=absolute", "--git-path", "index", "--git-path", "objects"])?;
        let [index, objects, b""] = paths.split(|&b| b == b'\n').collect::<Vec<_>>()[..] else {
            return Err(Error::Git("Git gave no clear path for its index and its objects".into()));
        };
        let folder = PrivateFolder::create("senpai-tree-")?;
        let inside = |name: &str| folder.0.join(name);
        IndexCopy::read(index)?.write(&os::path_bytes(&inside("index")))?;
        create_folder(&inside("objects"))?;
        let mut alternates = quoted(objects);
        if let Some(more) = std::env::var_os("GIT_ALTERNATE_OBJECT_DIRECTORIES").filter(|more| !more.is_empty()) {
            alternates.push(b':');
            alternates.extend(os::path_bytes(Path::new(&more)));
        }
        // This index and these objects live for a moment, so no hook, no split
        // file beside the real index, no compression and no fsync.
        let mut variables = git::settings(&[
            ("core.hooksPath", "/dev/null".into()),
            ("core.splitIndex", "false".into()),
            ("core.fsmonitor", "false".into()),
            ("core.looseCompression", "0".into()),
            ("core.fsync", "none".into()),
        ]);
        variables.extend([
            (OsString::from("GIT_INDEX_FILE"), inside("index").into_os_string()),
            ("GIT_OBJECT_DIRECTORY".into(), inside("objects").into_os_string()),
            ("GIT_ALTERNATE_OBJECT_DIRECTORIES".into(), os::os_string(alternates)),
        ]);
        let git = GitWith(variables);
        let sides = || entries.iter().map(|e| (&e.path, e.original_path.as_ref()));
        let others: Vec<Vec<u8>> = raw_changes(&git, root, &["--cached", baseline])?
            .iter()
            .filter(|change| !is_reviewed(change, sides()))
            .map(|change| encode_path(&change.path))
            .collect::<Result<_>>()?;
        call_with_paths(&git, root, &["--literal-pathspecs", "reset", "--quiet", baseline], &others)?;
        let id = write(&git, root, sides().zip(entries).filter(|(_, entry)| !entry.staged).map(|(sides, _)| sides))?;
        let changes = raw_changes(&git, root, &[baseline, &id])?.into_iter().map(|change| (change.path.clone(), change)).collect();
        Ok(PlannedTree { id, changes, git, _folder: folder })
    }
}

fn create_folder(path: &Path) -> Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path).map_err(|e| Error::Other(os_error(&e, Some(&os::path_bytes(path)))))
}
