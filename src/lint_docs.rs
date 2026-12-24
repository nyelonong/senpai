use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fancy_regex::Regex;

use crate::lint::Findings;
use crate::os;
use crate::reviewer::{self, interrupted, shlex_split, SignalGuard};
use crate::work::{failed, Outcome};

const SESSION_FILES: [&str; 3] = ["~/.claude/CLAUDE.md", "CLAUDE.md", "AGENTS.md"];
const OWN_NAME: &str = "senpai";
const HELP_WAIT: Duration = Duration::from_secs(10);
const OUTPUT_WAIT: Duration = Duration::from_secs(1);
const PLACEHOLDER: [char; 9] = ['<', '>', '$', '*', '?', '{', '}', '[', ']'];

static SPAN: LazyLock<Regex> = LazyLock::new(|| compile(r"(`+)(.+?)\1"));
static FENCE: LazyLock<Regex> = LazyLock::new(|| compile(r"^\s*(```|~~~)"));
static IMPORT: LazyLock<Regex> = LazyLock::new(|| compile(r"^@(\S+)$"));
static SEGMENT: LazyLock<Regex> = LazyLock::new(|| compile(r"&&|\|\||[;|\n]"));
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| compile(r"^[A-Za-z_][A-Za-z0-9_]*="));
static SUBCOMMAND: LazyLock<Regex> = LazyLock::new(|| compile(r"^[a-z][a-z0-9-]*$"));
static EXTENSION: LazyLock<Regex> = LazyLock::new(|| compile(r"\.[A-Za-z0-9]+$"));

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("reference pattern")
}

fn matches(pattern: &Regex, text: &str) -> bool {
    pattern.is_match(text).unwrap_or(false)
}

fn expand(path: &str) -> PathBuf {
    os::os_path(&os::expanduser(path.as_bytes())).to_path_buf()
}

fn real(path: &Path) -> PathBuf {
    os::os_path(&os::realpath(&os::path_bytes(path))).to_path_buf()
}

fn shown(path: &Path) -> String {
    let below = |folder: PathBuf, prefix: &str| path.strip_prefix(folder).ok().map(|rest| format!("{prefix}{}", rest.display()));
    below(real(Path::new(".")), "").or_else(|| below(real(&expand("~")), "~/")).unwrap_or_else(|| path.display().to_string())
}

fn as_certain_path(span: &str) -> Option<&str> {
    let text = span.strip_prefix("file://").unwrap_or(span);
    if text.contains("://") || text.contains(char::is_whitespace) || text.contains(PLACEHOLDER) {
        return None;
    }
    let trimmed = text.trim_end_matches('/');
    let is_folder = text.ends_with('/') && trimmed.contains('/');
    let is_file = text.contains('/') && matches(&EXTENSION, trimmed);
    (is_folder || is_file).then_some(text)
}

fn with_spaced_parentheses(segment: &str) -> String {
    let mut spaced = String::with_capacity(segment.len());
    let mut quote = None;
    let mut characters = segment.chars();
    while let Some(c) = characters.next() {
        match quote {
            None if c == '(' || c == ')' => {
                spaced.extend([' ', c, ' ']);
                continue;
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            Some(open) if c == open => quote = None,
            _ => {}
        }
        spaced.push(c);
        if c == '\\' && quote != Some('\'') {
            spaced.extend(characters.next());
        }
    }
    spaced
}

fn command_words(segment: &str) -> Vec<String> {
    let mut words = shlex_split(&with_spaced_parentheses(segment))
        .unwrap_or_else(|_| segment.split_whitespace().map(str::to_string).collect());
    while words.last().is_some_and(|word| word == ")" || word == "}") {
        words.pop();
    }
    words.into_iter().skip_while(|word| ["(", "{", "!"].contains(&word.as_str()) || matches(&ASSIGNMENT, word)).collect()
}

fn names_flag(help: &str, flag: &str) -> bool {
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    help.match_indices(flag)
        .any(|(at, _)| !help[..at].ends_with(is_name) && !help[at + flag.len()..].starts_with(is_name))
}

struct Help {
    status: ExitStatus,
    text: String,
}

struct PartialOutput {
    bytes: Arc<Mutex<Vec<u8>>>,
    ended: Receiver<()>,
}

impl PartialOutput {
    fn start(mut source: impl Read + Send + 'static) -> Self {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let (end, ended) = channel();
        let shared = bytes.clone();
        std::thread::spawn(move || {
            let mut chunk = [0; 8192];
            while let Ok(count @ 1..) = source.read(&mut chunk) {
                shared.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(&chunk[..count]);
            }
            let _ = end.send(());
        });
        Self { bytes, ended }
    }

    fn text(self) -> String {
        let _ = self.ended.recv_timeout(OUTPUT_WAIT);
        String::from_utf8_lossy(&self.bytes.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
    }
}

fn ask_help(program: &Path, subcommands: &[String], wait: Duration) -> Outcome<Option<Help>> {
    let _signals = SignalGuard::install(&[libc::SIGINT, libc::SIGTERM]);
    let Ok(mut child) = reviewer::start(Command::new(program).args(subcommands).arg("--help")) else { return Ok(None) };
    let output = child.stdout.take().map(PartialOutput::start);
    let errors = child.stderr.take().map(PartialOutput::start);
    let deadline = Instant::now() + wait;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline && !interrupted() => std::thread::sleep(Duration::from_millis(5)),
            _ => break None,
        }
    };
    // SAFETY: signals the process group that `start` created; a group that is
    // already gone only returns ESRCH.
    unsafe {
        libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
    }
    let _ = child.wait();
    if interrupted() {
        return Err("the check was interrupted".into());
    }
    let text = [output, errors].into_iter().flatten().map(PartialOutput::text).collect::<Vec<_>>().join("\n");
    Ok(status.map(|status| Help { status, text }))
}

