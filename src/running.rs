use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::agents::{self, Reports, SHELLS};
use crate::config::Config;
use crate::containers::{self, Container};
use crate::family::{Family, Left, Table};
use crate::simulators::Shutdown;
use crate::json::{self, Object, Value};
use crate::work::{failed, main_checkout, Outcome};
use crate::{inbox, os, process, simulators};

const KEPT: &str = "kept.json";
const DAY_SECONDS: u64 = 24 * 60 * 60;
const HELPER_SECONDS: u64 = 60 * 60;
const FIRST_PROCESS: u32 = 1;
const NO_PROJECT: &str = "Not in a project";
const STOP_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default)]
struct Program {
    id: String,
    parent: u32,
    name: String,
    agent: Option<&'static str>,
    terminal: Option<u32>,
    started: u64,
    last_report: Option<u64>,
    project: Option<PathBuf>,
    ports: Vec<u16>,
    memory: u64,
    simulator: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Owner {
    Agent(&'static str),
    Terminal,
    App,
}

impl Owner {
    fn name(self) -> &'static str {
        match self {
            Self::Agent(name) => name,
            Self::Terminal => "terminal",
            Self::App => "app",
        }
    }
}

impl Program {
    fn is_shell(&self) -> bool {
        SHELLS.contains(&self.name.as_str())
    }

    fn kind(&self) -> &'static str {
        match self.agent {
            _ if self.simulator.is_some() => "simulator",
            Some(_) => "agent",
            None if self.ports.is_empty() => "other",
            None => "service",
        }
    }

    fn kept_as(&self) -> String {
        if let Some(device) = &self.simulator {
            return format!("simulator {device}");
        }
        match (&self.project, self.kind()) {
            (Some(project), "service") => format!("{} {:?} {}", self.name, self.ports, project.display()),
            _ => self.id.clone(),
        }
    }
}

struct Programs(BTreeMap<u32, Program>);

impl Programs {
    fn read(reports: &Reports) -> Option<Self> {
        let mut projects = HashMap::new();
        let mut project_of = |folder: PathBuf| projects.entry(folder).or_insert_with_key(|folder| project(folder)).clone();
        let read = |pid| {
            let found = process::find(pid)?;
            let [file, title] = process::names(pid).unwrap_or_else(|| [found.name.clone(), String::new()]);
            let id = format!("{pid}-{}", found.started);
            let report = reports.get(&id);
            let agent = report.map(|report| report.agent).or_else(|| agents::name_of(&file)).or_else(|| agents::name_of(&title));
            let program = Program {
                simulator: (file == simulators::PROGRAM).then(|| process::simulated_device(pid)).flatten(),
                id,
                parent: found.parent,
                name: file,
                agent,
                terminal: found.terminal,
                started: found.started / 1_000_000,
                last_report: report.map(|report| report.at),
                project: process::folder(pid).and_then(&mut project_of),
                ..Program::default()
            };
            Some((pid, program))
        };
        let mut programs = Self(process::ids_of_this_user()?.into_iter().filter_map(read).collect());
        programs.skip_other_users(process::parent);
        programs.share_projects();
        for (pid, program) in programs.0.iter_mut().filter(|(_, program)| program.project.is_some()) {
            program.ports = process::listening_ports(*pid);
            program.memory = process::memory(*pid);
        }
        programs.drop_inherited_ports();
        programs.measure_simulators();
        Some(programs)
    }

    fn measure_simulators(&mut self) {
        let simulators = self.0.iter().filter(|(_, program)| program.simulator.is_some()).map(|(pid, _)| *pid).collect::<Vec<_>>();
        for simulator in simulators {
            let is_inside = |pid: u32| pid == simulator || self.ancestors(pid).any(|(above, _)| above == simulator);
            let memory = self.0.keys().filter(|pid| is_inside(**pid)).map(|pid| process::memory(*pid)).sum();
            self.0.entry(simulator).and_modify(|program| program.memory = memory);
        }
    }

    /// Some terminals start each shell through `login`, which belongs to root and
    /// so is not in the list. Without this step an agent in that shell seems to
    /// run outside its terminal.
    fn skip_other_users(&mut self, parent_of: impl Fn(u32) -> Option<u32>) {
        let listed = self.0.keys().copied().collect::<HashSet<_>>();
        for program in self.0.values_mut() {
            let mut line = std::iter::successors(Some(program.parent), |pid| parent_of(*pid)).take(listed.len());
            program.parent = line.find(|pid| listed.contains(pid)).unwrap_or(program.parent);
        }
    }

