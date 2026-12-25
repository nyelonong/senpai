//! `senpai guard AGENT`, the command hook of the agents.
//! What it cannot check becomes a question.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use crate::config::AskBefore;
use crate::json::{self, Object, Value};
use crate::os;
use crate::pystr::PyStr;

const USAGE: &str = "usage: senpai guard {claude,pi,agy}\n";
const HELP: &str = "usage: senpai guard {claude,pi,agy}

The hook that runs before each command of an agent: one event of that agent on
stdin, the answer on stdout. It asks the person when the command names one that
`ask_before` lists in a .workbench.yaml of the working folder, of a folder that
the command names, or of a folder above them. Without such a list it asks nothing.

It also asks when it cannot read the event or a settings file, or needs more than
5 seconds. `senpai install --agents` puts it into the settings of the agents.
";
/// Shorter than the time after which an agent gives up on a hook and runs the command.
const TIME_LIMIT: Duration = Duration::from_secs(5);
const MAX_EVENT_BYTES: u64 = 4 * 1024 * 1024;
/// No system opens a longer path.
const MAX_PATH_BYTES: usize = 4096;
/// A variable, the output of a command or a version can hold several words, so it counts as an option.
const UNKNOWN_WORDS: &str = "-";

#[derive(Clone, Copy)]
enum Agent {
    Claude,
    Pi,
    Agy,
}

struct Shape {
    names: &'static [(&'static [&'static str], &'static str)],
    command: &'static [&'static str],
    folders: &'static [&'static [&'static str]],
}

fn at<'a>(event: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(event, |value, key| value.get(key))
}

impl Agent {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "claude" => Some(Self::Claude),
            "pi" => Some(Self::Pi),
            "agy" => Some(Self::Agy),
            _ => None,
        }
    }

    fn shape(self) -> Shape {
        match self {
            Self::Claude => Shape { names: &[(&["tool_name"], "Bash")], command: &["tool_input", "command"], folders: &[&["cwd"]] },
            Self::Pi => Shape { names: &[(&["event"], "tool_call"), (&["tool"], "bash")], command: &["input", "command"], folders: &[&["cwd"]] },
            Self::Agy => Shape {
                names: &[(&["hookEventName"], "PreToolUse"), (&["toolCall", "name"], "run_command")],
                command: &["toolCall", "args", "CommandLine"],
                folders: &[&["cwd"], &["toolCall", "args", "Cwd"]],
            },
        }
    }

    fn command(self, event: &Value) -> Result<Option<(&str, PathBuf)>, String> {
        let Shape { names, command, folders } = self.shape();
        if names.iter().any(|(path, wanted)| at(event, path).is_some_and(|name| name.as_pystr().is_some() && !name.is_str(wanted))) {
            return Ok(None);
        }
        let command = at(event, command).and_then(Value::as_pystr).and_then(PyStr::as_str).ok_or("the event names no command")?;
        let mut folder = PathBuf::from(os::os_string(os::getcwd()));
        for path in folders {
            match at(event, path) {
                None | Some(Value::Null) => {}
                Some(value) => folder.push(value.as_pystr().and_then(PyStr::as_str).ok_or("the working folder in the event is not text")?),
            }
        }
        if folder.as_os_str().len() > MAX_PATH_BYTES {
            return Err("the working folder in the event is too long".into());
        }
        Ok(Some((command, folder)))
    }

    fn answer(self, question: Option<&str>) -> String {
        let answer = match (self, question) {
            (Self::Claude, None) => return String::new(),
            (Self::Claude, Some(question)) => {
                let output = Object::new().with("hookEventName", "PreToolUse").with("permissionDecision", "ask").with("permissionDecisionReason", question);
                Object::new().with("hookSpecificOutput", Value::Object(output))
            }
            (_, None) => Object::new(),
            (Self::Pi, Some(question)) => Object::new().with("ask", question),
            (Self::Agy, Some(question)) => Object::new().with("decision", "force_ask").with("reason", question),
        };
        json::dumps(&Value::Object(answer), json::DEFAULT) + "\n"
    }
}

