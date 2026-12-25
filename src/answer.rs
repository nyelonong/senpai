//! `senpai answer`: the agent waits for the questions that the person asks in an
//! open review, and answers them. It cannot decide the review.

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::git::SystemGit;
use crate::json::{self, Object, Value};
use crate::pystr::PyStr;
use crate::recovery::ANSWER_KEY;
use crate::request::{self, PROTOCOL_VERSION};
use crate::reviewer::Starter;
use crate::snapshot::collect_snapshot;
use crate::watch::{Event, Watch};
use crate::work::{failed, usage, Arguments, Outcome};
use crate::{agents, diag, html, inbox, ledger, os, talk};

const USAGE: &str = "usage: senpai answer --recovery-dir DIR [--question N --text TEXT [--change TEXT]]\n";
const HELP: &str = "usage: senpai answer --recovery-dir DIR [--question N --text TEXT [--change TEXT]]

Wait for a question that the person asks in the open review of DIR, and print it
as JSON. DIR is the --recovery-dir of `senpai review` or `senpai review-doc`.
Run it in the background, so that you can go on talking in the chat.

  --question N    first answer question N, then wait for the next question
  --text TEXT     the answer, plain text; - reads stdin
  --change TEXT   a change that you propose; the person accepts it or keeps the code

The page offers questions only after this command ran once. It cannot approve a
review, and it says on the page when the reviewed files changed.

exit codes: 0 a question, 1 the review is over, 2 an error
";
const FOLDER_WAIT: Duration = Duration::from_secs(10);
const AGENT_GONE: &str = "the program that started this command is gone, so it takes no question";

struct Review {
    folder: PathBuf,
    id: Value,
}

enum Phase {
    Starts,
    /// The address is there, but not its last character. The watch of the folder
    /// does not see the rest come.
    Writes,
    Open,
    Over,
}