    fn ancestors(&self, pid: u32) -> impl Iterator<Item = (u32, &Program)> {
        let parent = |program: &Program| self.0.get_key_value(&program.parent).map(|(pid, program)| (*pid, program));
        // The list is not read in one moment, so it can hold a circle.
        std::iter::successors(self.0.get(&pid).and_then(parent), move |(_, program)| parent(program)).take(self.0.len())
    }

    /// A program that gives terminals to others, such as tmux. The folder in
    /// which it started says nothing about the programs in its terminals.
    fn terminal_hosts(&self) -> HashSet<u32> {
        let in_terminal = self.0.values().filter(|program| program.terminal.is_some());
        let parents = in_terminal.map(|program| program.parent);
        parents.filter(|pid| self.0.get(pid).is_some_and(|parent| parent.terminal.is_none() && parent.agent.is_none())).collect()
    }

    fn share_projects(&mut self) {
        let hosts = self.terminal_hosts();
        let project = |pid: u32| {
            let own = self.0.get(&pid).map(|program| (pid, program));
            let mut line = own.into_iter().chain(self.ancestors(pid)).take_while(|(pid, program)| !hosts.contains(pid) && program.simulator.is_none());
            line.find_map(|(_, program)| program.project.clone())
        };
        let projects = self.0.keys().map(|pid| project(*pid)).collect::<Vec<_>>();
        for (program, project) in self.0.values_mut().zip(projects) {
            program.project = project;
        }
    }

    /// A child can hold the open port of the program that started it.
    fn drop_inherited_ports(&mut self) {
        let is_inherited = |pid: u32, port: &u16| self.ancestors(pid).any(|(_, above)| above.ports.contains(port));
        let own = |(pid, program): (&u32, &Program)| program.ports.iter().copied().filter(|port| !is_inherited(*pid, port)).collect();
        let ports = self.0.iter().map(own).collect::<Vec<Vec<u16>>>();
        for (program, ports) in self.0.values_mut().zip(ports) {
            program.ports = ports;
        }
    }

    fn owner(&self, pid: u32, hosts: &HashSet<u32>) -> Option<Owner> {
        if let Some(name) = self.ancestors(pid).find_map(|(_, program)| program.agent) {
            return Some(Owner::Agent(name));
        }
        let own = self.0.get(&pid)?;
        let line = || std::iter::once((pid, own)).chain(self.ancestors(pid));
        if line().any(|(pid, program)| program.terminal.is_some() || hosts.contains(&pid)) {
            return Some(Owner::Terminal);
        }
        let (top, program) = line().last()?;
        let is_app = top != pid && !program.is_shell() && program.project.is_none();
        (program.parent != FIRST_PROCESS || is_app).then_some(Owner::App)
    }

    fn is_below(&self, pid: u32, top: u32) -> bool {
        self.ancestors(pid).any(|(above, _)| above == top)
    }

    fn why_not_stop(&self, pid: u32) -> Option<&'static str> {
        let own = std::process::id();
        if pid == own {
            Some("this program is the senpai service that shows the page; senpai serve --stop ends it")
        } else if self.is_below(own, pid) {
            Some("the senpai service that shows the page runs inside this program; senpai serve --stop ends it")
        } else if self.0.get(&pid)?.agent.is_some() {
            Some("this is an agent session, and its work can be lost; end it in its own terminal")
        } else if self.0.iter().any(|(other, program)| program.agent.is_some() && self.is_below(*other, pid)) {
            Some("an agent session runs inside this program, and its work can be lost; end that session first")
        } else {
            None
        }
    }

    fn members_by_program(&self) -> BTreeMap<u32, Vec<u32>> {
        let is_shown = |pid: u32, program: &Program| {
            let is_inside = || self.ancestors(pid).any(|(_, above)| !above.is_shell() && above.project == program.project);
            program.project.is_some() && !program.is_shell() && (program.kind() != "other" || !is_inside())
        };
        let mut members: BTreeMap<u32, Vec<u32>> = self.0.iter().filter(|(pid, program)| is_shown(**pid, program)).map(|(pid, _)| (*pid, Vec::new())).collect();
        for (pid, program) in self.0.iter().filter(|(_, program)| program.project.is_some()) {
            let line = std::iter::once((*pid, program)).chain(self.ancestors(*pid));
            let holder = line.filter(|(_, above)| above.project == program.project).find(|(pid, _)| members.contains_key(pid));
            if let Some(found) = holder.and_then(|(holder, _)| members.get_mut(&holder)) {
                found.push(*pid);
            }
        }
        members
    }

    fn name(&self, pid: u32, table: &Table) -> Option<String> {
        let name = self.0.get(&pid).map(|program| program.name.clone()).or_else(|| Some(table.0.get(&pid)?.name.clone()))?;
        (!SHELLS.contains(&name.trim_start_matches('-'))).then_some(name)
    }
}