fn plain_words(text: &str, escapes_break: bool) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' | '\'' => continue,
            '\\' => {
                let next = letters.peek().copied();
                let is_break = escapes_break && matches!(next, Some('n' | 'r' | 't'));
                if is_break || next == Some('\n') {
                    letters.next();
                }
                if !is_break {
                    continue;
                }
            }
            '$' | '`' | '@' => words.extend([std::mem::take(&mut word), UNKNOWN_WORDS.into()]),
            _ if letter.is_alphanumeric() || "-_./".contains(letter) => {
                word.push(letter.to_ascii_lowercase());
                continue;
            }
            _ => {}
        }
        words.push(std::mem::take(&mut word));
    }
    words.push(word);
    let without_folder = |word: String| if word.starts_with('-') { word } else { word.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string() };
    words.into_iter().map(without_folder).filter(|word| !word.is_empty()).collect()
}

fn with_home(text: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    text.replace("${HOME}", &home).replace("$HOME", &home)
}

fn listed_words(listed: &str) -> Vec<String> {
    plain_words(&with_home(listed), false).into_iter().filter(|word| word != UNKNOWN_WORDS).collect()
}

fn in_order_around_options(words: &[String], wanted: &[String]) -> bool {
    let mut is_next = vec![false; wanted.len() + 1];
    let mut has_option = vec![false; wanted.len() + 1];
    for word in words {
        for count in (0..wanted.len()).rev() {
            let is_here = count == 0 || is_next[count] || has_option[count];
            has_option[count] |= is_next[count] && (word.starts_with('-') || wanted[count].starts_with('-'));
            is_next[count + 1] = is_here && *word == wanted[count];
        }
        if is_next[wanted.len()] {
            return true;
        }
    }
    false
}

fn words_for_folders(text: &str, words: &mut Vec<String>) {
    let ends_word = |letter: char| letter.is_whitespace() || ";|&()<>{}`".contains(letter);
    let mut word = String::new();
    let mut quote = None;
    let mut was_quoted = false;
    let mut letters = text.chars();
    loop {
        let ends_item = std::mem::take(&mut was_quoted);
        match (letters.next(), quote) {
            (Some(letter), Some(open)) if letter == open => (quote, was_quoted) = (None, true),
            (Some('\\'), None | Some('"')) => word.extend(letters.next()),
            (Some(letter @ ('"' | '\'')), None) => quote = Some(letter),
            (Some(letter), _) if quote.is_some() || !(ends_word(letter) || ends_item && ",])".contains(letter)) => word.push(letter),
            (end, _) => {
                if !word.is_empty() {
                    let word = std::mem::take(&mut word);
                    let is_quoted_text = word.contains(|letter| ends_word(letter) || "\"'\\".contains(letter));
                    words.push(word.clone());
                    words.extend(word.split_once('=').map(|(_, value)| value.to_string()));
                    if is_quoted_text {
                        words_for_folders(&word, words);
                    } else if word.contains(['=', ',']) {
                        words.extend(word.split(['=', ',']).filter(|part| !part.is_empty()).map(str::to_string));
                    }
                }
                if end.is_none() {
                    return;
                }
            }
        }
    }
}

fn read_named_folders(command: &str, start: PathBuf, settings: &mut AskBefore) -> Result<(), String> {
    settings.read(&start)?;
    let mut words = Vec::new();
    words_for_folders(&with_home(command), &mut words);
    let mut bases = vec![start];
    let mut seen = HashSet::new();
    let mut goes_there = false;
    for word in &words {
        let word = match word.strip_prefix("-C") {
            Some(folder) if !folder.is_empty() => {
                goes_there = true;
                folder
            }
            _ if goes_there && word.starts_with('-') && word != "-C" => continue,
            _ => word,
        };
        let is_new = seen.insert(word);
        if word.len() <= MAX_PATH_BYTES && (is_new || goes_there) {
            let path = os::os_string(os::expanduser(word.as_bytes()));
            let mut found = Vec::new();
            for base in &bases {
                let folder = base.join(&path);
                if word.contains(['/', '~']) || folder.symlink_metadata().is_ok() {
                    settings.read(&folder)?;
                }
                if goes_there && folder.is_dir() && !bases.contains(&folder) && !found.contains(&folder) {
                    found.push(folder);
                }
            }
            if !found.is_empty() {
                bases.append(&mut found);
                seen.clear();
            }
        }
        goes_there = ["cd", "pushd", "-C"].contains(&word);
    }
    Ok(())
}

