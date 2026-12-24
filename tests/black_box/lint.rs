use std::path::{Path, PathBuf};

use crate::support::*;

pub const TESTS: &[(&str, fn())] = &[
    ("go_runs_golangci_lint_on_new_code", go_runs_golangci_lint_on_new_code),
    ("go_uses_the_config_of_the_workspace", go_uses_the_config_of_the_workspace),
    ("each_checkout_has_its_own_golangci_lint_cache", each_checkout_has_its_own_golangci_lint_cache),
    ("the_exit_code_of_golangci_lint_passes_through", the_exit_code_of_golangci_lint_passes_through),
    ("a_missing_golangci_lint_is_an_error", a_missing_golangci_lint_is_an_error),
    ("wrong_arguments_and_settings_are_refused", wrong_arguments_and_settings_are_refused),
    ("comments_lists_new_ones_in_every_state_of_a_file", comments_lists_new_ones_in_every_state_of_a_file),
    ("comments_skips_the_allowed_kinds", comments_skips_the_allowed_kinds),
    ("comments_knows_go_doc", comments_knows_go_doc),
    ("comments_ignores_strings_and_unknown_files", comments_ignores_strings_and_unknown_files),
    ("comments_reads_html_zones_by_their_own_syntax", comments_reads_html_zones_by_their_own_syntax),
    ("comments_reads_unusual_names_and_bytes", comments_reads_unusual_names_and_bytes),
    ("an_added_line_or_a_git_setting_hides_no_comment", an_added_line_or_a_git_setting_hides_no_comment),
    ("comments_needs_a_repository_and_a_known_base", comments_needs_a_repository_and_a_known_base),
    ("docs_reports_each_stale_reference", docs_reports_each_stale_reference),
    ("docs_skips_what_it_cannot_check", docs_skips_what_it_cannot_check),
    ("docs_reads_the_session_files_and_their_imports", docs_reads_the_session_files_and_their_imports),
    ("the_docs_hook_tells_the_agent_and_never_blocks", the_docs_hook_tells_the_agent_and_never_blocks),
    ("docs_ends_what_a_help_leaves_behind", docs_ends_what_a_help_leaves_behind),
    ("comments_tells_a_rust_lifetime_from_a_text", comments_tells_a_rust_lifetime_from_a_text),
    ("docs_does_not_wait_for_a_service_that_a_help_starts", docs_does_not_wait_for_a_service_that_a_help_starts),
    ("an_interrupt_ends_the_help_too", an_interrupt_ends_the_help_too),
    ("docs_runs_no_program_from_the_folder_that_it_checks", docs_runs_no_program_from_the_folder_that_it_checks),
];

const FAKE_GOLANGCI: &str = r#"#!/bin/sh
printf '%s\n' "$@"
echo "cache=$GOLANGCI_LINT_CACHE"
exit ${FAKE_EXIT:-0}
"#;

struct Bench {
    tmp: TempDir,
    root: PathBuf,
}

impl Bench {
    fn new() -> Self {
        let tmp = TempDir::new();
        std::fs::create_dir_all(tmp.path().join("home/.claude")).unwrap();
        std::fs::create_dir_all(tmp.path().join("bin")).unwrap();
        let root = tmp.path().join("shop");
        write(&root.join("old.go"), "package x\n\n// old comment stays unreported\nfunc a() {}\n");
        git(&root, &["init", "-q", "-b", "main", "."]);
        commit(&root, "base");
        git(&root, &["checkout", "-q", "-b", "feat"]);
        Self { tmp, root }
    }

    fn put(&self, name: &str, text: &str) {
        write(&self.root.join(name), text);
    }

    fn program(&self, name: &str, body: &str) {
        script(&self.tmp.path().join("bin").join(name), body);
    }

    fn config(&self, text: &str) {
        write(&self.tmp.path().join("config.yaml"), text);
    }

    fn lint_in(&self, folder: &Path, args: &[&str], env: &[(&str, &str)]) -> Run {
        let mut command = senpai(["lint"]);
        let config = self.tmp.path().join("config.yaml");
        command.args(args).current_dir(folder).env("HOME", self.tmp.path().join("home"));
        command.env("PATH", format!("{}:/usr/bin:/bin", self.tmp.path().join("bin").display())).env_remove("GOLANGCI_LINT_CACHE");
        if config.exists() {
            command.env(CONFIG_ENV, config);
        }
        command.envs(env.iter().copied());
        run(&mut command)
    }

