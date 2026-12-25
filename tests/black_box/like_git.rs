//! `SENPAI_TRIALS=0-2000 cargo test --profile fast --test black_box -- like_git` runs more of the random repositories.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[("senpai_commits_what_git_would_commit", senpai_commits_what_git_would_commit)];

const START: &str = r#"
git init -q -b main .
mkdir -p d e/f
for f in a b.txt d/a d/b e/f/g; do lines "$f" > "$f"; done
git add .; git commit -qm start
"#;

const CONFIGS: &[&str] = &[
    "",
    "",
    "git config diff.renames false",
    "git config diff.renames copies",
    "git config status.renames copies",
    "git config core.autocrlf input",
    "git config core.fileMode false",
    "git config diff.ignoreSubmodules all",
    "git config status.showUntrackedFiles no",
    "git config sparse.expectFilesOutsideOfPatterns true",
];

const HISTORIES: &[&str] = &[
    "",
    "",
    "git submodule --quiet add \"$PART\" sub; git commit -qm sub",
    "echo '* text=auto' > .gitattributes; git add .; git commit -qm attributes",
    "echo more >> d/a; lines far > e/far; git add .; git commit -qm more; git reset -q --soft HEAD~1",
    "fork 'echo other >> d/a; lines new > d/new; git rm -q b.txt'; git update-index --skip-worktree d/a; git merge -q --no-ff --no-commit other",
    "fork 'echo other >> d/a; echo other >> e/f/g; lines new > e/new'; git merge -q --no-ff --no-commit other",
    "fork 'git mv d/a d/moved; echo other >> a'; git merge -q --no-ff --no-commit other",
    "fork 'echo other >> d/a; git rm -q d/b'; echo ours >> d/a; echo ours >> d/b; git commit -qam ours; git merge -q --no-commit other",
    "fork 'echo other >> d/a'; echo ours >> d/a; git commit -qam ours; git merge -q --no-commit other; lines solved > d/a; git add d/a",
    "fork 'echo other >> d/a'; git merge -q -s ours --no-commit other",
];

const SPARSE: &[&str] = &["", "", "", "git sparse-checkout set --cone d", "git sparse-checkout set --no-cone /a /d/", "git sparse-checkout set --no-cone '/*' '!/d/'"];

const FOUND: &[&str] = &[
    "fork 'echo other >> d/a'; git update-index --skip-worktree d/a; git merge -q --no-ff --no-commit other",
    "echo more >> d/a; git commit -qam more; git update-index --skip-worktree d/a; echo hidden >> d/a; git reset -q --soft HEAD~1",
    "git config sparse.expectFilesOutsideOfPatterns true; fork 'echo other >> d/a; lines new > d/new'; git sparse-checkout set --no-cone /a; mkdir -p d; lines d/a > d/a; git merge -q --no-ff --no-commit other",
    "git config diff.renames copies; git config status.renames copies; fork 'cp d/a d/copy; echo other >> d/a'; git sparse-checkout set --no-cone /a; git merge -q --no-ff --no-commit other",
    "git config diff.renames copies; cp d/a d/copy; echo edit >> d/a; git add .; rm d/a; git update-index --skip-worktree d/a",
    "git rm -q --cached d/a; echo /d/a > .gitignore",
    "git rm -q -r d; git submodule --quiet add \"$PART\" d; lines new > d/a",
    "rm a; git clone -q \"$PART\" a",
    "rm a; mkdir a; echo '* text' > a/.gitattributes",
    "echo '* text=auto' > .gitattributes; echo '* text=auto' > rules; git add .; git commit -qm rules; ln -sf rules .gitattributes; printf '1\\r\\n' > +page",
];