fn count_names(names: impl Iterator<Item = String>) -> Vec<(String, usize)> {
    let mut counts = BTreeMap::new();
    for name in names {
        *counts.entry(name).or_default() += 1;
    }
    let mut counts = counts.into_iter().collect::<Vec<_>>();
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    counts
}

fn project(folder: &Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    folder.ancestors().find(|dir| dir.join(".git").exists()).filter(|root| Some(*root) != home.as_deref())?;
    Some(main_checkout(folder))
}

struct Rules {
    kept: Vec<String>,
    old_session_seconds: u64,
    left_on_seconds: u64,
    has_reports: bool,
    now: u64,
}

impl Rules {
    /// Browsers and test runs leave small helpers that end by themselves, so
    /// one without a port gets an hour.
    fn check(&self, program: &Program, owner: Option<Owner>) -> Option<&'static str> {
        let age = |since: u64| self.now.saturating_sub(since);
        let is_old_session = || age(program.last_report.unwrap_or(program.started)) >= self.old_session_seconds;
        match owner {
            _ if self.kept.contains(&program.kept_as()) => None,
            None if program.kind() != "other" || age(program.started) >= HELPER_SECONDS => Some("no-owner"),
            Some(_) if program.agent.is_some() && self.has_reports && is_old_session() => Some("old-session"),
            _ => None,
        }
    }

    /// Docker and Xcode do not say who started a container or a simulator, so
    /// its age is the only sign.
    fn check_left_on(&self, kept_as: &String, started: u64) -> Option<&'static str> {
        (!self.kept.contains(kept_as) && self.now.saturating_sub(started) >= self.left_on_seconds).then_some("left-on")
    }
}

struct Row {
    project: Option<PathBuf>,
    id: String,
    name: String,
    container: Option<String>,
    kind: &'static str,
    image: Option<String>,
    ports: Vec<u16>,
    started: u64,
    last_report: Option<u64>,
    memory: u64,
    owner: Option<Owner>,
    check: Option<&'static str>,
    is_kept: bool,
    is_deleted_on_stop: bool,
    inside: Vec<(String, usize)>,
    ends: Vec<(String, usize)>,
    below: Vec<String>,
}

impl Row {
    fn into_value(self, now: u64) -> Value {
        let minutes = |since: u64| Value::Int((now.saturating_sub(since) / 60).into());
        let counted = |(name, count): (String, usize)| Value::Object(Object::new().with("name", name).with("count", Value::Int(count as i128)));
        Value::Object(
            Object::new()
                .with("id", self.id)
                .with("name", self.name)
                .with("container", self.container)
                .with("kind", self.kind)
                .with("image", self.image)
                .with("ports", self.ports.into_iter().map(|port| Value::Int(port.into())).collect::<Vec<_>>())
                .with("minutes", minutes(self.started))
                .with("started", Value::Int(self.started.into()))
                .with("quiet", self.last_report.map(minutes))
                .with("memory", Value::Int(self.memory.into()))
                .with("owner", self.owner.map(|owner| owner.name().to_string()))
                .with("check", self.check.map(str::to_string))
                .with("kept", self.is_kept)
                .with("deleted", self.is_deleted_on_stop)
                .with("inside", self.inside.into_iter().map(counted).collect::<Vec<_>>())
                .with("ends", self.ends.into_iter().map(counted).collect::<Vec<_>>())
                .with("below", self.below.iter().map(|id| Value::str(id)).collect::<Vec<_>>()),
        )
    }
}