    fn lint(&self, args: &[&str]) -> Run {
        self.lint_in(&self.root, args, &[])
    }

    fn comments(&self) -> Run {
        self.lint(&["comments", "--base", "main"])
    }
}

fn lines(done: &Run) -> Vec<&str> {
    done.stdout.lines().collect()
}

fn go_runs_golangci_lint_on_new_code() {
    let bench = Bench::new();
    bench.program("golangci-lint", FAKE_GOLANGCI);
    let done = bench.lint(&["go"]);
    assert_eq!(done.code, EXIT_OK, "{done:?}");
    assert_eq!(lines(&done)[..3], ["run", "--new-from-merge-base=origin/main", "./..."]);
    assert_eq!(lines(&bench.lint(&["go", "--base", "HEAD"]))[1], "--new-from-merge-base=HEAD");
}

fn go_uses_the_config_of_the_workspace() {
    let bench = Bench::new();
    bench.program("golangci-lint", FAKE_GOLANGCI);
    let workspace = bench.tmp.path().display();
    let config = |folder: &Path| lines(&bench.lint_in(folder, &["go"], &[]))[1].to_string() + lines(&bench.lint_in(folder, &["go"], &[]))[2];
    write(&bench.tmp.path().join(".workbench.yaml"), "senpai:\n  lint:\n    go_config: bin/go.yml\n");
    let untrusted = bench.lint(&["go"]);
    assert_eq!((untrusted.code, untrusted.stdout.as_str()), (EXIT_ERROR, ""));
    assert!(untrusted.stderr.contains("trusted_roots"), "{}", untrusted.stderr);

    bench.config(&format!("trusted_roots:\n  - {workspace}\n"));
    bench.put("module/a.go", "package module\n");
    let module = bench.root.join("module");
    let expected = format!("--config{workspace}/bin/go.yml");
    assert_eq!((config(&bench.root), config(&module)), (expected.clone(), expected.clone()));

    bench.put("module/.golangci.toml", "version = \"2\"\n");
    assert_eq!(config(&bench.root), expected, "it belongs to the module below");
    assert_eq!(config(&module), "--new-from-merge-base=origin/main./...", "golangci-lint finds that one itself");
    bench.put(".golangci.yml", "version: \"2\"\n");
    assert_eq!(config(&bench.root), "--new-from-merge-base=origin/main./...");

    write(&bench.tmp.path().join(".golangci.yml"), "version: \"2\"\n");
    std::fs::remove_file(bench.root.join(".golangci.yml")).unwrap();
    assert_eq!(config(&bench.root), expected, "one above the repository does not belong to it");
}

fn each_checkout_has_its_own_golangci_lint_cache() {
    let bench = Bench::new();
    bench.program("golangci-lint", FAKE_GOLANGCI);
    let second = bench.tmp.path().join("second");
    git(&bench.root, &["worktree", "add", "-q", second.to_str().unwrap()]);
    std::fs::create_dir(second.join("module")).unwrap();
    let cache = |folder: &Path, env: &[(&str, &str)]| bench.lint_in(folder, &["go"], env).stdout.lines().last().unwrap().to_string();
    let metadata = bench.root.join(".git");
    assert_eq!(cache(&bench.root, &[]), format!("cache={}", metadata.join("golangci-lint-cache").display()));
    assert_eq!(cache(&second.join("module"), &[]), format!("cache={}", metadata.join("worktrees/second/golangci-lint-cache").display()));
    assert_eq!(cache(&second, &[("GOLANGCI_LINT_CACHE", "/chosen")]), "cache=/chosen");
    assert_eq!(cache(bench.tmp.path(), &[]), "cache=", "outside a repository golangci-lint keeps its own");
}

fn the_exit_code_of_golangci_lint_passes_through() {
    let bench = Bench::new();
    bench.program("golangci-lint", FAKE_GOLANGCI);
    assert_eq!(bench.lint_in(&bench.root, &["go"], &[("FAKE_EXIT", "3")]).code, 3);
}

fn a_missing_golangci_lint_is_an_error() {
    let done = Bench::new().lint(&["go"]);
    assert_eq!(done.code, EXIT_ERROR, "{done:?}");
    assert!(done.stderr.contains("golangci-lint is not on PATH; install it from https://golangci-lint.run"), "{}", done.stderr);
}