fn running_senpai() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

fn installed(tool: &str) -> Option<PathBuf> {
    os::programs(tool).find(|program| program.is_absolute())
}

struct Checker {
    tools: Vec<String>,
    helps: HashMap<Vec<String>, Option<Help>>,
    seen: HashSet<PathBuf>,
    found: Vec<String>,
}

impl Checker {
    fn command_problem(&mut self, segment: &str, folder: &Path) -> Outcome<Option<String>> {
        let words = command_words(segment);
        let Some(tool) = words.first().filter(|word| !word.contains(PLACEHOLDER)) else { return Ok(None) };
        if tool.starts_with("./") || tool.starts_with("../") {
            return Ok((!folder.join(tool).exists()).then(|| "not found".to_string()));
        }
        if tool != OWN_NAME && !self.tools.contains(tool) {
            return Ok(None);
        }
        let Some(program) = (if tool == OWN_NAME { running_senpai() } else { installed(tool) }) else {
            return Ok(Some(format!("{tool} is not on PATH")));
        };
        let rest: Vec<&String> = words[1..].iter().take_while(|word| *word != "--" && *word != ")").collect();
        let subcommands: Vec<String> = rest.iter().take_while(|word| matches(&SUBCOMMAND, word)).map(|word| word.to_string()).collect();
        let command = [&[tool.clone()][..], &subcommands].concat();
        let name = command.join(" ");
        let help = match self.helps.entry(command) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(place) => place.insert(ask_help(&program, &subcommands, HELP_WAIT)?),
        };
        let Some(help) = help else {
            return Ok(Some(format!("`{name} --help` did not finish")));
        };
        if !help.status.success() {
            let code = help.status.code().map_or(help.status.to_string(), |code| code.to_string());
            return Ok(Some(format!("`{name} --help` exits {code}")));
        }
        let mut flags = rest.iter().filter(|word| word.starts_with("--")).map(|word| word.split('=').next().unwrap_or(word));
        let unknown = flags.find(|flag| *flag != "--help" && !names_flag(&help.text, flag));
        Ok(unknown.map(|flag| format!("{name} has no {flag}")))
    }

    fn span_problem(&mut self, span: &str, folder: &Path) -> Outcome<Option<String>> {
        if let Some(path) = as_certain_path(span) {
            return Ok((!folder.join(expand(path)).exists()).then(|| "not found".to_string()));
        }
        if span.starts_with('@') || span.contains("://") {
            return Ok(None);
        }
        for segment in SEGMENT.split(span).flatten() {
            if let Some(problem) = self.command_problem(segment, folder)? {
                return Ok(Some(problem));
            }
        }
        Ok(None)
    }

    fn read(&mut self, path: &Path) -> Outcome<()> {
        let path = real(path);
        if !self.seen.insert(path.clone()) {
            return Ok(());
        }
        let bytes = std::fs::read(&path).map_err(|e| failed("read", &path, &e))?;
        let folder = path.parent().unwrap_or(Path::new("/"));
        let mut imports = Vec::new();
        let mut is_fenced = false;
        for (index, line) in String::from_utf8_lossy(&bytes).lines().enumerate() {
            if matches(&FENCE, line) {
                is_fenced = !is_fenced;
                continue;
            }
            if is_fenced {
                continue;
            }
            let place = || format!("{}:{}", shown(&path), index + 1);
            if let Ok(Some(import)) = IMPORT.captures(line.trim()) {
                let name = import.get(1).map_or("", |found| found.as_str());
                let target = folder.join(expand(name));
                if target.is_file() {
                    imports.push(target);
                } else {
                    self.found.push(format!("{}: `@{name}`: not found", place()));
                }
                continue;
            }
            for span in SPAN.captures_iter(line).flatten() {
                let span = span.get(2).map_or("", |found| found.as_str()).trim();
                if let Some(problem) = self.span_problem(span, folder)? {
                    self.found.push(format!("{}: `{span}`: {problem}", place()));
                }
            }
        }
        imports.iter().try_for_each(|import| self.read(import))
    }
}

pub(crate) fn find(files: &[String], tools: Vec<String>) -> Outcome<Findings> {
    let missing: Vec<&str> = files.iter().map(String::as_str).filter(|name| !Path::new(name).is_file()).collect();
    if !missing.is_empty() {
        return Err(format!("no such file: {}", missing.join(", ")));
    }
    let paths: Vec<PathBuf> = if files.is_empty() {
        SESSION_FILES.iter().map(|name| expand(name)).filter(|path| path.is_file()).collect()
    } else {
        files.iter().map(PathBuf::from).collect()
    };
    let mut checker = Checker { tools, helps: HashMap::new(), seen: HashSet::new(), found: Vec::new() };
    paths.iter().try_for_each(|path| checker.read(path))?;
    let advice = format!("senpai lint docs: {} stale references; fix the document, not the check", checker.found.len());
    Ok(Findings { lines: checker.found, advice })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_help_that_never_ends_is_given_up() {
        let started = Instant::now();
        let slow = ["-c".to_string(), "sleep 600".to_string()];
        assert!(ask_help(Path::new("/bin/sh"), &slow, Duration::from_millis(100)).unwrap().is_none());
        assert!(started.elapsed() < Duration::from_secs(60));
    }

    #[test]
    fn a_flag_is_a_whole_word_of_the_help() {
        assert!(names_flag("  --base REF, --with-doc", "--base"));
        assert!(names_flag("[--base=REF]", "--base"));
        assert!(!names_flag("--base-ref and ---base", "--base"));
    }
}
