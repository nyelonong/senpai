use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::process::{self, Entry};
use crate::{agents, work::Outcome};

const WAIT: Duration = Duration::from_secs(5);
/// Many programs end what they started themselves, and some take a second
/// question as an order to quit without saving.
const BELOW_WAIT: Duration = Duration::from_secs(1);
const LOOK_EVERY: Duration = Duration::from_millis(50);
const FREEZE_WAIT: Duration = Duration::from_millis(200);

pub(crate) struct Table(pub BTreeMap<u32, Entry>);

impl Table {
    pub(crate) fn read() -> Outcome<Self> {
        process::table().filter(|table| !table.is_empty()).map(Self).ok_or_else(|| "The running programs cannot be read.".to_string())
    }

    fn with_ancestors(&self, pid: u32) -> impl Iterator<Item = u32> + '_ {
        // The table is not read in one moment, so it can hold a circle.
        std::iter::successors(Some(pid), |pid| self.0.get(pid).map(|entry| entry.parent)).take(self.0.len())
    }

    fn is_same_or_below(&self, pid: u32, top: u32) -> bool {
        self.with_ancestors(pid).any(|above| above == top)
    }

    pub(crate) fn below(&self, top: u32) -> Vec<u32> {
        self.0.keys().copied().filter(|pid| *pid != top && self.is_same_or_below(*pid, top)).collect()
    }
}

#[derive(Clone)]
pub(crate) struct Family {
    top: u64,
    /// With those that ended, because a late child still names them as its first parent.
    members: HashSet<u64>,
    /// What is older and not below the program detached itself before the stop.
    newest: u64,
}

impl Family {
    pub(crate) fn of(pid: u32) -> Outcome<Option<Self>> {
        let table = Table::read()?;
        let Some(top) = table.0.get(&pid).map(|entry| entry.unique) else { return Ok(None) };
        let members = table.below(pid).into_iter().map(|pid| table.0[&pid].unique).chain([top]).collect();
        let newest = table.0.values().map(|entry| entry.unique).max().unwrap_or(top);
        Ok(Some(Self { top, members, newest }))
    }

    fn find(&mut self, table: &Table) -> HashMap<u32, u64> {
        let mut entries = table.0.iter().map(|(pid, entry)| (entry.unique, entry.first_parent, *pid)).collect::<Vec<_>>();
        entries.sort_unstable();
        let mut found = HashMap::new();
        for (unique, first_parent, pid) in entries {
            if unique > self.newest && self.members.contains(&first_parent) {
                self.members.insert(unique);
            }
            if self.members.contains(&unique) {
                found.insert(pid, unique);
            }
        }
        found
    }

    /// The oldest comes first, so a program comes before what it started.
    pub(crate) fn running(&mut self) -> Outcome<Vec<u32>> {
        let mut found = self.find(&Table::read()?).into_iter().collect::<Vec<_>>();
        found.sort_unstable_by_key(|(_, unique)| *unique);
        Ok(found.into_iter().map(|(pid, _)| pid).collect())
    }

    pub(crate) fn end(&mut self, force: bool) -> Outcome<Option<Left>> {
        self.end_with(force, WAIT, process::signal)
    }

    fn end_with(&mut self, force: bool, wait: Duration, send: impl Fn(u32, libc::c_int) -> std::io::Result<()>) -> Outcome<Option<Left>> {
        let start = Instant::now();
        let mut asked = HashSet::new();
        let mut freezer = Freezer::default();
        // The system can give the number to another program after the table is read.
        let send = |pid: u32, unique: u64, signal| if process::unique(pid) == Some(unique) { send(pid, signal) } else { Ok(()) };
        let mut refused = HashMap::new();
        let mut was_empty = false;
        loop {
            let table = Table::read().inspect_err(|_| freezer.frozen.iter().for_each(|(unique, pid)| drop(send(*pid, *unique, libc::SIGCONT))))?;
            let found = self.find(&table);
            if found.is_empty() {
                // A program can start another one and end while the table is
                // read. The next table has that other one.
                if was_empty {
                    return Ok(None);
                }
                was_empty = true;
                continue;
            }
            was_empty = false;

            let is_time = |unique: u64| force || unique == self.top || start.elapsed() >= BELOW_WAIT;
            let due = found.iter().map(|(pid, unique)| (*pid, *unique)).filter(|(_, unique)| !asked.contains(unique) && is_time(*unique)).collect::<Vec<_>>();
            let agents = if due.is_empty() { Vec::new() } else { agents_in(&found) };
            let is_with_agent = |pid: u32| agents.iter().any(|agent| table.is_same_or_below(*agent, pid) || table.is_same_or_below(pid, *agent));
            let (kept, due): (Vec<_>, Vec<_>) = due.into_iter().partition(|(pid, _)| is_with_agent(*pid));
            for (pid, unique) in kept.into_iter().filter(|(_, unique)| freezer.frozen.remove(unique).is_some()) {
                let _ = send(pid, unique, libc::SIGCONT);
            }

            // A shell with job control takes the terminal back from a frozen program, also when it then goes on.
            let is_job = |pid: u32| process::find(pid).is_none_or(|found| found.terminal.is_some());
            let can_freeze = |pid: u32, unique: u64| force || unique != self.top || !is_job(pid);
            let to_freeze = due.iter().copied().filter(|(pid, unique)| can_freeze(*pid, *unique)).collect::<Vec<_>>();
            if start.elapsed() < wait && !freezer.is_all_frozen(&to_freeze, &table, send) {
                continue;
            }
            let has_asked = !due.is_empty();
            for (pid, unique) in due {
                asked.insert(unique);
                if let Err(error) = send(pid, unique, if force { libc::SIGKILL } else { libc::SIGTERM }) {
                    refused.insert(unique, format!("senpai cannot stop {}: {error}", table.0[&pid].name));
                }
                if freezer.frozen.remove(&unique).is_some() && !force {
                    let _ = send(pid, unique, libc::SIGCONT);
                }
            }

            if start.elapsed() >= wait {
                let running = found.values().copied().collect::<HashSet<_>>();
                let refused = refused.into_iter().find(|(unique, _)| running.contains(unique)).map(|(_, why)| why);
                return Ok(Some(Left { is_top_gone: !running.contains(&self.top), refused }));
            }
            // A program that starts another one just before its end hides it soon after.
            if !has_asked {
                std::thread::sleep(LOOK_EVERY);
            }
        }
    }
}