fn read_event() -> Result<Value, String> {
    let mut input = Vec::new();
    let mut stdin = std::io::stdin().lock();
    stdin.by_ref().take(MAX_EVENT_BYTES + 1).read_to_end(&mut input).map_err(|e| format!("unable to read the event: {e}"))?;
    if input.len() as u64 > MAX_EVENT_BYTES {
        // An agent that cannot write its whole event can take the hook for a failed one.
        let _ = std::io::copy(&mut stdin, &mut std::io::sink());
        return Err("the event is too long".into());
    }
    let text = std::str::from_utf8(&input).map_err(|e| format!("the event is not UTF-8: {e}"))?;
    json::loads_str(text).map_err(|e| format!("the event is not JSON: {e}"))
}

fn question(agent: Agent) -> Result<Option<String>, String> {
    let event = read_event()?;
    let Some((command, folder)) = agent.command(&event)? else { return Ok(None) };
    let mut settings = AskBefore::default();
    read_named_folders(command, folder, &mut settings)?;
    if settings.lists.is_empty() {
        return Ok(None);
    }
    let readings = [plain_words(command, false), plain_words(command, true)];
    for (file, commands) in &settings.lists {
        for listed in commands {
            let wanted = listed_words(listed);
            if readings.iter().any(|words| in_order_around_options(words, &wanted)) {
                return Ok(Some(format!("`{listed}` needs your approval: it is in ask_before of {}", file.display())));
            }
        }
    }
    Ok(None)
}

fn within_the_limit(agent: Agent) -> Result<Option<String>, String> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || send.send(question(agent)));
    receive.recv_timeout(TIME_LIMIT).unwrap_or_else(|end| match end {
        RecvTimeoutError::Timeout => Err(format!("no answer after {} seconds", TIME_LIMIT.as_secs())),
        RecvTimeoutError::Disconnected => Err("it crashed".into()),
    })
}