fn wrong_arguments_and_settings_are_refused() {
    let bench = Bench::new();
    bench.program("golangci-lint", FAKE_GOLANGCI);
    for args in [&[][..], &["python"], &["go", "--hook"], &["go", "x"], &["comments", "x"], &["docs", "--base", "main"], &["docs", "NOPE.md"]] {
        let done = bench.lint(args);
        assert_eq!((done.code, done.stdout.as_str()), (EXIT_ERROR, ""), "{args:?} {done:?}");
        assert!(done.stderr.starts_with("senpai lint: "), "{}", done.stderr);
    }
    for args in [&["--help"][..], &["go", "--help"], &["docs", "--help"]] {
        let done = bench.lint(args);
        assert_eq!(done.code, EXIT_OK, "{done:?}");
        assert!(done.stdout.starts_with("usage: senpai lint {go,comments,docs}"), "{}", done.stdout);
    }
    bench.config("lint:\n  go_confg: x\n");
    let done = bench.lint(&["go"]);
    assert_eq!((done.code, done.stdout.as_str()), (EXIT_ERROR, ""));
    assert!(done.stderr.contains("go_confg"), "{}", done.stderr);
}

fn comments_lists_new_ones_in_every_state_of_a_file() {
    let bench = Bench::new();
    let old = read(&bench.root.join("old.go"));
    bench.put("old.go", &format!("{old}\nfunc b() {{\n\t// loop over the items\n\tx := 1 // set x\n}}\n"));
    commit(&bench.root, "b");
    bench.put("staged.ts", "/* build the map */\nconst a = 1\n");
    git(&bench.root, &["add", "staged.ts"]);
    bench.put("new.py", "# read the file\nprint(1)\n");
    bench.put("page.html", "<!-- the header -->\n<p>x</p>\n");
    bench.put("q.sql", "-- select the rows\nselect 1;\n");
    std::fs::create_dir(bench.root.join("sub")).unwrap();
    let done = bench.lint_in(&bench.root.join("sub"), &["comments", "--base", "main"], &[]);
    assert_eq!(done.code, EXIT_NOT_APPROVED, "{done:?}");
    assert_eq!(
        lines(&done),
        [
            "new.py:1: # read the file",
            "old.go:7: // loop over the items",
            "old.go:8: // set x",
            "page.html:1: <!-- the header -->",
            "q.sql:1: -- select the rows",
            "staged.ts:1: /* build the map */",
        ]
    );
    assert!(done.stderr.contains("6 new comments"), "{}", done.stderr);
}

fn comments_skips_the_allowed_kinds() {
    let bench = Bench::new();
    let clean = bench.comments();
    assert_eq!((clean.code, clean.stdout.as_str(), clean.stderr.as_str()), (EXIT_OK, "", ""));
    bench.put(
        "ok.go",
        "// SPDX-License-Identifier: MIT\n// Copyright 2026 Shop\npackage x\n\n//go:generate stringer\n\
         // Run starts the worker.\nfunc Run() {} //nolint:errcheck\n\n// Limit is the API cap.\nconst Limit = 8\n\
         // see https://example.com/issue/1\nvar v = 1\n",
    );
    bench.put("ok.py", "import os  # noqa: F401\nx = 1  # type: ignore\n#!/usr/bin/env python3\n");
    bench.put("ok.ts", "// eslint-disable-next-line no-console\n// @ts-expect-error\nconsole.log(1)\n");
    let done = bench.comments();
    assert_eq!((done.code, done.stdout.as_str()), (EXIT_OK, ""), "{done:?}");
}

fn comments_knows_go_doc() {
    let bench = Bench::new();
    bench.put("p.go", "package x\n\n// Run starts the worker.\nfunc Run() {}\n");
    assert_eq!(bench.comments().stdout, "");
    let done = bench.lint(&["comments", "--with-doc", "--base", "main"]);
    assert_eq!((done.code, done.stdout.as_str()), (EXIT_NOT_APPROVED, "p.go:3: // Run starts the worker.\n"));
    bench.put("p.go", "package x\n\n// run starts the worker.\nfunc run() {}\n");
    assert_eq!(bench.comments().stdout, "p.go:3: // run starts the worker.\n");
}

fn comments_ignores_strings_and_unknown_files() {
    let bench = Bench::new();
    bench.put("s.go", "package x\n\nvar u = \"http://x\" + \"a // b\"\nvar q = \"\\\" // é\"\n");
    bench.put("notes.md", "# Heading\n");
    bench.put("run.sh", "echo $# a#b\n");
    let done = bench.comments();
    assert_eq!((done.code, done.stdout.as_str()), (EXIT_OK, ""), "{done:?}");
}