/// A frozen program starts nothing, so what it started before is all in the next table.
#[derive(Default)]
struct Freezer {
    frozen: HashMap<u64, u32>,
    since: Option<Instant>,
    was_still: bool,
}

impl Freezer {
    fn is_all_frozen(&mut self, programs: &[(u32, u64)], table: &Table, send: impl Fn(u32, u64, libc::c_int) -> std::io::Result<()>) -> bool {
        if programs.is_empty() {
            return true;
        }
        let since = *self.since.get_or_insert_with(Instant::now);
        for (pid, unique) in programs {
            if self.frozen.insert(*unique, *pid).is_none() {
                let _ = send(*pid, *unique, libc::SIGSTOP);
            }
        }
        // The table can miss what a program started just before it froze, so two of them must agree.
        let is_still = programs.iter().all(|(pid, _)| table.0[pid].is_frozen);
        let is_done = (is_still && self.was_still) || since.elapsed() >= FREEZE_WAIT;
        self.was_still = is_still && !is_done;
        self.since = self.since.filter(|_| !is_done);
        is_done
    }
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Left {
    pub is_top_gone: bool,
    pub refused: Option<String>,
}

fn agents_in(found: &HashMap<u32, u64>) -> Vec<u32> {
    let reports = agents::reports().unwrap_or_default();
    let has_report = |pid: u32| process::find(pid).is_some_and(|found| reports.contains_key(&format!("{pid}-{}", found.started)));
    let has_name = |pid: u32| process::names(pid).is_some_and(|names| names.iter().any(|name| agents::name_of(name).is_some()));
    found.keys().copied().filter(|pid| has_name(*pid) || has_report(*pid)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(rows: &[(u32, u32, u64, u64)]) -> Table {
        let entry = |(pid, parent, unique, first_parent): &(u32, u32, u64, u64)| {
            (*pid, Entry { parent: *parent, unique: *unique, first_parent: *first_parent, ..Entry::default() })
        };
        Table(rows.iter().map(entry).collect())
    }

    fn found(family: &mut Family, rows: &[(u32, u32, u64, u64)]) -> Vec<u32> {
        let mut found = family.find(&table(rows)).into_keys().collect::<Vec<_>>();
        found.sort_unstable();
        found
    }

    #[test]
    fn a_late_child_belongs_to_the_family_when_its_parents_have_ended() {
        let mut family = Family { top: 10, members: HashSet::from([10, 11]), newest: 20 };
        assert_eq!(found(&mut family, &[(2, 1, 10, 1), (3, 2, 11, 10), (9, 1, 12, 10)]), [2, 3], "9 detached itself before");
        assert_eq!(found(&mut family, &[(4, 1, 21, 11), (5, 4, 22, 21), (6, 1, 23, 1), (2, 1, 24, 1)]), [4, 5], "the number 2 is another program now");
        assert_eq!(found(&mut family, &[(7, 1, 25, 22)]), [7]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_program_that_senpai_cannot_stop_does_not_keep_the_others() {
        let mut shell = std::process::Command::new("/bin/sh");
        let shell = shell.args(["-c", "/bin/sleep 30 >/dev/null & echo $!; trap '' TERM; while :; do /bin/sleep 0.1; done"]);
        let mut shell = shell.stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut child = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(shell.stdout.take().unwrap()), &mut child).unwrap();
        let child = child.trim().parse::<u32>().unwrap();
        let refuse = |pid, signal| if pid == child { Err(std::io::ErrorKind::PermissionDenied.into()) } else { process::signal(pid, signal) };
        let mut family = Family::of(shell.id()).unwrap().unwrap();
        for force in [false, true] {
            let left = family.end_with(force, BELOW_WAIT + LOOK_EVERY * 4, refuse).unwrap().unwrap();
            assert_eq!(left.is_top_gone, force, "the shell ignores the question");
            assert!(left.refused.unwrap().starts_with("senpai cannot stop sleep: "));
        }
        shell.wait().unwrap();
        assert_eq!(family.running().unwrap(), [child]);
        assert_eq!(family.end(true).unwrap(), None);
    }

    #[test]
    fn only_what_is_below_is_found_and_a_circle_ends() {
        let table = table(&[(1, 0, 1, 0), (2, 1, 2, 1), (3, 2, 3, 2), (4, 3, 4, 3), (5, 1, 5, 1), (6, 7, 6, 7), (7, 6, 7, 6)]);
        assert_eq!((table.below(2), table.below(5)), (vec![3, 4], vec![]));
    }
}