fn read_json(path: &Path) -> Outcome<Option<Value>> {
    match fs::read_to_string(path) {
        Ok(text) => json::loads_str(&text).map(Some).map_err(|error| format!("{}: {error}", path.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed("read", path, &error)),
    }
}

impl Review {
    /// An agent can start this command at the same time as the review.
    fn find(folder: &str) -> Outcome<Self> {
        let folder = os::os_path(&os::realpath(folder.as_bytes())).to_path_buf();
        let until = Instant::now() + FOLDER_WAIT;
        let id = loop {
            if let Some(process) = read_json(&folder.join("process.json")).ok().flatten() {
                break process.get("review_id").cloned().unwrap_or(Value::Null);
            }
            if Instant::now() >= until {
                return Err(format!("no review in {}; start `senpai review --recovery-dir` with this folder first", folder.display()));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let review = Self { folder, id };
        review.wait_until_open()?;
        Ok(review)
    }

    fn state(&self) -> Outcome<Object> {
        let state = read_json(&self.folder.join("state.json"))?;
        Ok(state.as_ref().and_then(Value::as_object).cloned().unwrap_or_default())
    }

    fn phase(&self) -> Outcome<Phase> {
        if self.state()?.get("state").is_some_and(|state| state.is_str("finished") || state.is_str("error")) {
            return Ok(Phase::Over);
        }
        Ok(match fs::read_to_string(self.folder.join("browser-url.txt")) {
            Ok(address) if address.ends_with('\n') => Phase::Open,
            Ok(_) => Phase::Writes,
            Err(_) => Phase::Starts,
        })
    }

    fn wait_until_open(&self) -> Outcome<()> {
        let process = read_json(&self.folder.join("process.json"))?;
        let client = process.as_ref().and_then(|process| process.get("client_pid")).and_then(Value::as_int);
        let client = client.and_then(|pid| libc::pid_t::try_from(pid).ok()).filter(|pid| *pid > 0).ok_or("process.json names no review command")?;
        let watch = Watch::new(&[&self.folder], client).map_err(|error| failed("watch", &self.folder, &error))?;
        while !watch.process_ended() {
            let most = match self.phase()? {
                Phase::Starts => None,
                Phase::Writes => Some(Duration::from_millis(100)),
                Phase::Open | Phase::Over => break,
            };
            match watch.wait(most) {
                Ok(Event::ProcessEnd) => break,
                Err(error) if error.kind() != ErrorKind::Interrupted => return Err(failed("watch", &self.folder, &error)),
                _ => {}
            }
        }
        Ok(())
    }

    fn key(&self) -> Outcome<PyStr> {
        let key = read_json(&self.folder.join(ANSWER_KEY))?;
        key.as_ref().and_then(Value::as_pystr).cloned().ok_or_else(|| {
            "this review takes no questions, because it does not use the inbox (SENPAI_INBOX=0), or a senpai without questions started it".into()
        })
    }

    /// None when the check itself fails. The client checks again before it
    /// records an approval, so this only tells the person earlier.
    fn is_changed(&self) -> Option<bool> {
        let checked = || -> Outcome<Option<bool>> {
            let state = self.state()?;
            let Some(before) = state.get("fingerprint").and_then(Value::as_pystr) else { return Ok(None) };
            let asked = PyStr::from(fs::read_to_string(self.folder.join("request.json")).map_err(|error| error.to_string())?);
            let is_document = json::loads(&asked).map_err(|error| error.0)?.get("path").is_some();
            let now = if is_document {
                let document = html::parse_document_request(&asked).map_err(|error| error.message())?;
                let path = document.path_bytes().map_err(|error| error.message())?;
                ledger::document_fingerprint(&path, &document.criterion).map_err(|error| error.message())?
            } else {
                let review = request::parse_request_json(&asked, true).map_err(|error| error.message())?;
                collect_snapshot(&SystemGit, &review.repositories).map_err(|error| error.message())?.fingerprint
            };
            Ok(Some(*before != now.as_str()))
        };
        checked().unwrap_or_else(|error| {
            diag::write(&format!("senpai answer: unable to check whether the reviewed files changed: {error}\n"));
            None
        })
    }

    fn reply(&self) -> Object {
        Object::new().with("version", PROTOCOL_VERSION).with("review_id", self.id.clone())
    }

    fn print_the_end(&self, unanswered: Option<&str>) -> Outcome<i32> {
        if let Some(number) = unanswered {
            diag::write(&format!("senpai answer: the review is over, so the person does not see the answer to question {number}\n"));
        }
        print(self.reply().with("question", Value::Null).with("ended", true))?;
        Ok(crate::EXIT_NOT_APPROVED)
    }
}

/// The shell that runs this command can outlive the agent, so both count.
fn end_with_the_agent() -> Outcome<Starter> {
    let starter = Starter::find();
    let agent = agents::own_agent().and_then(|(pid, _)| libc::pid_t::try_from(pid).ok());
    for pid in [Some(starter.parent()), agent.filter(|pid| *pid != starter.parent())].into_iter().flatten() {
        let watch = Watch::new(&[], pid).map_err(|error| format!("unable to watch the agent: {error}"))?;
        if watch.process_ended() {
            return Err(AGENT_GONE.into());
        }
        std::thread::spawn(move || loop {
            match watch.wait(None) {
                Ok(Event::ProcessEnd) => {
                    diag::write(&format!("senpai answer: {AGENT_GONE}\n"));
                    std::process::exit(crate::EXIT_ERROR);
                }
                Err(error) if error.kind() != ErrorKind::Interrupted => return,
                _ => {}
            }
        });
    }
    Ok(starter)
}

fn text(argument: &str) -> Outcome<PyStr> {
    if argument != "-" {
        return Ok(argument.into());
    }
    let mut written = String::new();
    std::io::stdin().lock().take(4 * talk::MAX_TEXT as u64 + 1).read_to_string(&mut written).map_err(|e| format!("unable to read stdin: {e}"))?;
    Ok(written.into())
}

fn print(value: Object) -> Outcome<()> {
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{}", json::dumps(&Value::Object(value), json::DEFAULT)).and_then(|()| stdout.flush()).map_err(|error| format!("unable to print the question: {error}"))
}

fn run(argv: &[String]) -> Outcome<i32> {
    let args = Arguments::parse(argv, &["--recovery-dir", "--question", "--text", "--change"], &[]).map_err(usage(USAGE))?;
    let [] = args.exactly([]).map_err(usage(USAGE))?;
    let folder = args.option("--recovery-dir").filter(|folder| !folder.is_empty()).ok_or_else(|| usage(USAGE)("name the review with --recovery-dir DIR".into()))?;
    let mut message = Object::new().with("op", talk::OP);
    match (args.option("--question"), args.option("--text")) {
        (Some(number), Some(said)) => {
            let number = number.parse::<u32>().ok().filter(|number| *number > 0).ok_or_else(|| format!("--question needs a number, not {number:?}"))?;
            message = message.with("question", number).with("text", text(said)?).with("change", args.option("--change").map(PyStr::from));
        }
        (None, None) if args.option("--change").is_none() => {}
        _ => return Err(usage(USAGE)("an answer needs --question N and --text TEXT".into())),
    }
    let number = args.option("--question");

    let starter = end_with_the_agent()?;
    let review = Review::find(folder)?;
    if matches!(review.phase()?, Phase::Over) {
        return review.print_the_end(number);
    }
    let message = message.with("key", review.key()?).with("changed", review.is_changed());
    let Some((mut reader, reply)) = inbox::talk_to_running_service(message).map_err(|error| error.message())? else {
        return review.print_the_end(number);
    };
    if reply.get("ended").is_some() {
        return review.print_the_end(number);
    }
    let said = number.zip(reply.get("shown")).map(|(number, shown)| match shown {
        Value::Bool(true) => format!("question {number} has your answer"),
        _ => format!("the person took question {number} back, so nobody sees your answer"),
    });
    if reply.get("listens") != Some(&Value::Bool(true)) {
        let said = said.map(|said| format!("{said}; ")).unwrap_or_default();
        return Err(format!("{said}another `senpai answer` waits for the questions of this review already"));
    }
    diag::write(&format!("senpai answer: {}waiting for a question\n", said.map(|said| format!("{said}; ")).unwrap_or_default()));

    let stopped = || "the senpai service stopped, so this review is over".to_string();
    let Ok(Some(Value::Object(heard))) = inbox::read_message(&mut reader) else { return Err(stopped()) };
    let Some(question) = heard.get("question").and_then(Value::as_object).cloned() else {
        return review.print_the_end(None);
    };
    if starter.is_gone() {
        return Err(AGENT_GONE.into());
    }
    let changed = review.is_changed();
    let received = Object::new().with("received", question.get("number").cloned()).with("changed", changed);
    print(review.reply().with("question", question).with("code_changed", changed))?;
    inbox::write_message(reader.get_mut(), &Value::Object(received)).map_err(|_| stopped())?;
    Ok(crate::EXIT_OK)
}

pub(crate) fn main(argv: &[PyStr]) -> i32 {
    let argv: Option<Vec<String>> = argv.iter().map(|argument| argument.as_str().map(str::to_string)).collect();
    if argv.iter().flatten().any(|argument| argument == "-h" || argument == "--help") {
        print!("{HELP}");
        return crate::EXIT_OK;
    }
    let done = argv.ok_or_else(|| "an argument is not UTF-8".to_string()).and_then(|argv| run(&argv));
    done.unwrap_or_else(|message| {
        diag::write(&format!("senpai answer: {}\n", message.trim_end()));
        crate::EXIT_ERROR
    })
}
