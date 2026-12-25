use std::path::PathBuf;

pub(crate) struct Process {
    pub parent: u32,
    pub terminal: Option<u32>,
    /// With the ID it names one process, because the system uses an ID again.
    pub started: u64,
    pub name: String,
}

#[cfg(target_os = "macos")]
pub(crate) fn find(pid: u32) -> Option<Process> {
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the struct holds only integers, so zeros are a valid value, and
    // the system writes at most `size` bytes to it.
    let info = unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let written = libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size);
        (written == size).then_some(info)?
    };
    let name = info.pbi_comm.iter().map(|c| *c as u8).take_while(|c| *c != 0).collect::<Vec<_>>();
    Some(Process {
        parent: info.pbi_ppid,
        terminal: Some(info.e_tdev).filter(|device| ![0, u32::MAX].contains(device)),
        started: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
        name: String::from_utf8_lossy(&name).into_owned(),
    })
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn find(pid: u32) -> Option<Process> {
    parse_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// The name is in parentheses and can itself hold spaces and parentheses.
#[cfg(any(test, not(target_os = "macos")))]
fn parse_stat(text: &str) -> Option<Process> {
    let (before, after) = text.rsplit_once(')')?;
    let fields = after.split_whitespace().collect::<Vec<_>>();
    let name = before.split_once('(')?.1.to_string();
    let terminal = fields.get(4)?.parse().ok().filter(|device| *device != 0);
    Some(Process { parent: fields.get(1)?.parse().ok()?, terminal, started: fields.get(19)?.parse().ok()?, name })
}

pub(crate) fn signal(pid: u32, signal: libc::c_int) -> std::io::Result<()> {
    // Zero and negative numbers name whole groups of processes.
    let pid = libc::pid_t::try_from(pid).ok().filter(|pid| *pid > 0).ok_or(std::io::ErrorKind::InvalidInput)?;
    // SAFETY: the call takes no pointer.
    if unsafe { libc::kill(pid, signal) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// More than the depth of a real tree, and an end for one that always grows.
const MOST_LOOKS: usize = 100;
const QUIET_LOOKS: usize = 5;
const LOOK_PAUSE: std::time::Duration = std::time::Duration::from_millis(5);

/// Ends a child that nobody waited for, and all that it started. A stopped
/// process starts nothing more, and its number stays its own. The stop comes a
/// moment after the signal, and a new child can show up later still, so the
/// tree is done only after some looks without a new one. A process whose own
/// parent ended before this call is not found.
pub(crate) fn end_tree(child: u32) {
    let mut tree = vec![child];
    let (mut stopped, mut quiet) = (0, 0);
    for _ in 0..MOST_LOOKS {
        for pid in &tree[stopped..] {
            let _ = signal(*pid, libc::SIGSTOP);
        }
        stopped = tree.len();
        let new = children(&tree).into_iter().filter(|pid| !tree.contains(pid)).collect::<Vec<_>>();
        if new.is_empty() {
            quiet += 1;
            if quiet == QUIET_LOOKS {
                break;
            }
            std::thread::sleep(LOOK_PAUSE);
        } else {
            quiet = 0;
            tree.extend(new);
        }
    }
    for pid in tree {
        let _ = signal(pid, libc::SIGKILL);
    }
}

pub(crate) use details::*;

/// One process of any user. The system never uses `unique` again.
/// `first_parent` stays the same when that parent ends, until the process
/// starts another program file: then the system sets it to the parent of now.
#[derive(Clone, Default)]
pub(crate) struct Entry {
    pub parent: u32,
    pub unique: u64,
    pub first_parent: u64,
    pub is_frozen: bool,
    pub name: String,
}

#[cfg(target_os = "macos")]
mod details {
    use std::collections::BTreeMap;
    use std::ffi::OsStr;
    use std::mem::{size_of, zeroed};
    use std::os::unix::ffi::OsStrExt;
    use super::{Entry, PathBuf};

    const ARG_MAX: usize = 1024 * 1024;
    const PROC_ALL_PIDS: u32 = 1;
    const PROC_UID_ONLY: u32 = 4;
    const PROC_PIDFDSOCKETINFO: libc::c_int = 3;
    const SOCKINFO_TCP: libc::c_int = 2;
    const TSI_S_LISTEN: libc::c_int = 1;

    /// `struct socket_fdinfo` of <sys/proc_info.h>, up to the last field that
    /// is read here. `rest` leaves room for the other kinds of sockets.
    #[repr(C)]
    struct SocketInfo {
        file: [u64; 3],
        stat: libc::vinfo_stat,
        handles: [u64; 2],
        kind_of_socket: [libc::c_int; 3],
        options: [libc::c_short; 8],
        out_of_band: u32,
        buffers: [[u32; 6]; 2],
        kind: libc::c_int,
        reserved: u32,
        foreign_port: libc::c_int,
        local_port: libc::c_int,
        address: [u64; 9],
        state: libc::c_int,
        rest: [u8; 1024],
    }

    pub(crate) fn ids_of_this_user() -> Option<Vec<u32>> {
        // SAFETY: the call takes no pointer.
        ids(PROC_UID_ONLY, unsafe { libc::geteuid() })
    }

    fn ids(kind: u32, of: u32) -> Option<Vec<u32>> {
        let list = |buffer: *mut libc::c_void, size| {
            // SAFETY: the system writes at most `size` bytes, and none to a null buffer.
            let bytes = unsafe { libc::proc_listpids(kind, of, buffer, size) };
            usize::try_from(bytes).ok().map(|bytes| bytes / size_of::<u32>())
        };
        let mut ids = vec![0u32; list(std::ptr::null_mut(), 0)? + 64];
        let found = list(ids.as_mut_ptr().cast(), (ids.len() * size_of::<u32>()) as libc::c_int)?;
        ids.truncate(found);
        ids.retain(|id| *id != 0);
        Some(ids)
    }

    pub(crate) fn folder(pid: u32) -> Option<PathBuf> {
        let size = size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
        // SAFETY: zeros are a valid value of the struct, and the system writes
        // at most `size` bytes to it.
        let info = unsafe {
            let mut info: libc::proc_vnodepathinfo = zeroed();
            let written = libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut info).cast(), size);
            (written == size).then_some(info)?
        };
        let path = info.pvi_cdir.vip_path.as_flattened().iter().map(|c| *c as u8).take_while(|c| *c != 0).collect::<Vec<_>>();
        (!path.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(&path)))
    }

    /// The kinds of `proc_pidinfo` that answer for the processes of every user, unlike `find`.
    fn numbers<const COUNT: usize>(pid: u32, kind: libc::c_int) -> Option<[u32; COUNT]> {
        let mut info = [0u32; COUNT];
        let size = size_of_val(&info) as libc::c_int;
        // SAFETY: the system writes at most `size` bytes to `info`.
        let written = unsafe { libc::proc_pidinfo(pid as libc::c_int, kind, 0, info.as_mut_ptr().cast(), size) };
        (written == size).then_some(info)
    }

    /// `struct proc_bsdshortinfo` of <sys/proc_info.h>: the second number is
    /// the parent, the fourth the state, and the name fills the numbers 4 to 7.
    fn short_info(pid: u32) -> Option<[u32; 16]> {
        numbers(pid, 13)
    }

    pub(crate) fn parent(pid: u32) -> Option<u32> {
        short_info(pid).map(|info| info[1])
    }

    pub(crate) fn unique(pid: u32) -> Option<u64> {
        unique_and_first_parent(pid).map(|(unique, _)| unique)
    }

    /// `struct proc_uniqidentifierinfo` of <sys/proc_info.h>: 16 bytes for the
    /// program file, then two numbers of 8 bytes.
    fn unique_and_first_parent(pid: u32) -> Option<(u64, u64)> {
        let info = numbers::<14>(pid, 17)?;
        let long = |at: usize| u64::from(info[at]) | u64::from(info[at + 1]) << 32;
        Some((long(4), long(6)))
    }

    pub(crate) fn table() -> Option<BTreeMap<u32, Entry>> {
        let entry = |pid| {
            let (unique, first_parent) = unique_and_first_parent(pid)?;
            let info = short_info(pid)?;
            let name = info[4..8].iter().flat_map(|part| part.to_ne_bytes()).take_while(|c| *c != 0).collect::<Vec<_>>();
            Some((pid, Entry { parent: info[1], unique, first_parent, is_frozen: info[3] == libc::SSTOP, name: String::from_utf8_lossy(&name).into_owned() }))
        };
        Some(ids(PROC_ALL_PIDS, 0)?.into_iter().filter_map(entry).collect())
    }

    pub(crate) fn children(parents: &[u32]) -> Vec<u32> {
        ids(PROC_ALL_PIDS, 0).unwrap_or_default().into_iter().filter(|id| parent(*id).is_some_and(|parent| parents.contains(&parent))).collect()
    }

    /// The memory that Activity Monitor shows, in bytes.
    pub(crate) fn memory(pid: u32) -> u64 {
        // SAFETY: the struct holds only integers, and version 0 is what the call fills.
        unsafe {
            let mut usage: libc::rusage_info_v0 = zeroed();
            let done = libc::proc_pid_rusage(pid as libc::c_int, libc::RUSAGE_INFO_V0, (&raw mut usage).cast());
            if done == 0 { usage.ri_phys_footprint } else { 0 }
        }
    }

    pub(crate) fn listening_ports(pid: u32) -> Vec<u16> {
        let pid = pid as libc::c_int;
        let list = |buffer: *mut libc::c_void, size| {
            // SAFETY: the system writes at most `size` bytes, and none to a null buffer.
            let bytes = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, buffer, size) };
            usize::try_from(bytes).unwrap_or(0) / size_of::<libc::proc_fdinfo>()
        };
        let mut files = vec![libc::proc_fdinfo { proc_fd: 0, proc_fdtype: 0 }; list(std::ptr::null_mut(), 0)];
        let found = list(files.as_mut_ptr().cast(), (files.len() * size_of::<libc::proc_fdinfo>()) as libc::c_int);
        files.truncate(found);
        let sockets = files.iter().filter(|file| file.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32);
        let mut ports = sockets.filter_map(|file| listening_port(pid, file.proc_fd)).collect::<Vec<_>>();
        ports.sort_unstable();
        ports.dedup();
        ports
    }

    fn listening_port(pid: libc::c_int, file: i32) -> Option<u16> {
        // SAFETY: the struct holds only integers, and the system writes at most
        // its size.
        let info = unsafe {
            let mut info: SocketInfo = zeroed();
            let size = size_of::<SocketInfo>() as libc::c_int;
            (libc::proc_pidfdinfo(pid, file, PROC_PIDFDSOCKETINFO, (&raw mut info).cast(), size) > 0).then_some(info)?
        };
        (info.kind == SOCKINFO_TCP && info.state == TSI_S_LISTEN).then(|| u16::from_be(info.local_port as u16))
    }

    /// The names of the program file and of the title that the process gave
    /// itself. The arguments can hold a password, so they are not returned.
    pub(crate) fn names(pid: u32) -> Option<[String; 2]> {
        let line = CommandLine::read(pid)?;
        let name = |path: &PathBuf| Some(path.file_name()?.to_string_lossy().into_owned());
        Some([name(&line.program)?, line.title.as_ref().and_then(name).unwrap_or_default()])
    }

    /// The device of a `launchd_sim`, whose first argument is a file in the folder of the device.
    pub(crate) fn simulated_device(pid: u32) -> Option<String> {
        let file = CommandLine::read(pid)?.first_argument?;
        let mut parts = file.iter().skip_while(|part| *part != "Devices");
        Some(parts.nth(1)?.to_string_lossy().into_owned())
    }

    struct CommandLine {
        program: PathBuf,
        title: Option<PathBuf>,
        first_argument: Option<PathBuf>,
    }

    impl CommandLine {
        fn read(pid: u32) -> Option<Self> {
            let mut query = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
            // A smaller buffer gets the end of the text, without the names.
            let mut text = vec![0u8; ARG_MAX];
            let mut size = text.len();
            // SAFETY: the system writes at most `size` bytes to `text`.
            let done = unsafe { libc::sysctl(query.as_mut_ptr(), 3, text.as_mut_ptr().cast(), &raw mut size, std::ptr::null_mut(), 0) };
            let text = text.get(size_of::<libc::c_int>()..size).filter(|_| done == 0)?;
            let mut parts = text.split(|byte| *byte == 0).filter(|part| !part.is_empty()).map(|part| PathBuf::from(OsStr::from_bytes(part)));
            Some(Self { program: parts.next()?, title: parts.next(), first_argument: parts.next() })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn this_process_is_described() {
            let own = std::process::id();
            assert!(ids_of_this_user().unwrap().contains(&own));
            assert_eq!(folder(own).unwrap(), std::env::current_dir().unwrap().canonicalize().unwrap());
            assert!(memory(own) > 100_000);
            let program = std::env::current_exe().unwrap();
            assert_eq!(names(own).unwrap()[0], program.file_name().unwrap().to_string_lossy());
        }

        #[test]
        fn the_parent_is_found_for_a_process_of_root_too() {
            assert_eq!(parent(std::process::id()), Some(std::os::unix::process::parent_id()));
            assert_eq!(parent(1), Some(0));
        }

        #[test]
        fn the_first_parent_is_known_after_it_ended() {
            let mut shell = std::process::Command::new("/bin/sh");
            let shell = shell.args(["-c", "/bin/sleep 20 >/dev/null & echo $!; echo $$; read -r _"]);
            let mut shell = shell.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
            let mut lines = std::io::BufRead::lines(std::io::BufReader::new(shell.stdout.take().unwrap()));
            let mut next = || lines.next().unwrap().unwrap().parse::<u32>().unwrap();
            let (child, parent) = (next(), next());
            let is_sleep = |pid: &u32| names(*pid).is_some_and(|names| names[0] == "sleep");
            while !is_sleep(&child) {
                std::thread::yield_now();
            }
            let before = table().unwrap();
            assert_eq!((before[&child].parent, before[&child].first_parent), (parent, before[&parent].unique));
            assert_eq!(before[&1].name, "launchd");
            shell.kill().unwrap();
            shell.wait().unwrap();
            let after = table().unwrap();
            assert_eq!((after[&child].parent, after[&child].first_parent), (1, before[&parent].unique));
            super::super::signal(child, libc::SIGKILL).unwrap();
        }

        #[test]
        fn only_listening_ports_are_found() {
            let four = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let six = std::net::TcpListener::bind("[::1]:0").unwrap();
            let client = std::net::TcpStream::connect(four.local_addr().unwrap()).unwrap();
            let found = listening_ports(std::process::id());
            for listener in [&four, &six] {
                assert!(found.contains(&listener.local_addr().unwrap().port()), "{found:?}");
            }
            assert!(!found.contains(&client.local_addr().unwrap().port()));
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod details {
    use std::collections::BTreeMap;

    use super::{Entry, PathBuf};

    pub(crate) fn table() -> Option<BTreeMap<u32, Entry>> {
        None
    }

    pub(crate) fn unique(_: u32) -> Option<u64> {
        None
    }

    pub(crate) fn ids_of_this_user() -> Option<Vec<u32>> {
        None
    }

    pub(crate) fn folder(_: u32) -> Option<PathBuf> {
        None
    }

    pub(crate) fn parent(_: u32) -> Option<u32> {
        None
    }

    pub(crate) fn children(parents: &[u32]) -> Vec<u32> {
        let ids = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|entry| entry.file_name().to_str()?.parse().ok());
        ids.filter(|id| super::find(*id).is_some_and(|process| parents.contains(&process.parent))).collect()
    }

    pub(crate) fn memory(_: u32) -> u64 {
        0
    }

    pub(crate) fn listening_ports(_: u32) -> Vec<u16> {
        Vec::new()
    }

    pub(crate) fn names(_: u32) -> Option<[String; 2]> {
        None
    }

    pub(crate) fn simulated_device(_: u32) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_found() {
        let own = find(std::process::id()).unwrap();
        assert_eq!(own.parent, std::os::unix::process::parent_id());
        assert_eq!(own.started, find(std::process::id()).unwrap().started);
        assert!(find(u32::MAX >> 1).is_none());
    }

    #[test]
    fn a_tree_that_grows_ends_whole() {
        use std::os::unix::process::CommandExt;
        for round in 0..20 {
            let grow = "f() { if [ $1 -gt 0 ]; then f $(($1 - 1)) & wait; else sleep 5; fi; }; f 60";
            let mut shell = std::process::Command::new("/bin/sh").args(["-c", grow]).process_group(0).spawn().unwrap();
            let group = shell.id() as libc::pid_t;
            std::thread::sleep(std::time::Duration::from_millis(5 + round));
            end_tree(shell.id());
            shell.wait().unwrap();
            // SAFETY: the calls take no pointer. While a process of the group is left, its number stays its own.
            let is_left = || unsafe { libc::killpg(group, 0) } == 0;
            let until = std::time::Instant::now() + std::time::Duration::from_millis(300);
            while is_left() && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let survived = is_left();
            if survived {
                // SAFETY: as above.
                unsafe { libc::killpg(group, libc::SIGKILL) };
            }
            assert!(!survived, "round {round}");
        }
    }

    #[test]
    fn a_name_with_parentheses_is_read_whole() {
        let line = "42 (a (b) c) S 7 1 1 0 -1 4194304 1 0 0 0 0 0 0 0 20 0 1 0 98765 1 1";
        let found = parse_stat(line).unwrap();
        assert_eq!((found.parent, found.started, found.name.as_str(), found.terminal), (7, 98765, "a (b) c", None));
    }
}
