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

pub(crate) fn ask_to_end(pid: u32) -> std::io::Result<()> {
    signal(pid, libc::SIGTERM)
}

pub(crate) fn kill(pid: u32) -> std::io::Result<()> {
    signal(pid, libc::SIGKILL)
}

fn signal(pid: u32, signal: libc::c_int) -> std::io::Result<()> {
    // Zero and negative numbers name whole groups of processes.
    let pid = libc::pid_t::try_from(pid).ok().filter(|pid| *pid > 0).ok_or(std::io::ErrorKind::InvalidInput)?;
    // SAFETY: the call takes no pointer.
    if unsafe { libc::kill(pid, signal) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

pub(crate) use details::*;

#[cfg(target_os = "macos")]
mod details {
    use std::ffi::OsStr;
    use std::mem::{size_of, zeroed};
    use std::os::unix::ffi::OsStrExt;
    use super::PathBuf;

    const ARG_MAX: usize = 1024 * 1024;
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
        let user = unsafe { libc::geteuid() };
        let list = |buffer: *mut libc::c_void, size| {
            // SAFETY: the system writes at most `size` bytes, and none to a null buffer.
            let bytes = unsafe { libc::proc_listpids(PROC_UID_ONLY, user, buffer, size) };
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

    /// Works for the processes of every user, unlike `find`.
    pub(crate) fn parent(pid: u32) -> Option<u32> {
        const PROC_PIDT_SHORTBSDINFO: libc::c_int = 13;
        // `struct proc_bsdshortinfo` of <sys/proc_info.h>: 16 numbers of 4
        // bytes, of which the second is the parent.
        let mut info = [0u32; 16];
        let size = size_of_val(&info) as libc::c_int;
        // SAFETY: the system writes at most `size` bytes to `info`.
        let written = unsafe { libc::proc_pidinfo(pid as libc::c_int, PROC_PIDT_SHORTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
        (written == size).then_some(info[1])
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
    use super::PathBuf;

    pub(crate) fn ids_of_this_user() -> Option<Vec<u32>> {
        None
    }

    pub(crate) fn folder(_: u32) -> Option<PathBuf> {
        None
    }

    pub(crate) fn parent(_: u32) -> Option<u32> {
        None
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
    fn a_name_with_parentheses_is_read_whole() {
        let line = "42 (a (b) c) S 7 1 1 0 -1 4194304 1 0 0 0 0 0 0 0 20 0 1 0 98765 1 1";
        let found = parse_stat(line).unwrap();
        assert_eq!((found.parent, found.started, found.name.as_str(), found.terminal), (7, 98765, "a (b) c", None));
    }
}