pub fn main(argv: &[PyStr]) -> i32 {
    let words: Vec<String> = argv.iter().map(PyStr::display).collect();
    let agent = match words.as_slice() {
        [help] if help == "-h" || help == "--help" => {
            print!("{HELP}");
            return crate::EXIT_OK;
        }
        [name] => Agent::parse(name),
        _ => None,
    };
    let Some(agent) = agent else {
        eprintln!("{USAGE}senpai guard: error: name the agent of the hook: claude, pi or agy");
        return crate::EXIT_ERROR;
    };
    let question = within_the_limit(agent)
        .unwrap_or_else(|problem| Some(format!("senpai could not check this command, so look at it yourself. Reason: {problem}")));
    let mut out = std::io::stdout().lock();
    match out.write_all(agent.answer(question.as_deref()).as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => crate::EXIT_OK,
        Err(_) => crate::EXIT_ERROR,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(command: &str, listed: &str) -> bool {
        let wanted = listed_words(listed);
        [false, true].iter().any(|escapes_break| in_order_around_options(&plain_words(command, *escapes_break), &wanted))
    }

    #[test]
    fn a_listed_command_is_found_whatever_stands_around_it() {
        for command in [
            "git push", "git push -u origin feat", "if true; then git push; fi", "sleep 1 & git push", "sleep 1&git push", "(git push)", "{ git push; }",
            "bash -c \"git push\"", "bash -c 'git push'", "sh -c \"cd x && git \\\"push\\\"\"", "env X=1 git push", "X=1 git push", "/usr/bin/git push",
            "$(git push)", "`git push`", "echo \"$(git push)\"", "rtk git push", "sudo -u ada git push", "xargs git push", "time git push", "! git push",
            "git -C dir push", "git -c a=b push", "git -c 'user.name=A B' push", "git -C 'my dir' push", "git -C \"$(cd .. && pwd)\" push",
            "git -C $(cd .. && pwd) push", "git --no-pager push", "git --git-dir=/x/.git --work-tree /x push", "git \\\n  push", "gi\\\nt push", "git\tpush",
            "\\git push", "g'i't pu\"sh\"", "'git' 'push'", "GIT push", "git add -u && git push", "false || git push", "yes | git push", "git push>log",
            "cat <<EOF\nit's\nEOF\ngit push", "cat <<EOF\nit's\nEOF\ngit -c 'x y' push", "printf 'cd x\\ngit push' | sh", "python3 -c 'run([\"git\", \"push\"])'",
            "eval git push", "nohup git push &", "for x in 1; do git push; done", "echo \u{e9}\u{1f600}; git push", "FOO=a\u{1b}b git push", "git\u{1c}push",
        ] {
            assert!(asks(command, "git push"), "{command}");
        }
        for (command, listed) in [
            ("kubectl -n shop apply -f x", "kubectl apply"), ("kubectl --context=shop apply", "kubectl apply"), ("gh -R pr/shop pr merge 3", "gh pr merge"),
            ("gh pr -R shop/api merge 3", "gh pr merge"), ("npm --prefix web publish", "npm publish"), ("\\npm publish", "npm publish"),
            ("/x/release.sh feat", "./release.sh"), ("bash release.sh", "./release.sh"), ("git push --force", "git push --force"), ("terraform destroy", "terraform"),
            ("npm run deploy:prod", "npm run deploy:prod"), ("git push origin main --force", "git push --force"), ("ls scripts", "scripts/"),
            ("npx wrangler@latest deploy", "wrangler deploy"), ("npx npm@10 publish", "npm publish"), ("npx @shop/tool@2 deploy", "tool deploy"), ("npx \"wrangler@>=3 <4\" deploy", "wrangler deploy"),
            ("npx wrangler@^3 deploy", "wrangler deploy"), ("npx wrangler@latest deploy", "npx wrangler@latest deploy"), ("ssh ada@prod.example.com uptime", "prod.example.com"), ("ssh h@git push", "git push"),
            ("~/bin/deploy.sh", "$HOME/bin/deploy.sh"), ("bash bin/deploy.sh", "${HOME}/bin/deploy.sh"), ("kubectl apply -f -", "kubectl apply -f -"),
            ("git $OPTS push", "git push"), ("git \"${ARGS[@]}\" push", "git push"), ("git $(opts) push", "git push"), ("git `opts` push", "git push"),
        ] {
            assert!(asks(command, listed), "{command}");
        }
    }

    #[test]
    fn another_command_is_not_a_listed_one() {
        for command in ["git status", "git stash push", "git pushx", "git log | grep push", "git commit -m 'the push guard'", "push git", "gitpush", "", "'\""] {
            assert!(!asks(command, "git push"), "{command}");
        }
        assert!(!asks("gh pr view 3; git merge x", "gh pr merge"));
        assert!(!asks("git push origin main", "git push --force"));
    }

    #[test]
    fn a_path_is_read_as_the_shell_reads_it() {
        let has = |command: &str, path: &str| {
            let mut words = Vec::new();
            words_for_folders(command, &mut words);
            assert!(words.iter().any(|word| word == path), "{command}: {words:?}");
        };
        for command in ["cd '/a b/c' && x", "cd \"/a b/c\"; x", "cd /a\\ b/c", "cd \"/a b\"/c", "bash -c \"cd '/a b/c'; x\"", "x \"--git-dir=/a b/c\"", "GIT_DIR='/a b/c' x"] {
            has(command, "/a b/c");
        }
        has("(cd /a/c)", "/a/c");
        has("x --work-tree=/a/c push", "/a/c");
        has("x --work-tree=/a,c=1 push", "/a,c=1");
        has("cd /a,c=1 && x", "/a,c=1");
        has("[\"-C\",\"/a/c\"]", "/a/c");
        has("[\"git\", \"-C\", \"..\"]", "-C");
        has("cat <<EOF\nit's\nEOF\ncd '/a/c' && x", "/a/c");
    }
}
