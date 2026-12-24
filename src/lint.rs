use std::io::{ErrorKind, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use crate::config::Config;
use crate::error::os_error;
use crate::git::{self, SystemGit};
use crate::pystr::PyStr;
use crate::work::{usage, Arguments, Outcome};
use crate::{diag, lint_comments, lint_docs, os, EXIT_ERROR, EXIT_NOT_APPROVED, EXIT_OK};

const CACHE_ENV: &str = "GOLANGCI_LINT_CACHE";
const DEFAULT_BASE: &str = "origin/main";
const OWN_CONFIGS: [&str; 4] = [".golangci.yml", ".golangci.yaml", ".golangci.toml", ".golangci.json"];
const EXIT_HOOK_FAILED: i32 = 1;

const USAGE: &str = "usage: senpai lint {go,comments,docs} ...\n";
const HELP: &str = "usage: senpai lint {go,comments,docs} ...

Check new work before a person reads it.

  go [--base REF]                      run golangci-lint on the new code of this module
  comments [--with-doc] [--base REF]   list the new comments of this repository
  docs [--hook] [FILE ...]             list stale paths, commands and flags in instruction files

New is what changed since the merge base with REF (default: origin/main), committed or not.

go        uses the golangci-lint config of the repository, else senpai.lint.go_config of the
          .workbench.yaml above it. It keeps one cache for each checkout, unless GOLANGCI_LINT_CACHE is set.
comments  skips licenses, links, directives and Go doc of exported names; --with-doc lists
          that Go doc too
docs      reads ~/.claude/CLAUDE.md, CLAUDE.md and AGENTS.md without FILE, and follows their
          imports. It asks senpai, and each tool in lint.doc_tools of the global config, for
          its --help. --hook is for the start of a session: it tells the agent, and exits 0
          also with findings

exit codes: 0 nothing found, 1 findings, 2 an error; go passes on the one of golangci-lint;
an error with --hook exits 1
";

pub(crate) struct Findings {
    pub(crate) lines: Vec<String>,
    pub(crate) advice: String,
}

pub fn main(argv: &[PyStr]) -> i32 {
    let is_hook = argv.first().is_some_and(|check| check == "docs") && argv.iter().any(|argument| argument == "--hook");
    let failed = |message: String| {
        diag::write(&format!("senpai lint: {}\n", message.trim_end()));
        if is_hook { EXIT_HOOK_FAILED } else { EXIT_ERROR }
    };
    run(argv).unwrap_or_else(failed)
}

fn run(argv: &[PyStr]) -> Outcome<i32> {
    let argv: Vec<String> =
        argv.iter().map(|a| a.as_str().map(str::to_string).ok_or("an argument is not UTF-8".to_string())).collect::<Outcome<_>>()?;
    let (check, options) = argv.split_first().ok_or_else(|| usage(USAGE)("name a check".into()))?;
    if argv.iter().take(2).any(|argument| argument == "-h" || argument == "--help") {
        return print(HELP).map(|()| EXIT_OK);
    }
    match check.as_str() {
        "go" => go(options),
        "comments" => comments(options),
        "docs" => docs(options),
        _ => Err(usage(USAGE)(format!("unknown check {check:?}"))),
    }
}

fn print(text: &str) -> Outcome<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(text.as_bytes()).and_then(|()| stdout.flush()).map_err(|e| format!("unable to write the result: {e}"))
}

fn report(found: &Findings) -> Outcome<i32> {
    if found.lines.is_empty() {
        return Ok(EXIT_OK);
    }
    print(&(found.lines.join("\n") + "\n"))?;
    diag::write(&format!("{}\n", found.advice));
    Ok(EXIT_NOT_APPROVED)
}

/// golangci-lint finds such a config itself, and `--config` would replace it.
fn has_own_config(folder: &Path, repository: &Path) -> bool {
    let folders = folder.ancestors().take_while(|folder| folder.starts_with(repository));
    folders.flat_map(|folder| OWN_CONFIGS.map(|name| folder.join(name))).any(|config| config.exists())
}

fn go(argv: &[String]) -> Outcome<i32> {
    let options = Arguments::parse(argv, &["--base"], &[])?;
    options.exactly([])?;
    let mut linter = Command::new("golangci-lint");
    linter.arg("run");
    let folder = std::env::current_dir().map_err(|e| format!("unable to find the current folder: {e}"))?;
    let repository = git::run(&SystemGit, b".", &["rev-parse", "--show-toplevel"])
        .map_or(folder.clone(), |root| os::os_path(root.strip_suffix(b"\n").unwrap_or(&root)).to_path_buf());
    if !has_own_config(&folder, &repository) {
        if let Some(config) = Config::go_config_for(&repository).map_err(|e| e.message())? {
            linter.arg("--config").arg(config);
        }
    }
    linter.arg(format!("--new-from-merge-base={}", options.option("--base").unwrap_or(DEFAULT_BASE))).arg("./...");
    if std::env::var_os(CACHE_ENV).is_none_or(|folder| folder.is_empty()) {
        // A cached finding holds the path of the checkout that first had it, so a shared cache hides it in another one.
        if let Ok(metadata) = git::run(&SystemGit, b".", &["rev-parse", "--absolute-git-dir"]) {
            linter.env(CACHE_ENV, os::os_path(metadata.trim_ascii_end()).join("golangci-lint-cache"));
        }
    }
    let error = linter.exec();
    Err(match error.kind() {
        ErrorKind::NotFound => "golangci-lint is not on PATH; install it from https://golangci-lint.run".into(),
        _ => format!("unable to run golangci-lint: {}", os_error(&error, None)),
    })
}

fn comments(argv: &[String]) -> Outcome<i32> {
    let options = Arguments::parse(argv, &["--base"], &["--with-doc"])?;
    options.exactly([])?;
    let base = options.option("--base").unwrap_or(DEFAULT_BASE);
    report(&lint_comments::find(base, options.option("--with-doc").is_some())?)
}

fn docs(argv: &[String]) -> Outcome<i32> {
    let options = Arguments::parse(argv, &[], &["--hook"])?;
    let tools = Config::doc_tools().map_err(|e| e.message())?;
    let found = lint_docs::find(options.positional(), tools)?;
    if options.option("--hook").is_none() {
        return report(&found);
    }
    if !found.lines.is_empty() {
        print(&format!(
            "senpai lint docs found stale references in the instruction files. Tell the user, \
             and fix the document, not the check:\n{}\n",
            found.lines.join("\n")
        ))?;
    }
    Ok(EXIT_OK)
}