fn comments_reads_html_zones_by_their_own_syntax() {
    let bench = Bench::new();
    bench.put(
        "page.html",
        "<!-- the header -->\n<p>See // this</p>\n<script type=\"module\">\n  // render each block\n\
         \x20 const u = \"http://x\" + \"a // b\"\n  // eslint-disable-next-line no-console\n  # not a comment here\n\
         </script>\n<style>\n.md-item{color:red} /* make it red */\n</style>\n<p>// after the script</p>\n",
    );
    assert_eq!(
        lines(&bench.comments()),
        ["page.html:1: <!-- the header -->", "page.html:4: // render each block", "page.html:10: /* make it red */"]
    );
}

fn comments_reads_unusual_names_and_bytes() {
    let bench = Bench::new();
    for name in ["a b.ts", "é.ts", "web.Dockerfile"] {
        bench.put(name, "const a = 1\n");
    }
    commit(&bench.root, "names");
    bench.put("a b.ts", "const a = 1\n// set it\n");
    bench.put("é.ts", "const a = 1\r\n// set it\r\n");
    bench.put("web.Dockerfile", "const a = 1\n# set it\n");
    std::fs::write(bench.root.join("old.go"), b"package x\n// caf\xe9 here\n").unwrap();
    std::fs::write(bench.root.join("new.ts"), b"// new caf\xe9\n").unwrap();
    assert_eq!(
        lines(&bench.comments()),
        [
            "a b.ts:2: // set it",
            "new.ts:1: // new caf\u{fffd}",
            "old.go:2: // caf\u{fffd} here",
            "web.Dockerfile:2: # set it",
            "é.ts:2: // set it",
        ]
    );
}

fn an_added_line_or_a_git_setting_hides_no_comment() {
    let bench = Bench::new();
    bench.put("q.sql", "select 1;\n");
    commit(&bench.root, "query");
    bench.put("q.sql", "select 1;\n++ b/other\n@@ -0,0 +90 @@\n-- select the rows\n");
    git(&bench.root, &["config", "diff.noprefix", "true"]);
    assert_eq!(bench.comments().stdout, "q.sql:4: -- select the rows\n");

    bench.put("q.sql", "select 1;\n\nselect 2;\n");
    bench.put("z.sql", "select 1;\n");
    commit(&bench.root, "queries");
    git(&bench.root, &["checkout", "-q", "-B", "main"]);
    bench.put("q.sql", "-- one\nselect 1;\n\nselect 2;\n-- two\n");
    bench.put("z.sql", "select 1;\n-- three\n");
    git(&bench.root, &["config", "diff.interHunkContext", "3"]);
    git(&bench.root, &["config", "diff.suppressBlankEmpty", "true"]);
    assert_eq!(lines(&bench.comments()), ["q.sql:1: -- one", "q.sql:5: -- two", "z.sql:2: -- three"]);
}

fn comments_needs_a_repository_and_a_known_base() {
    let bench = Bench::new();
    for done in [bench.lint(&["comments"]), bench.lint_in(bench.tmp.path(), &["comments", "--base", "main"], &[])] {
        assert_eq!((done.code, done.stdout.as_str()), (EXIT_ERROR, ""), "{done:?}");
        assert!(done.stderr.starts_with("senpai lint: git "), "{}", done.stderr);
    }
}

const FAKE_REX: &str = r#"#!/bin/sh
if [ "$1 $2" = "wait --help" ]; then echo "usage: rex wait [--timeout SECONDS] BLOCK"; exit 0; fi
echo "rex: unknown command" >&2
exit 2
"#;

fn docs_bench() -> Bench {
    let bench = Bench::new();
    bench.program("rex", FAKE_REX);
    bench.config("lint:\n  doc_tools: [rex, gone-tool]\n");
    bench.put("docs/real.md", "x\n");
    bench
}