fn program_rows(programs: &Programs, table: &Table, rules: &Rules) -> Vec<Row> {
    let hosts = programs.terminal_hosts();
    let members = programs.members_by_program();
    let row = |(pid, counted): (&u32, &Vec<u32>)| {
        let pid = *pid;
        let program = &programs.0[&pid];
        let is_agent = program.agent.is_some();
        let (inside, below) = if is_agent { (&[][..], Vec::new()) } else { (&counted[..], table.below(pid)) };
        let (rows, others): (Vec<u32>, Vec<u32>) = below.into_iter().partition(|other| members.contains_key(other));
        let names = |pids: &[u32]| count_names(pids.iter().filter(|other| **other != pid).filter_map(|pid| programs.name(*pid, table)));
        let owner = programs.owner(pid, &hosts);
        Row {
            project: program.project.clone(),
            id: program.id.clone(),
            name: program.agent.unwrap_or(&program.name).to_string(),
            container: None,
            kind: program.kind(),
            image: None,
            ports: program.ports.clone(),
            started: program.started,
            last_report: program.last_report,
            memory: counted.iter().map(|pid| programs.0[pid].memory).sum(),
            owner,
            check: rules.check(program, owner),
            is_kept: rules.kept.contains(&program.kept_as()),
            is_deleted_on_stop: false,
            inside: names(inside),
            ends: names(&others),
            below: rows.iter().map(|pid| programs.0[pid].id.clone()).collect(),
        }
    };
    members.iter().map(row).collect()
}

fn simulator_rows(programs: &Programs, rules: &Rules) -> Vec<Row> {
    let simulators = programs.0.values().filter_map(|program| Some((program, program.simulator.as_ref()?))).collect::<Vec<_>>();
    if simulators.is_empty() {
        return Vec::new();
    }
    let names = simulators::names_by_device();
    let row = |(program, device): (&Program, &String)| Row {
        project: None,
        id: program.id.clone(),
        name: names.get(device).map_or("Simulator", String::as_str).to_string(),
        container: None,
        kind: "simulator",
        image: None,
        ports: Vec::new(),
        started: program.started,
        last_report: None,
        memory: program.memory,
        owner: None,
        check: rules.check_left_on(&program.kept_as(), program.started),
        is_kept: rules.kept.contains(&program.kept_as()),
        is_deleted_on_stop: false,
        inside: Vec::new(),
        ends: Vec::new(),
        below: Vec::new(),
    };
    simulators.into_iter().map(row).collect()
}

fn container_project(container: &Container) -> Option<PathBuf> {
    let folder = container.folder.as_ref()?;
    project(&folder.canonicalize().unwrap_or_else(|_| folder.clone()))
}

/// Compose gives a container a new id each time it creates it, but the same name.
fn container_kept_as(container: &Container) -> String {
    let project = container_project(container).unwrap_or_default();
    format!("container {} {}", container.name, project.display())
}

fn container_row(container: Container, rules: &Rules) -> Row {
    let kept_as = container_kept_as(&container);
    let project = container_project(&container);
    Row {
        id: container.id(),
        check: rules.check_left_on(&kept_as, container.started),
        is_kept: rules.kept.contains(&kept_as),
        name: container.service.filter(|_| project.is_some()).unwrap_or_else(|| container.name.clone()),
        project,
        container: Some(container.name),
        kind: "container",
        image: Some(container.image),
        ports: container.ports,
        started: container.started,
        last_report: None,
        memory: container.memory,
        owner: None,
        is_deleted_on_stop: container.is_deleted_on_stop,
        inside: Vec::new(),
        ends: Vec::new(),
        below: Vec::new(),
    }
}

