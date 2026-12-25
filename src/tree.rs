//! What Git will store for the reviewed files. A review and its commit put the
//! files into an index in the same way, so the approval can name the tree that
//! the commit must have.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::error::{os_error, Error, Result};
use crate::git::{self, Git, GitWith, PATHS_PER_CALL};
use crate::os;
use crate::pystr::PyStr;
use crate::request::encode_path;
use crate::snapshot::{is_reviewed, non_zero, raw_changes, refuse_conflicts, EntryKind, StatusEntry, Unstaged};

const INDEX_WAIT: Duration = Duration::from_secs(2);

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

fn is_attributes(path: &PyStr) -> bool {
    path.as_wtf8().rsplit(|&byte| byte == b'/').next() == Some(b".gitattributes")
}

fn folders_of(path: &PyStr) -> impl Iterator<Item = PyStr> + '_ {
    let path = path.as_wtf8();
    path.iter().enumerate().filter(|(_, &byte)| byte == b'/').map(|(end, _)| PyStr::from_wtf8_unchecked(path[..end].to_vec()))
}

pub struct Reviewed<'a> {
    pub path: &'a PyStr,
    pub old_path: Option<&'a PyStr>,
    pub unstaged: Unstaged,
}

/// Takes over only what `git status` shows as different between the disk and the index. For
/// all else the index is right and the disk can mislead: an ignored file that left Git is
/// still there, and a file outside a sparse checkout is not.
pub fn stage<'a>(git: &dyn Git, root: &[u8], files: impl Iterator<Item = Reviewed<'a>>) -> Result<()> {
    let (mut gone, mut attributes, mut others) = (Vec::new(), Vec::new(), Vec::new());
    for file in files {
        match (file.unstaged, file.old_path) {
            (Unstaged::No, _) => continue,
            (Unstaged::Deleted, _) => {
                gone.push(encode_path(file.path)?);
                continue;
            }
            (Unstaged::Renamed, Some(old)) => gone.push(encode_path(old)?),
            (Unstaged::Retyped, _) => gone.push(encode_path(file.path)?),
            _ => {}
        }
        if is_attributes(file.path) { &mut attributes } else { &mut others }.push(encode_path(file.path)?);
    }
    // Git converts a file by the .gitattributes in the index when the disk has none that it
    // reads, so what is gone goes first, then the attributes, then the other files.
    call_with_paths(git, root, &["update-index", "--force-remove"], &gone)?;
    for paths in [attributes, others] {
        call_with_paths(git, root, &["update-index", "--add", "--remove", "--replace"], &paths)?;
    }
    Ok(())
}

pub fn write(git: &dyn Git, root: &[u8]) -> Result<String> {
    Ok(line(&git::run(git, root, &["write-tree"])?))
}

pub fn point_submodule(git: &dyn Git, root: &[u8], path: &PyStr, commit: &str) -> Result<()> {
    let mut entry = format!("160000,{commit},").into_bytes();
    entry.extend(encode_path(path)?);
    let mut args = git::args(&["update-index", "--cacheinfo"]);
    args.push(os::os_string(entry));
    git.run(root, &args, &[0]).map(drop)
}

/// The approved tree with other commits for its submodules. It never reads the
/// index of the repository, because another program can write there.
pub fn with_submodules(root: &[u8], tree: &str, commits: &[(&PyStr, &str)]) -> Result<String> {
    let folder = PrivateFolder::create("senpai-tree-")?;
    let git = GitWith(private_index(&folder));
    git::run(&git, root, &["read-tree", tree])?;
    for (path, commit) in commits {
        point_submodule(&git, root, path, commit)?;
    }
    write_ids(&git, root)
}

/// This index lives for a moment, so no hook, no split file beside the real
/// index, no compression and no fsync.
fn private_index(folder: &PrivateFolder) -> git::Variables {
    let mut variables = git::settings(&[
        ("core.hooksPath", "/dev/null".into()),
        ("core.splitIndex", "false".into()),
        ("core.fsmonitor", "false".into()),
        ("core.looseCompression", "0".into()),
        ("core.fsync", "none".into()),
    ]);
    variables.extend([git::as_stored(), ("GIT_INDEX_FILE".into(), folder.0.join("index").into_os_string())]);
    variables
}

/// The tree of the index, also when only the ids of its files are here.
fn write_ids(git: &GitWith, root: &[u8]) -> Result<String> {
    Ok(line(&git::run(&offline(git), root, &["write-tree", "--missing-ok"])?))
}