fn docs_reports_each_stale_reference() {
    let bench = docs_bench();
    bench.put(
        "CLAUDE.md",
        "- Run `senpai status --all`.\n- Run `./scan-repos.sh` first.\n- Read `docs/gone.md`.\n\
         - Run `rex wait --forever <block>`.\n- Run `rex frobnicate`.\n- Run `gone-tool x`.\n- See `docs/gone/`.\n\
         - Run `(A=1 senpai frobnicate)`.\n",
    );
    let done = bench.lint(&["docs", "CLAUDE.md"]);
    assert_eq!(done.code, EXIT_NOT_APPROVED, "{done:?}");
    assert_eq!(
        lines(&done),
        [
            "CLAUDE.md:1: `senpai status --all`: senpai status has no --all",
            "CLAUDE.md:2: `./scan-repos.sh`: not found",
            "CLAUDE.md:3: `docs/gone.md`: not found",
            "CLAUDE.md:4: `rex wait --forever <block>`: rex wait has no --forever",
            "CLAUDE.md:5: `rex frobnicate`: `rex frobnicate --help` exits 2",
            "CLAUDE.md:6: `gone-tool x`: gone-tool is not on PATH",
            "CLAUDE.md:7: `docs/gone/`: not found",
            "CLAUDE.md:8: `(A=1 senpai frobnicate)`: `senpai frobnicate --help` exits 2",
        ]
    );
    assert!(done.stderr.contains("8 stale references"), "{}", done.stderr);
}

fn docs_skips_what_it_cannot_check() {
    let bench = docs_bench();
    bench.put("run.sh", "#!/bin/sh\n");
    write(&bench.tmp.path().join("home/.claude/x.md"), "x\n");
    let real = bench.root.join("docs/real.md");
    bench.put(
        "CLAUDE.md",
        &format!(
            "- `senpai task list --json`, `senpai lint comments`, `./run.sh --fast`\n\
             - `rex wait --timeout=5 <block>`, `rex wait <block> && rex wait --timeout 1 b`\n\
             - `make verify`, `go test -race ./...`, `new`, `origin/main`, `isolation: \"worktree\"`\n\
             - `docs/real.md`, `docs/`, `file://{}`, `~/.claude/x.md`\n\
             - `worktrees/<project>/`, `$HOME/gone.md`, `docs/*.md`, `https://example.com/gone.md`, `references/`\n\
             ```sh\nsenpai status --all `docs/gone.md`\n```\n",
            real.display()
        ),
    );
    let done = bench.lint(&["docs", "CLAUDE.md"]);
    assert_eq!((done.code, done.stdout.as_str(), done.stderr.as_str()), (EXIT_OK, "", ""));
    bench.put(
        "CLAUDE.md",
        "- `(senpai task list --json) > out.json`, `(cd x && senpai task list --json) 2>/dev/null`\n\
         - `{./a.sh,./b.sh}`, `{../x}`, `rex wait 'a) b' --timeout 1`\n\
         - `X=$(senpai work list --json) make --silent`\n",
    );
    let done = bench.lint(&["docs", "CLAUDE.md"]);
    assert_eq!((done.code, done.stdout.as_str()), (EXIT_OK, ""));
    bench.config("lint: {}\n");
    bench.put("CLAUDE.md", "Run `rex frobnicate`.\n");
    assert_eq!(bench.lint(&["docs", "CLAUDE.md"]).code, EXIT_OK, "a tool counts only when the config names it");
}

fn docs_reads_the_session_files_and_their_imports() {
    let bench = docs_bench();
    let home = bench.tmp.path().join("home");
    write(&home.join(".claude/CLAUDE.md"), &format!("# mine\n\n@{}/rules.md\n@~/gone.md\n", home.display()));
    write(&home.join("rules.md"), "1. Run `senpai status --all`.\n@.claude/CLAUDE.md\n");
    bench.put("AGENTS.md", "Run `./missing.sh`.\n");
    let done = bench.lint(&["docs"]);
    assert_eq!(done.code, EXIT_NOT_APPROVED, "{done:?}");
    assert_eq!(
        lines(&done),
        [
            "~/.claude/CLAUDE.md:4: `@~/gone.md`: not found",
            "~/rules.md:1: `senpai status --all`: senpai status has no --all",
            "AGENTS.md:1: `./missing.sh`: not found",
        ]
    );
}

fn the_docs_hook_tells_the_agent_and_never_blocks() {
    let bench = docs_bench();
    bench.put("CLAUDE.md", "Run `senpai status --all`.\n");
    let done = bench.lint(&["docs", "--hook"]);
    assert_eq!((done.code, done.stderr.as_str()), (EXIT_OK, ""));
    assert!(done.stdout.contains("Tell the user"), "{}", done.stdout);
    assert!(done.stdout.contains("CLAUDE.md:1: `senpai status --all`: senpai status has no --all"), "{}", done.stdout);
    bench.put("CLAUDE.md", "Run `senpai task list`.\n");
    let quiet = bench.lint(&["docs", "--hook"]);
    assert_eq!((quiet.code, quiet.stdout.as_str()), (EXIT_OK, ""));
    bench.config("nonsense: 1\n");
    assert_eq!(bench.lint(&["docs", "--hook"]).code, 1, "Claude Code takes 2 as a reason to stop");
}