fn projects(rows: Vec<Row>, now: u64) -> Vec<Value> {
    let mut projects: BTreeMap<Option<PathBuf>, Vec<Row>> = BTreeMap::new();
    for row in rows {
        projects.entry(row.project.clone()).or_default().push(row);
    }
    let mut projects = projects
        .into_iter()
        .map(|(project, mut rows)| {
            rows.sort_by_key(|row| std::cmp::Reverse(row.memory));
            (rows.iter().map(|row| row.memory).sum::<u64>(), project, rows)
        })
        .collect::<Vec<_>>();
    projects.sort_by_key(|(memory, project, _)| (project.is_none(), std::cmp::Reverse(*memory)));
    let paths = projects.iter().filter_map(|(_, project, _)| project.clone()).collect::<Vec<_>>();
    let paths = paths.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    let value = |(memory, project, rows): (u64, Option<PathBuf>, Vec<Row>)| {
        let path = project.as_ref().map(|project| project.to_string_lossy().into_owned());
        let name = project.map_or(NO_PROJECT.to_string(), |project| shortest_name(&project, &paths));
        let programs = rows.into_iter().map(|row| row.into_value(now)).collect::<Vec<_>>();
        Value::Object(Object::new().with("name", name).with("path", path).with("memory", Value::Int(memory.into())).with("programs", programs))
    };
    projects.into_iter().map(value).collect()
}

fn shortest_name(project: &Path, all: &[&Path]) -> String {
    let parts = project.iter().collect::<Vec<_>>();
    let ends = (0..parts.len()).rev().map(|start| parts[start..].iter().collect::<PathBuf>());
    let mut unique = ends.filter(|end| all.iter().filter(|other| other.ends_with(end)).count() == 1);
    unique.next().unwrap_or_else(|| project.to_path_buf()).to_string_lossy().into_owned()
}

fn read_programs(reports: &Reports) -> Outcome<Programs> {
    Programs::read(reports).ok_or_else(|| "The list of running programs needs macOS for now.".to_string())
}

pub(crate) fn list() -> Outcome<Object> {
    let reports = agents::reports()?;
    let programs = read_programs(&reports)?;
    let config = Config::running_rules().map_err(|e| e.message())?;
    let rules = Rules {
        kept: read_kept(&kept_path()?).unwrap_or_default(),
        old_session_seconds: config.old_session_days.saturating_mul(DAY_SECONDS),
        left_on_seconds: config.left_on_days.saturating_mul(DAY_SECONDS),
        has_reports: !reports.is_empty(),
        now: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs()),
    };
    let mut rows = program_rows(&programs, &Table::read()?, &rules);
    rows.extend(simulator_rows(&programs, &rules));
    let listing = containers::list();
    rows.extend(listing.containers.into_iter().map(|container| container_row(container, &rules)));
    let problems = listing.problems.iter().map(|problem| Value::str(problem)).collect::<Vec<_>>();
    Ok(Object::new().with("projects", projects(rows, rules.now)).with("problems", problems))
}

fn kept_path() -> Outcome<PathBuf> {
    Ok(inbox::home().map_err(|e| e.message())?.join(KEPT))
}

fn read_kept(path: &Path) -> Outcome<Vec<String>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(failed("read", path, &e)),
    };
    let value = json::loads_str(&text).ok();
    let names = value.as_ref().and_then(Value::as_array).and_then(|items| items.iter().map(|item| Some(item.as_pystr()?.display())).collect());
    names.ok_or_else(|| format!("{} is damaged; repair it, or delete it to keep nothing", path.display()))
}

fn name_to_keep(id: &str) -> Outcome<Option<String>> {
    if containers::is_id(id) {
        let listing = containers::list();
        let name = listing.containers.iter().find(|container| container.id() == id).map(container_kept_as);
        return if name.is_none() && !listing.problems.is_empty() { Err(listing.problems.join(" ")) } else { Ok(name) };
    }
    let programs = read_programs(&agents::reports()?)?;
    let is_shown = |program: &&Program| program.id == id && (program.project.is_some() || program.simulator.is_some());
    Ok(programs.0.values().find(is_shown).map(Program::kept_as))
}

pub(crate) fn keep(id: &str, keep: bool) -> Outcome<bool> {
    static WRITER: Mutex<()> = Mutex::new(());
    let Some(name) = name_to_keep(id)? else { return Ok(false) };
    let _writer = WRITER.lock().map_err(|e| e.to_string())?;
    let path = kept_path()?;
    let mut kept = read_kept(&path)?;
    kept.retain(|other| *other != name && agents::is_running(other) != Some(false));
    if keep {
        kept.push(name);
    }
    let text = json::dumps(&Value::Array(kept.into_iter().map(|name| Value::str(&name)).collect()), json::COMPACT);
    inbox::ensure_home().map_err(|e| e.message())?;
    os::write_atomic(&path, text.as_bytes())?;
    Ok(true)
}

