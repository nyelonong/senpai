use std::ffi::CString;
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
pub(crate) const MAX_SCENARIOS: usize = 8;
const MAX_TOTAL_BYTES: usize = 16 << 20;

#[derive(Clone)]
struct Pair {
    before: Option<Vec<u8>>,
    after: Vec<u8>,
}

#[derive(Clone)]
pub(crate) struct Screenshots {
    pairs: Vec<Pair>,
    numbered: bool,
}

fn scenarios(ui: &Value) -> (Vec<&Value>, bool) {
    match ui.as_array() {
        Some(list) => (list.iter().collect(), true),
        None => (vec![ui], false),
    }
}

fn file_name(numbered: bool, index: usize, side: &str) -> String {
    if numbered { format!("{}-{side}.png", index + 1) } else { format!("{side}.png") }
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

impl Pair {
    fn validate(before: Option<Vec<u8>>, after: Vec<u8>, scenario: &Value, names: (&str, &str)) -> Result<Self> {
        let (before_name, after_name) = names;
        let bounds = "must be a static PNG of at most 2 MiB, 4096 px per side and 8 million pixels";
        let after_size = dimensions(&after).ok_or_else(|| invalid(format!("{after_name} {bounds}")))?;
        match (&before, scenario.get("before_unavailable")) {
            (Some(before), None) => {
                let before_size = dimensions(before).ok_or_else(|| invalid(format!("{before_name} {bounds}")))?;
                if before_size != after_size {
                    return Err(invalid(format!("{before_name} and {after_name} must have matching dimensions")));
                }
            }
            (None, Some(_)) => {}
            _ => return Err(invalid("screenshot files do not match the guide's before/after selection")),
        }
        Ok(Self { before, after })
    }

    fn to_wire(&self) -> Value {
        let mut out = Object::new().with("after", crate::snapshot::hex(&self.after));
        if let Some(before) = &self.before {
            out.insert("before", Value::from(crate::snapshot::hex(before)));
        }
        Value::Object(out)
    }
}

fn decode(value: &Value) -> Result<Vec<u8>> {
    let bytes = value.as_pystr().map(PyStr::as_wtf8).unwrap_or_default();
    let digit = |ch| match ch { b'0'..=b'9' => Some(ch - b'0'), b'a'..=b'f' => Some(ch - b'a' + 10), _ => None };
    if bytes.len() > MAX_BYTES * 2 || !bytes.len().is_multiple_of(2) {
        return Err(invalid("malformed screenshot bytes"));
    }
    bytes.as_chunks::<2>().0.iter().map(|pair| digit(pair[0]).zip(digit(pair[1])).map(|(hi, lo)| hi * 16 + lo)
        .ok_or_else(|| invalid("malformed screenshot bytes"))).collect()
}

fn pair_from_wire(wire: &Value) -> Result<(Option<Vec<u8>>, Vec<u8>)> {
    let wire = match wire.as_object() {
        Some(obj) if obj.has_exact_keys(&["after"]) || obj.has_exact_keys(&["before", "after"]) => obj,
        _ => return Err(invalid("malformed screenshot data")),
    };
    Ok((wire.get("before").map(decode).transpose()?, decode(wire.get("after").expect("required"))?))
}

impl Screenshots {
    fn validate(captured: Vec<(Option<Vec<u8>>, Vec<u8>)>, ui: &Value) -> Result<Self> {
        let (scenarios, numbered) = scenarios(ui);
        if captured.len() != scenarios.len() || scenarios.len() > MAX_SCENARIOS {
            return Err(invalid("screenshot files do not match the guide's scenarios"));
        }
        let total: usize = captured.iter().map(|(before, after)| after.len() + before.as_ref().map_or(0, Vec::len)).sum();
        if total > MAX_TOTAL_BYTES {
            return Err(invalid("screenshots must total at most 16 MiB"));
        }
        let pairs = captured.into_iter().zip(scenarios).enumerate().map(|(index, ((before, after), scenario))| {
            Pair::validate(before, after, scenario, (&file_name(numbered, index, "before"), &file_name(numbered, index, "after")))
        }).collect::<Result<_>>()?;
        Ok(Self { pairs, numbered })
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
        let (scenarios, numbered) = scenarios(ui);
        let read = |index: usize, side: &str| {
            let name = CString::new(file_name(numbered, index, side)).expect("no NUL in a screenshot name");
            read_png(&dir, &name)
        };
        let captured = scenarios.iter().enumerate().map(|(index, scenario)| {
            let before = if scenario.get("before_unavailable").is_some() { None } else { Some(read(index, "before")?) };
            Ok((before, read(index, "after")?))
        }).collect::<Result<_>>()?;
        Self::validate(captured, ui).map(Some)
    }

    pub(crate) fn get(&self, name: &str) -> Option<&[u8]> {
        let (index, side) = if self.numbered {
            let (number, side) = name.split_once('-')?;
            let index = number.parse::<usize>().ok().filter(|n| n.to_string() == number)?.checked_sub(1)?;
            (index, side)
        } else {
            (0, name)
        };
        let pair = self.pairs.get(index)?;
        match side {
            "before.png" => pair.before.as_deref(),
            "after.png" => Some(&pair.after),
            _ => None,
        }
    }

    pub(crate) fn to_wire(&self) -> Value {
        if self.numbered {
            Value::Object(Object::new().with("pairs", Value::Array(self.pairs.iter().map(Pair::to_wire).collect())))
        } else {
            self.pairs[0].to_wire()
        }
    }

    pub(crate) fn from_wire(wire: Option<&Value>, ui: Option<&Value>) -> Result<Option<Self>> {
        let (wire, ui) = match (wire, ui) {
            (None, None) => return Ok(None),
            (Some(wire), Some(ui)) => (wire, ui),
            _ => return Err(invalid("missing or unexpected screenshot data")),
        };
        let captured = if ui.as_array().is_some() {
            match wire.as_object().filter(|obj| obj.has_exact_keys(&["pairs"])).and_then(|obj| obj.get("pairs")?.as_array()) {
                Some(pairs) => pairs.iter().map(pair_from_wire).collect::<Result<_>>()?,
                None => return Err(invalid("malformed screenshot data")),
            }
        } else {
            vec![pair_from_wire(wire)?]
        };
        Self::validate(captured, ui).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_names_need_a_plain_number_in_range() {
        let pair = || Pair { before: Some(b"b".to_vec()), after: b"a".to_vec() };
        let shots = Screenshots { pairs: vec![pair(), Pair { before: None, after: b"c".to_vec() }], numbered: true };
        assert_eq!(Some(&b"b"[..]), shots.get("1-before.png"));
        assert_eq!(Some(&b"c"[..]), shots.get("2-after.png"));
        for name in ["2-before.png", "3-after.png", "0-after.png", "01-after.png", "+1-after.png", "after.png", "1-other.png"] {
            assert_eq!(None, shots.get(name), "{name}");
        }
        let single = Screenshots { pairs: vec![pair()], numbered: false };
        assert_eq!(Some(&b"a"[..]), single.get("after.png"));
        assert_eq!(None, single.get("1-after.png"));
    }

    #[test]
    fn captures_must_match_the_scenarios_and_stay_under_the_total() {
        let ui = crate::json::loads_str(r#"[{"scenario":"A","before_unavailable":"new"},{"scenario":"B","before_unavailable":"new"}]"#).unwrap();
        assert!(Screenshots::validate(vec![(None, vec![0; 4])], &ui).err().expect("rejected").message().contains("scenarios"));
        let big = vec![(None, vec![0; MAX_BYTES]); 9];
        let many = crate::json::loads_str(&format!("[{}]", [r#"{"scenario":"A","before_unavailable":"new"}"#; 9].join(","))).unwrap();
        assert!(Screenshots::validate(big, &many).is_err());
        let heavy = vec![(None, vec![0; MAX_TOTAL_BYTES / 2 + 1]), (None, vec![0; MAX_TOTAL_BYTES / 2])];
        assert_eq!("screenshots must total at most 16 MiB", Screenshots::validate(heavy, &ui).err().expect("rejected").message());
    }
}
