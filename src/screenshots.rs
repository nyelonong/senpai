use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use crate::error::{Error, Result};
use crate::json::{Object, Value};
use crate::pystr::PyStr;

const MAX_BYTES: usize = 2 << 20;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u32 = 8_000_000;

#[derive(Clone)]
pub(crate) struct Screenshots {
    before: Option<Vec<u8>>,
    after: Vec<u8>,
}

fn valid_checksum(chunk: &[u8]) -> bool {
    let Some((data, checksum)) = chunk.split_last_chunk::<4>() else { return false };
    let mut crc = u32::MAX;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc == u32::from_be_bytes(*checksum)
}

fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() > MAX_BYTES || !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR") {
        return None;
    }
    let width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) || width * height > MAX_PIXELS {
        return None;
    }
    let fields = bytes.get(24..29)?;
    let valid_depth = match fields[1] {
        0 => matches!(fields[0], 1 | 2 | 4 | 8 | 16),
        3 => matches!(fields[0], 1 | 2 | 4 | 8),
        2 | 4 | 6 => matches!(fields[0], 8 | 16),
        _ => false,
    };
    if !valid_depth || fields[2] != 0 || fields[3] != 0 || fields[4] > 1 || !valid_checksum(bytes.get(12..33)?) {
        return None;
    }
    let mut rest = bytes.get(33..)?;
    let mut has_pixels = false;
    while let Some(header) = rest.get(..8) {
        let size = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
        let end = size.checked_add(12)?;
        if !valid_checksum(rest.get(4..end)?) {
            return None;
        }
        rest = rest.get(end..)?;
        match &header[4..8] {
            b"IDAT" => has_pixels |= size > 0,
            b"acTL" | b"fcTL" | b"fdAT" | b"IHDR" => return None,
            b"IEND" if size == 0 && rest.is_empty() && has_pixels => return Some((width, height)),
            b"IEND" => return None,
            _ => {}
        }
    }
    None
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Result(message.into())
}

fn read_png(dir: &File, name: &std::ffi::CStr) -> Result<Vec<u8>> {
    // An open directory pins the selection; do not follow links or block on a FIFO.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC) };
    let label = name.to_string_lossy();
    if fd < 0 {
        return Err(invalid(format!("cannot open screenshot {label}: {}", std::io::Error::last_os_error())));
    }
    let file = unsafe { File::from_raw_fd(fd) };
    if !file.metadata().is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES as u64) {
        return Err(invalid(format!("screenshot {label} must be a regular file of at most 2 MiB")));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|err| invalid(format!("cannot read screenshot {label}: {err}")))?;
    Ok(bytes)
}

impl Screenshots {
    fn validate(before: Option<Vec<u8>>, after: Vec<u8>, ui: &Value) -> Result<Self> {
        let after_size = dimensions(&after).ok_or_else(|| invalid("after.png must be a static PNG of at most 2 MiB, 4096 px per side and 8 million pixels"))?;
        match (&before, ui.get("before_unavailable")) {
            (Some(before), None) => {
                let before_size = dimensions(before).ok_or_else(|| invalid("before.png must be a static PNG of at most 2 MiB, 4096 px per side and 8 million pixels"))?;
                if before_size != after_size {
                    return Err(invalid("before.png and after.png must have matching dimensions"));
                }
            }
            (None, Some(_)) => {}
            _ => return Err(invalid("screenshot files do not match the guide's before/after selection")),
        }
        Ok(Self { before, after })
    }

    pub(crate) fn load(directory: Option<&str>, ui: Option<&Value>) -> Result<Option<Self>> {
        let (directory, ui) = match (directory, ui) {
            (None, None) => return Ok(None),
            (Some(directory), Some(ui)) => (directory, ui),
            _ => return Err(Error::Usage("--ui-screenshots and a guide with a ui scenario are required together".into())),
        };
        let path = Path::new(directory);
        if !path.is_absolute() {
            return Err(Error::Usage("--ui-screenshots must name an absolute private directory".into()));
        }
        let dir = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)
            .map_err(|err| invalid(format!("cannot open screenshot directory: {err}")))?;
        if !dir.metadata().is_ok_and(|m| m.mode() & 0o077 == 0 && m.uid() == unsafe { libc::geteuid() }) {
            return Err(invalid("screenshot directory must be private and owned by the current user"));
        }
        let before = if ui.get("before_unavailable").is_some() { None } else { Some(read_png(&dir, c"before.png")?) };
        let after = read_png(&dir, c"after.png")?;
        Self::validate(before, after, ui).map(Some)
    }

    pub(crate) fn get(&self, name: &str) -> Option<&[u8]> {
        match name {
            "before.png" => self.before.as_deref(),
            "after.png" => Some(&self.after),
            _ => None,
        }
    }

    pub(crate) fn to_wire(&self) -> Value {
        let mut out = Object::new().with("after", crate::snapshot::hex(&self.after));
        if let Some(before) = &self.before {
            out.insert("before", Value::from(crate::snapshot::hex(before)));
        }
        Value::Object(out)
    }

    pub(crate) fn from_wire(wire: Option<&Value>, ui: Option<&Value>) -> Result<Option<Self>> {
        let (wire, ui) = match (wire, ui) {
            (None, None) => return Ok(None),
            (Some(wire), Some(ui)) => (wire, ui),
            _ => return Err(invalid("missing or unexpected screenshot data")),
        };
        let wire = match wire.as_object() {
            Some(obj) if obj.has_exact_keys(&["after"]) || obj.has_exact_keys(&["before", "after"]) => obj,
            _ => return Err(invalid("malformed screenshot data")),
        };
        let decode = |value: &Value| -> Result<Vec<u8>> {
            let bytes = value.as_pystr().map(PyStr::as_wtf8).unwrap_or_default();
            let digit = |ch| match ch { b'0'..=b'9' => Some(ch - b'0'), b'a'..=b'f' => Some(ch - b'a' + 10), _ => None };
            if bytes.len() > MAX_BYTES * 2 || !bytes.len().is_multiple_of(2) {
                return Err(invalid("malformed screenshot bytes"));
            }
            bytes.as_chunks::<2>().0.iter().map(|pair| digit(pair[0]).zip(digit(pair[1])).map(|(hi, lo)| hi * 16 + lo)
                .ok_or_else(|| invalid("malformed screenshot bytes"))).collect()
        };
        let before = wire.get("before").map(decode).transpose()?;
        let after = decode(wire.get("after").expect("required"))?;
        Self::validate(before, after, ui).map(Some)
    }
}