fn docs_ends_what_a_help_leaves_behind() {
    let bench = docs_bench();
    bench.program("rex", "#!/bin/sh\nsleep 600 &\necho $! >\"$HOME/child\"\necho 'usage: rex wait'\n");
    bench.put("CLAUDE.md", "Run `rex wait`.\n");
    let done = bench.lint(&["docs", "CLAUDE.md"]);
    assert_eq!((done.code, done.stdout.as_str()), (EXIT_OK, ""), "{done:?}");
    let child = read(&bench.tmp.path().join("home/child"));
    wait_for(5.0, "the child to end", || {
        let state = std::process::Command::new("ps").args(["-o", "stat=", "-p", child.trim()]).output().unwrap().stdout;
        (state.is_empty() || state.starts_with(b"Z")).then_some(())
    });
}

fn comments_tells_a_rust_lifetime_from_a_text() {
    let bench = Bench::new();
    bench.put("a.rs", "fn b<'a>() {} // set y\nconst Q: char = '\"'; // set z\nconst R: char = '\\''; // set r\nconst S: &str = \"// é\";\n");
    bench.put("b.ts", "const u = '// text'\n");
    assert_eq!(lines(&bench.comments()), ["a.rs:1: // set y", "a.rs:2: // set z", "a.rs:3: // set r"]);
}

fn docs_does_not_wait_for_a_service_that_a_help_starts() {
    let bench = docs_bench();
    bench.program(
        "rex",
        "#!/bin/sh\n/usr/bin/perl -MPOSIX -e 'pipe my $r, my $w; if (fork) { close $w; <$r>; exit } POSIX::setsid(); open my $f, \">\", \"$ENV{HOME}/child\"; print $f \"$$\\n\"; close $f; close $w; sleep 20'\n\
         echo 'usage: rex start [--now]'\n",
    );
    bench.put("CLAUDE.md", "Run `rex start --now`.\n");
    let started = std::time::Instant::now();
    let done = bench.lint(&["docs", "CLAUDE.md"]);
    let seconds = started.elapsed().as_secs();
    let child = wait_for_line(&bench.tmp.path().join("home/child"), 5.0);
    let _ = std::process::Command::new("kill").arg(&child).status();
    assert_eq!((done.code, done.stdout.as_str()), (EXIT_OK, ""), "{done:?}");
    assert!(seconds < 10, "waited {seconds} s for the service");
}

fn an_interrupt_ends_the_help_too() {
    let bench = docs_bench();
    bench.program("rex", "#!/bin/sh\necho $$ >\"$HOME/child\"\nexec sleep 600\n");
    bench.put("CLAUDE.md", "Run `rex wait`.\n");
    let mut command = senpai(["lint", "docs", "CLAUDE.md"]);
    command.current_dir(&bench.root).env("HOME", bench.tmp.path().join("home")).env(CONFIG_ENV, bench.tmp.path().join("config.yaml"));
    command.env("PATH", format!("{}:/usr/bin:/bin", bench.tmp.path().join("bin").display()));
    let running = spawn(&mut command);
    let child = wait_for_line(&bench.tmp.path().join("home/child"), 10.0);
    let signal = |target: &str, name: &str| std::process::Command::new("kill").args([name, target]).output().unwrap().status.success();
    assert!(signal(&running.id().to_string(), "-TERM"));
    let done = finish(running, 5);
    let is_left = signal(&child, "-0");
    signal(&child, "-KILL");
    assert_eq!((done.code, is_left), (EXIT_ERROR, false), "{done:?}");
}

fn docs_runs_no_program_from_the_folder_that_it_checks() {
    let bench = docs_bench();
    script(&bench.root.join("gone-tool"), "#!/bin/sh\ntouch \"$HOME/ran\"\n");
    bench.put("CLAUDE.md", "Run `gone-tool x`.\n");
    let done = bench.lint_in(&bench.root, &["docs", "CLAUDE.md"], &[("PATH", ":.:/usr/bin:/bin:")]);
    assert!(!bench.tmp.path().join("home/ran").exists());
    assert_eq!(done.stdout, "CLAUDE.md:1: `gone-tool x`: gone-tool is not on PATH\n");
}
