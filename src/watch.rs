//! Sleeps until something in a folder changes. The system wakes the process, so waiting costs no work.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::time::Duration;

pub(crate) struct Watch {
    events: OwnedFd,
    #[cfg(target_os = "macos")]
    _folders: Vec<OwnedFd>,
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
    pub(crate) fn new(folders: &[&Path]) -> io::Result<Self> {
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
        Ok(Self { events, _folders: held })
    }

    /// False when nothing changed for as long as `most`.
    pub(crate) fn wait(&self, most: Option<Duration>) -> io::Result<bool> {
        let most = most.map(|most| libc::timespec { tv_sec: most.as_secs() as libc::time_t, tv_nsec: most.subsec_nanos().into() });
        let most = most.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        // SAFETY: the struct holds only numbers and a pointer, so zeros are a valid one,
        // and the system writes at most one event to it.
        let found = unsafe {
            let mut event: libc::kevent = std::mem::zeroed();
            libc::kevent(self.events.as_raw_fd(), std::ptr::null(), 0, &mut event, 1, most)
        };
        if found < 0 { Err(io::Error::last_os_error()) } else { Ok(found > 0) }
    }
}

#[cfg(not(target_os = "macos"))]
impl Watch {
    pub(crate) fn new(folders: &[&Path]) -> io::Result<Self> {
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
        Ok(Self { events })
    }

    /// False when nothing changed for as long as `most`.
    pub(crate) fn wait(&self, most: Option<Duration>) -> io::Result<bool> {
        let mut wanted = libc::pollfd { fd: self.events.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // poll takes whole milliseconds, and rounding down would make the last one a busy loop.
        let most = most.map_or(-1, |most| i32::try_from(most.as_millis() + 1).unwrap_or(i32::MAX));
        // SAFETY: poll reads and writes only `wanted`.
        let found = unsafe { libc::poll(&mut wanted, 1, most) };
        if found <= 0 {
            return if found < 0 { Err(io::Error::last_os_error()) } else { Ok(false) };
        }
        let mut events = [0u8; 4096];
        // SAFETY: the system writes at most the length of `events`.
        let read = unsafe { libc::read(self.events.as_raw_fd(), events.as_mut_ptr().cast(), events.len()) };
        if read < 0 { Err(io::Error::last_os_error()) } else { Ok(true) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_file_ends_the_wait() {
        let folder = std::env::temp_dir().join(format!("senpai-watch-{}", std::process::id()));
        let file = folder.join("task");
        crate::os::write_atomic(&file, b"one").unwrap();
        let watch = Watch::new(&[&folder]).unwrap();
        let soon = Some(Duration::from_millis(50));
        assert!(!watch.wait(soon).unwrap());
        crate::os::write_atomic(&file, b"two").unwrap();
        assert!(watch.wait(Some(Duration::from_secs(10))).unwrap());
        while watch.wait(soon).unwrap() {}
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(watch.wait(Some(Duration::from_secs(10))).unwrap());
        assert!(Watch::new(&[&folder]).is_err());
    }
}