#[derive(Debug, PartialEq)]
pub(crate) enum Stopped {
    Ended,
    /// With the name of this stop, so that a force ends only what is left of it.
    StillRuns(Option<String>, Left),
    NotFound,
    Refused(&'static str),
}

pub(crate) fn stop(id: &str, force: bool, rest: Option<&str>) -> Outcome<Stopped> {
    if containers::is_id(id) {
        return Ok(match containers::stop(id, force, STOP_WAIT)? {
            None => Stopped::NotFound,
            Some(true) => Stopped::Ended,
            Some(false) => Stopped::StillRuns(None, Left::default()),
        });
    }
    let programs = read_programs(&agents::reports()?)?;
    if let Some(device) = programs.0.values().find(|program| program.id == id).and_then(|program| program.simulator.as_ref()) {
        let mut shutdown = Shutdown::start(device)?;
        let stopped = wait_for_end(id, || shutdown.failure());
        shutdown.finish_alone();
        return stopped;
    }
    let family = match rest {
        Some(rest) => LEFT.lock().map_err(|e| e.to_string())?.get(rest).cloned(),
        None => match programs.members_by_program().into_keys().find(|pid| programs.0[pid].id == id) {
            // The system can give the number to another program while the list is read.
            Some(pid) => Family::of(pid)?.filter(|_| agents::is_running(id) == Some(true)),
            None => None,
        },
    };
    let Some(mut family) = family else { return Ok(Stopped::NotFound) };
    if let Some(why) = family.running()?.into_iter().find_map(|pid| programs.why_not_stop(pid)) {
        return Ok(Stopped::Refused(why));
    }
    let ending = family.end(force)?;
    let mut left = LEFT.lock().map_err(|e| e.to_string())?;
    if let Some(rest) = rest {
        left.remove(rest);
    }
    let Some(ending) = ending else { return Ok(Stopped::Ended) };
    let name = format!("{id} {}", STOPS.fetch_add(1, Ordering::Relaxed));
    left.retain(|_, family| family.running().is_ok_and(|running| !running.is_empty()));
    left.insert(name.clone(), family);
    Ok(Stopped::StillRuns(Some(name), ending))
}

static STOPS: AtomicU64 = AtomicU64::new(1);
static LEFT: Mutex<BTreeMap<String, Family>> = Mutex::new(BTreeMap::new());

fn wait_for_end(id: &str, mut failure: impl FnMut() -> Option<String>) -> Outcome<Stopped> {
    let deadline = Instant::now() + STOP_WAIT;
    while agents::is_running(id) == Some(true) {
        if let Some(error) = failure() {
            // It can end between the two questions, and `simctl` fails for a simulator that is off.
            return if agents::is_running(id) == Some(true) { Err(error) } else { Ok(Stopped::Ended) };
        }
        if Instant::now() >= deadline {
            return Ok(Stopped::StillRuns(None, Left::default()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(Stopped::Ended)
}

#[cfg(test)]
mod tests {
    use super::*;

    type Listed<'a> = (u32, u32, &'a str, Option<u32>, Option<&'a str>, &'a [u16]);

    fn programs(rows: &[Listed]) -> Programs {
        let mut programs = Programs(
            rows.iter()
                .map(|(pid, parent, name, terminal, project, ports)| {
                    let program = Program {
                        id: format!("{pid}-1"),
                        parent: *parent,
                        name: name.to_string(),
                        agent: agents::name_of(name),
                        terminal: *terminal,
                        project: project.map(PathBuf::from),
                        simulator: (*name == simulators::PROGRAM).then(|| "A".to_string()),
                        ports: ports.to_vec(),
                        memory: 1 << pid,
                        ..Program::default()
                    };
                    (*pid, program)
                })
                .collect(),
        );
        programs.share_projects();
        programs.drop_inherited_ports();
        programs
    }

    fn owners(programs: &Programs) -> Vec<(u32, Option<Owner>)> {
        let hosts = programs.terminal_hosts();
        programs.members_by_program().keys().map(|pid| (*pid, programs.owner(*pid, &hosts))).collect()
    }

    const SHOP: Option<&str> = Some("/shop");
    const RULES: Rules = Rules { kept: Vec::new(), old_session_seconds: 1, left_on_seconds: 1, has_reports: true, now: 0 };

    #[test]
    fn a_service_below_a_program_without_owner_has_none_too() {
        let found = programs(&[(2, 1, "npm", None, SHOP, &[]), (3, 2, "sh", None, SHOP, &[]), (4, 3, "node", None, SHOP, &[5173])]);
        assert_eq!(owners(&found), [(2, None), (4, None)]);
    }

    #[test]
    fn a_terminal_an_app_and_an_agent_own_what_they_start() {
        let found = programs(&[
            (2, 1, "tmux", None, SHOP, &[]),
            (3, 2, "zsh", Some(7), None, &[]),
            (4, 3, "node", Some(7), SHOP, &[1]),
            (5, 1, "Editor", None, None, &[]),
            (6, 5, "node", None, SHOP, &[2]),
            (7, 2, "claude", Some(8), SHOP, &[]),
            (8, 7, "node", None, SHOP, &[3]),
            (9, 99, "node", None, SHOP, &[4]),
        ]);
        let claude = Some(Owner::Agent("Claude Code"));
        let expected = [(4, Some(Owner::Terminal)), (6, Some(Owner::App)), (7, Some(Owner::Terminal)), (8, claude), (9, Some(Owner::App))];
        assert_eq!(owners(&found), expected, "tmux itself belongs to no project");
    }

    #[test]
    fn each_process_counts_once() {
        let found = programs(&[
            (2, 1, "claude", Some(1), SHOP, &[]),
            (3, 2, "helper", None, None, &[]),
            (4, 2, "zsh", None, Some("/books"), &[]),
            (5, 4, "node", None, Some("/books"), &[80]),
            (6, 5, "worker", None, Some("/books"), &[80]),
            (7, 6, "back", None, SHOP, &[]),
        ]);
        assert_eq!(found.members_by_program(), BTreeMap::from([(2, vec![2, 3, 7]), (5, vec![5, 6])]), "a shell above all others is not shown");
    }

    #[test]
    fn a_row_names_what_counts_for_it_and_the_rows_below_it() {
        let found = programs(&[
            (2, 1, "make", None, SHOP, &[]),
            (3, 2, "sh", None, SHOP, &[]),
            (4, 3, "cc", None, SHOP, &[]),
            (5, 3, "node", None, SHOP, &[]),
            (6, 3, "node", None, SHOP, &[]),
            (7, 5, "node", None, SHOP, &[80]),
            (8, 7, "db", None, Some("/books"), &[]),
        ]);
        let entry = |(pid, program): (&u32, &Program)| (*pid, process::Entry { parent: program.parent, ..process::Entry::default() });
        let mut table = Table(found.0.iter().map(entry).collect());
        table.0.insert(9, process::Entry { parent: 7, name: "top".to_string(), ..process::Entry::default() });
        let rows = program_rows(&found, &table, &RULES);
        let shown = rows.iter().map(|row| (row.name.as_str(), row.inside.clone(), row.below.join(" "))).collect::<Vec<_>>();
        let inside = vec![("node".to_string(), 2), ("cc".to_string(), 1)];
        assert_eq!(shown, [("make", inside, "7-1 8-1".to_string()), ("node", vec![], "8-1".to_string()), ("db", vec![], String::new())]);
        assert_eq!(rows[0].memory, (1 << 2) + (1 << 3) + (1 << 4) + (1 << 5) + (1 << 6));
        let ends = [("node".to_string(), 2), ("cc".to_string(), 1), ("top".to_string(), 1)];
        assert_eq!((rows[0].ends.as_slice(), rows[1].ends.as_slice()), (&ends[..], &ends[2..]), "top belongs to root");
    }

    #[test]
    fn projects_with_the_same_folder_name_show_the_folder_above() {
        let all = ["/a/shop", "/b/shop", "/b/books"].map(Path::new);
        assert_eq!(all.map(|project| shortest_name(project, &all)), ["a/shop", "b/shop", "books"]);
    }

    #[test]
    fn a_program_with_an_agent_inside_and_senpai_itself_are_not_stopped() {
        let own = std::process::id();
        let mut found = programs(&[(2, 1, "script", None, SHOP, &[]), (3, 2, "sh", None, SHOP, &[]), (4, 3, "claude", None, SHOP, &[]), (5, 4, "node", None, SHOP, &[80])]);
        found.0.insert(6, Program { parent: 1, ..Program::default() });
        found.0.insert(own, Program { parent: 6, ..Program::default() });
        let refused = [2, 4, 5, 6, own].map(|pid| found.why_not_stop(pid).is_some());
        assert_eq!(refused, [true, true, false, true, true], "an agent can start a service, and the service can end");
    }

    #[test]
    fn a_terminal_is_found_behind_a_login_of_root() {
        let mut found = programs(&[
            (2, 1, "terminal", None, SHOP, &[]),
            (4, 3, "zsh", Some(7), None, &[]),
            (5, 4, "claude", Some(7), SHOP, &[]),
            (7, 6, "node", None, SHOP, &[80]),
        ]);
        assert_eq!(found.why_not_stop(2), None);
        found.skip_other_users(|pid| HashMap::from([(3, 2), (6, 1), (1, 0)]).get(&pid).copied());
        assert!(found.why_not_stop(2).is_some());
        assert_eq!(found.0[&7].parent, 6, "a program that root started still has an owner");
    }

    #[test]
    fn a_circle_of_parents_ends() {
        let found = programs(&[(2, 3, "a", None, SHOP, &[]), (3, 2, "b", None, SHOP, &[])]);
        assert!(owners(&found).is_empty());
    }

    #[test]
    fn a_silent_session_is_marked_only_when_agents_report() {
        let rules = |has_reports| Rules { old_session_seconds: 100, has_reports, now: 1000, ..RULES };
        let session = |started, last_report| Program { agent: Some("Pi"), started, last_report, ..Program::default() };
        let check = |has_reports, program| rules(has_reports).check(&program, Some(Owner::Terminal));
        assert_eq!(check(true, session(900, None)), Some("old-session"));
        assert_eq!(check(true, session(901, None)), None);
        assert_eq!(check(true, session(1, Some(950))), None);
        assert_eq!(check(false, session(1, None)), None);
        assert_eq!(check(true, Program::default()), None, "only an agent has a session");
    }

    #[test]
    fn a_helper_without_a_port_gets_an_hour() {
        let rules = Rules { now: HELPER_SECONDS + 1, ..RULES };
        let check = |started, ports: &[u16]| rules.check(&Program { started, ports: ports.to_vec(), ..Program::default() }, None);
        assert_eq!((check(1, &[]), check(2, &[]), check(2, &[80])), (Some("no-owner"), None, Some("no-owner")));
    }

    #[test]
    fn a_simulator_is_not_in_the_project_of_what_started_it() {
        let found = programs(&[(2, 1, "claude", Some(1), SHOP, &[]), (3, 2, "launchd_sim", None, None, &[]), (4, 3, "app", None, None, &[])]);
        assert_eq!(found.members_by_program(), BTreeMap::from([(2, vec![2])]));
    }

    #[test]
    fn what_is_left_on_is_marked_from_the_limit_on() {
        let rules = Rules { kept: vec!["container db /shop".to_string()], left_on_seconds: 100, now: 1000, ..RULES };
        let check = |kept_as: &str, started| rules.check_left_on(&kept_as.to_string(), started);
        assert_eq!((check("simulator A", 900), check("simulator A", 901), check("container db /shop", 1)), (Some("left-on"), None, None));
    }

    #[test]
    fn what_has_no_project_comes_last() {
        let row = |project: Option<&str>, memory| Row {
            project: project.map(PathBuf::from),
            id: String::new(),
            name: String::new(),
            container: None,
            kind: "container",
            image: None,
            ports: Vec::new(),
            started: 0,
            last_report: None,
            memory,
            owner: None,
            check: None,
            is_kept: false,
            is_deleted_on_stop: false,
            inside: Vec::new(),
            ends: Vec::new(),
            below: Vec::new(),
        };
        let projects = projects(vec![row(None, 9), row(SHOP, 1), row(Some("/books"), 2)], 0);
        let names = projects.iter().map(|project| project.get("name").and_then(Value::as_pystr).unwrap().display()).collect::<Vec<_>>();
        assert_eq!(names, ["books", "shop", NO_PROJECT]);
    }
}