/// A partial clone would ask its remote for each file that it does not have.
fn offline(git: &GitWith) -> GitWith {
    GitWith(git.0.iter().cloned().chain([("GIT_NO_LAZY_FETCH".into(), "1".into())]).collect())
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

    /// Puts it back as the index of a repository, under the lock that Git itself takes.
    pub fn restore(&self, path: &[u8]) -> Result<()> {
        let now = IndexCopy::read(path)?;
        if self.0.as_ref().map(|(data, _)| data) == now.0.as_ref().map(|(data, _)| data) {
            return Ok(());
        }
        let lock = [path, b".lock"].concat();
        let failed = |e: std::io::Error| Error::Other(os_error(&e, Some(&lock)));
        let deadline = Instant::now() + INDEX_WAIT;
        while let Err(e) = fs::File::create_new(os::os_path(&lock)) {
            if e.kind() != ErrorKind::AlreadyExists || Instant::now() >= deadline {
                return Err(failed(e));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let restored = self.write(&lock).and_then(|()| match (&self.0, fs::metadata(os::os_path(path))) {
            (None, _) => fs::remove_file(os::os_path(path)).map_err(failed),
            (Some(_), Ok(info)) => {
                fs::set_permissions(os::os_path(&lock), info.permissions()).and_then(|()| fs::rename(os::os_path(&lock), os::os_path(path))).map_err(failed)
            }
            (Some(_), Err(_)) => fs::rename(os::os_path(&lock), os::os_path(path)).map_err(failed),
        });
        let _ = fs::remove_file(os::os_path(&lock));
        restored
    }
}

pub struct PrivateFolder(pub PathBuf);

impl PrivateFolder {
    pub fn create(prefix: &str) -> Result<Self> {
        // Git answers with paths without links, and those are compared with this one.
        let temporary = std::env::temp_dir();
        let temporary = fs::canonicalize(&temporary).or_else(|_| fs::canonicalize("/tmp")).map_err(|e| Error::Other(os_error(&e, Some(&os::path_bytes(&temporary)))))?;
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

pub struct PlannedTree {
    pub id: String,
    pub changes: BTreeMap<PyStr, StatusEntry>,
    pub git: GitWith,
    pub not_stored: HashSet<PyStr>,
    _folder: PrivateFolder,
}

impl PlannedTree {
    pub fn build(git: &dyn Git, root: &[u8], baseline: &str, parents: &[String], entries: &[StatusEntry]) -> Result<Self> {
        let (index, objects) = (git::path(git, root, "index")?, git::path(git, root, "objects")?);
        let folder = PrivateFolder::create("senpai-tree-")?;
        let inside = |name: &str| folder.0.join(name);
        IndexCopy::read(&index)?.write(&os::path_bytes(&inside("index")))?;
        create_folder(&inside("objects"))?;
        let mut alternates = quoted(&objects);
        if let Some(more) = std::env::var_os("GIT_ALTERNATE_OBJECT_DIRECTORIES").filter(|more| !more.is_empty()) {
            alternates.push(b':');
            alternates.extend(os::path_bytes(Path::new(&more)));
        }
        let mut variables = private_index(&folder);
        variables.extend([
            ("GIT_OBJECT_DIRECTORY".into(), inside("objects").into_os_string()),
            ("GIT_ALTERNATE_OBJECT_DIRECTORIES".into(), os::os_string(alternates)),
        ]);
        let git = GitWith(variables);
        let sides = || entries.iter().map(|e| (&e.path, e.original_path.as_ref()));
        let staged = raw_changes(&git, root, &["--cached", baseline])?;
        refuse_conflicts(&staged)?;
        let others: Vec<Vec<u8>> = staged
            .iter()
            .filter(|change| !is_reviewed(change, sides()))
            .map(|change| encode_path(&change.path))
            .collect::<Result<_>>()?;
        if let Some(path) = others.first().filter(|_| parents.len() > 1) {
            let path = PyStr::decode_surrogateescape(path).display();
            return Err(Error::Result(format!("{path} belongs to the open merge but not to this review; review without --paths")));
        }
        call_with_paths(&git, root, &["--literal-pathspecs", "reset", "--quiet", baseline], &others)?;
        // The page reads a new file from the disk, so its id is enough here, and thousands of new files stay fast.
        // Three things need the content: the diff of a tracked path with a new file at it or under
        // it, Git's check of line ends, and the attributes that Git reads from the index.
        let is_strict = !matches!(line(&git.run(root, &git::args(&["config", "core.safecrlf"]), &[0, 1])?).as_str(), "" | "false" | "warn");
        let old: HashSet<&PyStr> = entries.iter().filter(|entry| entry.kind != EntryKind::Untracked).map(|entry| &entry.path).collect();
        let is_new = |entry: &StatusEntry| {
            entry.kind == EntryKind::Untracked && !is_strict && !is_attributes(&entry.path) && !old.contains(&entry.path) && !folders_of(&entry.path).any(|folder| old.contains(&folder))
        };
        let shown = entries.iter().filter(|entry| !is_new(entry));
        stage(&git, root, shown.map(|entry| Reviewed { path: &entry.path, old_path: entry.original_path.as_ref(), unstaged: entry.unstaged }))?;
        let not_stored: HashSet<PyStr> = entries.iter().filter(|entry| is_new(entry)).map(|entry| entry.path.clone()).collect();
        let new: Vec<Vec<u8>> = not_stored.iter().map(encode_path).collect::<Result<_>>()?;
        call_with_paths(&git, root, &["update-index", "--add", "--remove", "--replace", "--info-only"], &new)?;
        let id = write_ids(&git, root)?;
        let changes = raw_changes(&git, root, &[baseline, &id])?.into_iter().map(|change| (change.path.clone(), change)).collect();
        let planned = PlannedTree { id, changes, git, not_stored, _folder: folder };
        match planned.other_than_shown(root, entries)? {
            None => Ok(planned),
            Some(path) => Err(Error::Result(format!(
                "Git would not commit {path} as the page shows it. If the file changed just now, review again; else stage it with `git add` and review again"
            ))),
        }
    }

    /// Git does not report a path that it does not know, so this compares the rows with the tree.
    /// It also finds a file that changed in between.
    fn other_than_shown(&self, root: &[u8], entries: &[StatusEntry]) -> Result<Option<String>> {
        let mut rows: HashMap<&PyStr, (bool, bool)> = HashMap::new();
        for entry in entries.iter().filter(|entry| !entry.path.as_wtf8().ends_with(b"/")) {
            let row = rows.entry(&entry.path).or_default();
            row.0 |= non_zero(&entry.mode_head) && matches!(entry.kind, EntryKind::Tracked);
            row.1 |= !entry.is_deleted();
        }
        for old in entries.iter().filter(|entry| entry.kind == EntryKind::Rename).filter_map(|entry| entry.original_path.as_ref()) {
            rows.entry(old).or_insert((true, false));
        }
        let is_stored = |path: &PyStr, was_there: bool| self.changes.get(path).map_or(was_there, |change| !change.is_deleted());
        rows.retain(|path, (was_there, is_shown)| is_stored(path, *was_there) != *is_shown);
        // `git status` gives a file of `git add -N` a mode in the last commit that it never had.
        let doubtful = rows.keys().map(|path| encode_path(path)).collect::<Result<Vec<_>>>()?;
        let mut stored: HashSet<PyStr> = HashSet::new();
        for paths in doubtful.chunks(PATHS_PER_CALL) {
            let mut args = git::args(&["--literal-pathspecs", "ls-tree", "-r", "--full-tree", "--name-only", "-z", &self.id, "--"]);
            args.extend(paths.iter().map(|path| os::os_string(path.clone())));
            stored.extend(self.git.run(root, &args, &[0])?.split(|&byte| byte == 0).map(PyStr::decode_surrogateescape));
        }
        if let Some((path, _)) = rows.iter().find(|(path, (_, is_shown))| stored.contains(path) != *is_shown) {
            return Ok(Some(path.display()));
        }
        let taken = entries.iter().filter(|entry| entry.unstaged != Unstaged::No && !self.not_stored.contains(&entry.path));
        let taken = taken.map(|entry| encode_path(&entry.path)).collect::<Result<Vec<_>>>()?;
        for paths in taken.chunks(PATHS_PER_CALL) {
            // `git diff-files` would also name a file that another program only touched.
            let mut args = git::args(&["--literal-pathspecs", "-c", "diff.autoRefreshIndex=true", "diff", "--name-only", "-z", "--no-ext-diff", "--no-renames", "--ignore-submodules=dirty", "--"]);
            args.extend(paths.iter().map(|path| os::os_string(path.clone())));
            let left = self.git.run(root, &args, &[0])?;
            if let Some(path) = left.split(|&byte| byte == 0).find(|path| !path.is_empty()) {
                return Ok(Some(PyStr::decode_surrogateescape(path).display()));
            }
        }
        Ok(None)
    }

    /// Stores a new file and returns its content, or None when Git stores it differently this time.
    pub fn store_new(&self, root: &[u8], path: &PyStr, blob: &str) -> Result<Option<Vec<u8>>> {
        // `git hash-object` would miss attributes that are only in the index. The
        // entry by id comes first, because Git skips a file that looks unchanged.
        let path = encode_path(path)?;
        let mut args = git::args(&["update-index", "--add", "--cacheinfo"]);
        args.push(os::os_string([format!("100644,{blob},").as_bytes(), &path].concat()));
        args.push("--".into());
        args.push(os::os_string(path));
        let git = offline(&self.git);
        git.run(root, &args, &[0])?;
        Ok(git::run(&git, root, &["cat-file", "blob", blob]).ok())
    }
}

fn create_folder(path: &Path) -> Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path).map_err(|e| Error::Other(os_error(&e, Some(&os::path_bytes(path)))))
}
