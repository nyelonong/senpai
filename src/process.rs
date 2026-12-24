pub(crate) struct Process {
    pub parent: u32,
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
    Some(Process { parent: fields.get(1)?.parse().ok()?, started: fields.get(19)?.parse().ok()?, name })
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
        assert_eq!((found.parent, found.started, found.name.as_str()), (7, 98765, "a (b) c"));
    }
}