const STEPS: &[&str] = &[
    "echo edit >> $F",
    "echo edit >> $F; git add $F",
    "echo edit >> $F; git add $F; echo again >> $F",
    "cp $F keep; echo edit >> $F; git add $F; mv keep $F",
    "rm $F",
    "git rm -q -f $F",
    "git rm -q --cached $F",
    "git rm -q --cached $F; echo /$F >> .gitignore",
    "git rm -q -r --cached $D; echo /$D/ >> .gitignore",
    "mv $F $F.moved",
    "git mv $F $F.moved",
    "git mv $F $F.moved; rm $F.moved",
    "git mv $F $F.moved; lines other > $F",
    "mv $F $F.moved; git add -N $F.moved",
    "cp $F $F.copy",
    "cp $F $F.copy; git add $F.copy; echo edit >> $F; git add $F",
    "cp $F $F.copy; git add -N $F.copy; echo edit >> $F",
    "cp $F $G",
    "chmod +x $F",
    "git add --chmod=+x $F",
    "rm $F; ln -s nowhere $F",
    "rm $F; ln -s nowhere $F; git add $F",
    "rm $F; mkdir $F; lines new > $F/in",
    "rm $F; mkdir $F; lines new > $F/in; git add -A",
    "rm $F; mkdir $F; echo '* text' > $F/.gitattributes",
    "rm $F; git clone -q \"$PART\" $F",
    "rm -r $D; lines file > $D",
    "rm -r $D; lines file > $D; git add -A",
    "mv $D away; ln -s away $D",
    "mv $D away",
    "git mv $D away",
    "rm -r $D; git clone -q \"$PART\" $D",
    "git rm -q -r $D; git submodule --quiet add \"$PART\" $D",
    "git rm -q -r --cached $D; git -C $D init -q; git -C $D add .; git -C $D commit -qm own",
    "lines new > $D/new",
    "lines new > $D/new; git add $D/new; rm $D/new",
    "lines new > $D/new; git add -N $D/new",
    "lines new > $D/new; git add -N $D/new; rm $D/new",
    "lines new > 'a*'; lines new > ' sp ace'; lines new > ':(top)x'; lines new > $'n\\303\\251w'",
    ": > empty; printf '\\0\\1' > binary",
    "git update-index --assume-unchanged $F; echo hidden >> $F",
    "echo edit >> $F; git add $F; git update-index --assume-unchanged $F; echo hidden >> $F",
    "git update-index --skip-worktree $F",
    "git update-index --skip-worktree $F; echo hidden >> $F",
    "echo edit >> $F; git add $F; git update-index --skip-worktree $F; rm $F",
    "echo edit >> $F; git add $F; git update-index --skip-worktree $F; echo hidden >> $F",
    "printf '1\\r\\n2\\r\\n' > $F",
    "printf '1\\r\\n2\\r\\n' > +page; printf '1\\r\\n' > $D/lines.txt",
    "echo '* text=auto' > .gitattributes",
    "echo '*.txt eol=crlf' > .gitattributes; git add .gitattributes; rm .gitattributes",
    "echo '* text=auto' > $D/.gitattributes",
    "rm -f .gitattributes",
    "rm -f .gitattributes; echo '* text=auto' > rules; ln -s rules .gitattributes",
    "echo '*.log' >> .gitignore; lines log > x.log",
    "echo '*.log' >> .gitignore; lines log > x.log; git add -f x.log; echo edit >> x.log",
    "git init -q inside; lines own > inside/own; git -C inside add .; git -C inside commit -qm own",
    "git init -q inside; lines own > inside/own",
    "git submodule --quiet add \"$PART\" new-sub",
    "git submodule --quiet add \"$PART\" new-sub; echo edit >> new-sub/part",
    "echo edit >> sub/part",
    "echo edit >> sub/part; git -C sub commit -qam newer",
    "echo edit >> sub/part; git -C sub commit -qam newer; git add sub; git -C sub reset -q --hard HEAD~1",
    "lines untracked > sub/untracked",
    "git rm -q --cached sub",
    "rm -rf sub",
    "rm -rf sub; mkdir sub",
    "rm sub/.git",
    "rm -rf sub; mkdir sub; lines own > sub/own",
    "git mv sub $D/sub",
    "git add -A",
    "git add -A; rm -r $D",
    "mkdir -p e/f; lines back > e/f/g",
    "git sparse-checkout set --cone e",
    "git config core.ignoreCase false; git mv $F $F.X; git mv $F.X $F.x",
];

const FILES: &[&str] = &["a", "b.txt", "d/a", "d/b", "e/f/g", "d/new", "e/new"];
const FOLDERS: &[&str] = &["d", "e", "e/f"];

const PRELUDE: &str = r#"
lines() { for i in 1 2 3 4 5 6 7 8 9; do echo "$1 $i"; done; }
fork() { git checkout -q -b other; eval "$1"; git add .; git commit -qm other; git checkout -q main; }
"#;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) % limit as u64) as usize
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

fn story(seed: u64) -> (Vec<String>, Option<&'static str>) {
    let mut random = Random(seed);
    let mut steps = vec![START.to_string(), random.pick(CONFIGS).into()];
    let sparse = random.pick(SPARSE);
    let is_early = random.below(2) == 0;
    if is_early {
        steps.push(sparse.into());
    }
    steps.push(random.pick(HISTORIES).into());
    if !is_early {
        steps.push(sparse.into());
    }
    for _ in 0..1 + random.below(4) {
        let (file, other, folder) = (random.pick(FILES), random.pick(FILES), random.pick(FOLDERS));
        steps.push(random.pick(STEPS).replace("$F", file).replace("$G", other).replace("$D", folder));
    }
    let scope = (random.below(6) == 0).then(|| random.pick(FOLDERS));
    (steps.into_iter().filter(|step| !step.is_empty()).collect(), scope)
}

