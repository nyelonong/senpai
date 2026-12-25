use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq)]
pub(crate) enum Event {
    Change,
    ProcessEnd,
    Timeout,
}

pub(crate) struct Watch {
    events: OwnedFd,
    process_ended: bool,
    #[cfg(target_os = "macos")]
    _folders: Vec<OwnedFd>,
    #[cfg(not(target_os = "macos"))]
    process: Option<OwnedFd>,
}

fn owned(descriptor: libc::c_int) -> io::Result<OwnedFd> {
    if descriptor < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the system just gave this descriptor to the caller, and nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(descriptor) })
}

fn path_text(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    Ok(std::ffi::CString::new(path.as_os_str().as_bytes())?)
}

#[cfg(target_os = "macos")]
impl Watch {
    pub(crate) fn new(folders: &[&Path], process: libc::pid_t) -> io::Result<Self> {
        // SAFETY: the call takes no pointer.
        let events = owned(unsafe { libc::kqueue() })?;
        let mut held = Vec::new();
        for folder in folders {
            let path = path_text(folder)?;
            // SAFETY: `path` ends with a NUL and lives longer than the call.
            let folder = owned(unsafe { libc::open(path.as_ptr(), libc::O_EVTONLY | libc::O_CLOEXEC) })?;
            let change = libc::kevent {
                ident: folder.as_raw_fd() as libc::uintptr_t,
                filter: libc::EVFILT_VNODE,
                flags: libc::EV_ADD | libc::EV_CLEAR,
                fflags: libc::NOTE_WRITE | libc::NOTE_DELETE | libc::NOTE_RENAME,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            // SAFETY: the system reads one change and writes no event.
            if unsafe { libc::kevent(events.as_raw_fd(), &change, 1, std::ptr::null_mut(), 0, std::ptr::null()) } < 0 {
                return Err(io::Error::last_os_error());
            }
            held.push(folder);
        }
        let end = libc::kevent {
            ident: process as libc::uintptr_t,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: as above.
        let added = unsafe { libc::kevent(events.as_raw_fd(), &end, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
        // launchd starts no senpai that waits, but it adopts one whose parent ended first.
        let process_ended = process == 1 || added < 0 && is_no_process(&io::Error::last_os_error());
        Ok(Self { events, process_ended, _folders: held })
    }

    fn wait_once(&self, most: Option<Duration>) -> io::Result<Event> {
        let most = most.map(|most| libc::timespec { tv_sec: most.as_secs() as libc::time_t, tv_nsec: most.subsec_nanos().into() });
        let most = most.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        // SAFETY: the struct holds only numbers and a pointer, so zeros are a valid one,
        // and the system writes at most one event to it.
        let (found, event) = unsafe {
            let mut event: libc::kevent = std::mem::zeroed();
            (libc::kevent(self.events.as_raw_fd(), std::ptr::null(), 0, &mut event, 1, most), event)
        };
        match found {
            0 => Ok(Event::Timeout),
            1.. if event.filter == libc::EVFILT_PROC => Ok(Event::ProcessEnd),
            1.. => Ok(Event::Change),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl Watch {
    pub(crate) fn new(folders: &[&Path], process: libc::pid_t) -> io::Result<Self> {
        // SAFETY: the call takes no pointer.
        let events = owned(unsafe { libc::inotify_init1(libc::IN_CLOEXEC) })?;
        for folder in folders {
            let path = path_text(folder)?;
            let kinds = libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_DELETE | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF;
            // SAFETY: `path` ends with a NUL and lives longer than the call.
            if unsafe { libc::inotify_add_watch(events.as_raw_fd(), path.as_ptr(), kinds) } < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        // SAFETY: the call takes no pointer. It does not exist before Linux 5.3, where only a change in
        // a folder then shows the end.
        let process = owned(unsafe { libc::syscall(libc::SYS_pidfd_open, process, 0) } as libc::c_int);
        let process_ended = process.as_ref().is_err_and(is_no_process);
        Ok(Self { events, process_ended, process: process.ok() })
    }

    fn wait_once(&self, most: Option<Duration>) -> io::Result<Event> {
        let process = self.process.as_ref().map_or(-1, |process| process.as_raw_fd());
        let mut wanted = [self.events.as_raw_fd(), process].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // poll takes whole milliseconds, and rounding down would make the last one a busy loop.
        let most = most.map_or(-1, |most| i32::try_from(most.as_millis() + 1).unwrap_or(i32::MAX));
        // SAFETY: poll reads and writes only `wanted`.
        let found = unsafe { libc::poll(wanted.as_mut_ptr(), 2, most) };
        if found <= 0 {
            return if found < 0 { Err(io::Error::last_os_error()) } else { Ok(Event::Timeout) };
        }
        if wanted[1].revents != 0 {
            return Ok(Event::ProcessEnd);
        }
        let mut events = [0u8; 4096];
        // SAFETY: the system writes at most the length of `events`.
        let read = unsafe { libc::read(self.events.as_raw_fd(), events.as_mut_ptr().cast(), events.len()) };
        if read < 0 { Err(io::Error::last_os_error()) } else { Ok(Event::Change) }
    }
}

impl Watch {
    pub(crate) fn wait(&self, most: Option<Duration>) -> io::Result<Event> {
        let end = most.and_then(|most| Instant::now().checked_add(most));
        loop {
            match self.wait_once(end.map(|end| end.saturating_duration_since(Instant::now()))) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                done => return done,
            }
        }
    }

    /// True when the process was gone before the watch could start, so `wait` never reports its end.
    pub(crate) fn process_ended(&self) -> bool {
        self.process_ended
    }
}

fn is_no_process(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::ESRCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_file_ends_the_wait() {
        let folder = std::env::temp_dir().join(format!("senpai-watch-{}", std::process::id()));
        let file = folder.join("task");
        crate::os::write_atomic(&file, b"one").unwrap();
        let own = std::process::id() as libc::pid_t;
        let watch = Watch::new(&[&folder], own).unwrap();
        let soon = Some(Duration::from_millis(50));
        assert_eq!(watch.wait(soon).unwrap(), Event::Timeout);
        crate::os::write_atomic(&file, b"two").unwrap();
        assert_eq!(watch.wait(Some(Duration::from_secs(10))).unwrap(), Event::Change);
        while watch.wait(soon).unwrap() == Event::Change {}
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(watch.wait(Some(Duration::from_secs(10))).unwrap(), Event::Change);
        assert!(Watch::new(&[&folder], own).is_err());
    }

    #[test]
    fn a_signal_does_not_end_the_wait() {
        extern "C" fn nothing(_: libc::c_int) {}
        let watch = Watch::new(&[&std::env::temp_dir().canonicalize().unwrap()], std::process::id() as libc::pid_t).unwrap();
        // SAFETY: the handler does nothing, no other test uses this signal, and this thread lives until the join.
        let waiting = unsafe {
            libc::signal(libc::SIGUSR2, nothing as *const () as libc::sighandler_t);
            libc::pthread_self() as usize
        };
        let sender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            // SAFETY: as above.
            unsafe { libc::pthread_kill(waiting as libc::pthread_t, libc::SIGUSR2) }
        });
        let end = Instant::now() + Duration::from_millis(200);
        while watch.wait(Some(end.saturating_duration_since(Instant::now()))).unwrap() == Event::Change {}
        assert!(Instant::now() >= end);
        assert_eq!(sender.join().unwrap(), 0);
    }

    #[test]
    fn a_process_that_ended_before_the_watch_is_known() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let folder = std::env::temp_dir().canonicalize().unwrap();
        child.wait().unwrap();
        assert!(Watch::new(&[&folder], child.id() as libc::pid_t).unwrap().process_ended());
        assert!(!Watch::new(&[&folder], std::process::id() as libc::pid_t).unwrap().process_ended());
        assert_eq!(Watch::new(&[&folder], 1).unwrap().process_ended(), cfg!(target_os = "macos"));
    }

    #[test]
    fn the_end_of_a_process_ends_the_wait() {
        let mut child = std::process::Command::new("cat").stdin(std::process::Stdio::piped()).spawn().unwrap();
        let watch = Watch::new(&[&std::env::temp_dir().canonicalize().unwrap()], child.id() as libc::pid_t).unwrap();
        drop(child.stdin.take());
        let ended = std::iter::from_fn(|| watch.wait(Some(Duration::from_secs(10))).ok()).find(|event| *event != Event::Change);
        assert_eq!(ended, Some(Event::ProcessEnd));
        child.wait().unwrap();
    }
}