fn bash(folder: &Path, part: &Path, script: &str) -> Run {
    let mut command = Command::new("bash");
    command.arg("-c").arg(format!("{PRELUDE}{script}")).current_dir(folder).stdin(Stdio::null());
    for (key, _) in std::env::vars_os().filter(|(key, _)| key.to_string_lossy().starts_with("GIT_")) {
        command.env_remove(key);
    }
    command.env("PART", part).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_ALLOW_PROTOCOL", "file").env("LC_ALL", "C");
    for (name, value) in [("NAME", "Shop"), ("EMAIL", "shop@example.com"), ("DATE", "2026-01-01T00:00:00Z")] {
        command.env(format!("GIT_AUTHOR_{name}"), value).env(format!("GIT_COMMITTER_{name}"), value);
    }
    run(&mut command)
}

/// Where senpai differs from `git add -A` on purpose:
/// - A repository inside this one that Git does not track is on the page and not in the commit.
/// - A new file outside a sparse checkout is on the page and in the commit.
/// - A new file in the place of a folder with hidden files is refused, because the page cannot show that they go.
/// - What `git status` hides is not on the page and stays as it is in the index: a file with the
///   skip-worktree or assume-unchanged flag that is a repository now, and a submodule under `diff.ignoreSubmodules all`.
///
/// `git add` fails for a scope that is ignored or empty, and there is nothing to add then.
fn plain_commit(scope: Option<&str>) -> String {
    format!(
        r#"skip=(); while IFS= read -r -d '' line; do case "$line" in '?? '*/) line=${{line#\?\? }}; skip+=(":(exclude,literal,top)${{line%/}}") ;; esac; done < <(git status --porcelain -z -uall)
while IFS= read -r -d '' line; do line=${{line#? }}; if [ -e "$line/.git" ]; then skip+=(":(exclude,literal,top)$line"); fi; done < <(git ls-files -v -z | grep -z '^[Sa-z] ')
if [ "$(git config diff.ignoreSubmodules)" = all ] && git ls-files -s sub | grep -q ^160000; then skip+=(':(exclude,top)sub'); fi
git add --sparse -A -- {} "${{skip[@]}}" {} git commit -qm change"#,
        scope.unwrap_or("."),
        if scope.is_some() { ";" } else { "&&" }
    )
}

fn state(folder: &Path, part: &Path) -> String {
    bash(folder, part, "git rev-parse HEAD^{tree}; git log -1 --format='parents %P'; git ls-files -s -v; git status --porcelain -uall").stdout
}

fn check_rows(page: &serde_json::Value, folder: &Path, part: &Path) -> String {
    let list = |script: &str| -> Vec<String> { bash(folder, part, script).stdout.split('\0').filter(|name| !name.is_empty()).map(String::from).collect() };
    let changed = list("git diff-tree -r -z --no-renames --name-only --ignore-submodules=none HEAD^1 HEAD");
    let stored = list("git ls-tree -r -z --name-only HEAD");
    let rows: Vec<_> = page["repositories"][0]["files"].as_array().into_iter().flatten().collect();
    let mut found = String::new();
    let named = |path: &str| rows.iter().filter(|row| row["path"] == path).map(|row| row["status"].as_str().unwrap_or_default()).collect::<Vec<_>>();
    for path in changed.iter().filter(|path| named(path).is_empty() && !rows.iter().any(|row| row["old_path"] == path.as_str())) {
        found += &format!("{path} is in the commit and not on the page\n");
    }
    for path in stored.iter().filter(|path| named(path) == ["deleted"]) {
        found += &format!("{path} is deleted on the page and still in the commit\n");
    }
    found
}

fn compare(name: &str, steps: &[String], scope: Option<&str>, ends: &Mutex<BTreeMap<&'static str, u32>>) -> Option<String> {
    let end = |name| *ends.lock().expect("a list").entry(name).or_default() += 1;
    let tmp = TempDir::new();
    let part = tmp.path().join("part");
    std::fs::create_dir(&part).expect("a folder");
    bash(&part, &part, "git init -q -b main .; lines part > part; git add .; git commit -qm part");
    let build = |place: String| {
        let root = tmp.path().join(place).join("shop");
        std::fs::create_dir_all(&root).expect("a folder");
        for step in steps {
            bash(&root, &part, step);
        }
        let state = state(&root, &part);
        (root, state)
    };
    let differs = |what: &str| Some(format!("== {name}, scope {scope:?}: {what}\n{}\n", steps[1..].join("\n")));
    // Once in a while the same steps give another repository, before senpai has a part in it.
    let twins = |attempt| [build(format!("plain-{attempt}")), build(format!("ours-{attempt}"))];
    let [(plain, twin), (ours, before)] = (0..3).map(twins).find(|[one, two]| one.1 == two.1).unwrap_or_else(|| twins(3));
    if before != twin {
        return differs(&format!("the two repositories are not the same\n{before}\n{twin}"));
    }
    let is_unmerged = !bash(&ours, &part, "git ls-files -u").stdout.is_empty();
    let staged_outside = scope.is_some_and(|scope| !bash(&ours, &part, &format!("git diff --cached --name-only --no-renames -- . ':(exclude){scope}'")).stdout.is_empty());

    let root = ours.to_str().expect("a name");
    let url_file = tmp.path().join("url");
    let mut arguments = vec!["review", "--criterion", "the same", "--repo", root];
    arguments.extend(scope.iter().flat_map(|scope| ["--paths", scope]));
    let client = spawn(senpai(arguments).env(URL_FILE_ENV, &url_file).env(TIMEOUT_ENV, "30").env("GIT_ALLOW_PROTOCOL", "file"));
    let mut client = Some(client);
    let mut page = serde_json::Value::Null;
    let reviewed = loop {
        if let Ok(url) = std::fs::read_to_string(&url_file) {
            if let Some(url) = url.strip_suffix('\n') {
                page = serde_json::from_str(&get(&format!("{url}api/review")).text()).expect("a page");
                post(&format!("{url}api/decision"), &serde_json::json!({"decision": "approve", "annotations": []}));
                break finish(client.take().expect("a client"), 30);
            }
        }
        if client.as_mut().expect("a client").try_wait().expect("a state").is_some() {
            break finish(client.take().expect("a client"), 30);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let committed = run(senpai(["commit", "--repo", root, "--message", "change"]).env("GIT_AUTHOR_NAME", "Shop"));
    let said = format!("review {} {}commit {} {}", reviewed.code, reviewed.stderr, committed.code, committed.stderr);
    if is_unmerged || staged_outside {
        end("stopped");
        let is_refused = if scope.is_none() { reviewed.code == EXIT_ERROR } else { committed.code != EXIT_OK || committed.stdout.contains("\"commits\": []") };
        return if is_refused && state(&ours, &part) == before { None } else { differs(&format!("a conflict or a file outside the review must stop it (unmerged {is_unmerged})\n{said}")) };
    }

    let hidden = bash(&ours, &part, "git ls-files -v | sed -n 's/^[Sa-z] //p'").stdout;
    let is_hidden = |path: &str| reviewed.stderr.contains(&format!("the commit would also change {path}, which is not part of the review"));
    if hidden.lines().any(is_hidden) && state(&ours, &part) == before {
        end("refused");
        return None;
    }
    let added = bash(&plain, &part, &plain_commit(scope));
    if added.code != EXIT_OK {
        end("nothing to commit");
        let is_same = state(&ours, &part) == before;
        let is_empty = added.stdout.contains("nothing") || added.stdout.contains("no changes") || added.stderr.is_empty();
        return if is_same && (committed.code != EXIT_OK || is_empty) { None } else { differs(&format!("plain Git made no commit: {}{}\n{said}", added.stdout, added.stderr)) };
    }
    end("committed");
    let (expected, got) = (state(&plain, &part), state(&ours, &part));
    if committed.code != EXIT_OK || expected != got {
        let only = |of: &str, other: &str| of.lines().filter(|line| !other.lines().any(|o| o == *line)).map(|line| format!("    {line}\n")).collect::<String>();
        return differs(&format!("{said}\n  only Git:\n{}  only senpai:\n{}", only(&expected, &got), only(&got, &expected)));
    }
    let rows = check_rows(&page, &ours, &part);
    if rows.is_empty() { None } else { differs(&rows) }
}

fn senpai_commits_what_git_would_commit() {
    let range = std::env::var("SENPAI_TRIALS").unwrap_or_else(|_| "0-30".into());
    let (first, last) = range.split_once('-').expect("FIRST-LAST");
    let (next, last): (AtomicU64, u64) = (AtomicU64::new(first.parse().expect("a number")), last.parse().expect("a number"));
    let (found, ends) = (Mutex::new(Vec::new()), Mutex::new(BTreeMap::new()));
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let seed = next.fetch_add(1, Ordering::Relaxed);
                if seed >= last {
                    break;
                }
                let (steps, scope) = story(seed);
                if let Some(difference) = compare(&format!("seed {seed}"), &steps, scope, &ends) {
                    found.lock().expect("a list").push(difference);
                }
            });
        }
    });
    println!("{:?}", ends.into_inner().expect("a list"));
    let mut found = found.into_inner().expect("a list");
    for script in FOUND {
        found.extend(compare("found before", &[START.into(), script.to_string()], None, &Mutex::default()));
    }
    assert!(found.is_empty(), "{} differ\n{}", found.len(), found.join("\n"));
}
