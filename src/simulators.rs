use std::collections::HashMap;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::json::{self, Object, Value};
use crate::session::text_of;
use crate::work::Outcome;

/// Each simulator runs its programs below a process with this name.
pub(crate) const PROGRAM: &str = "launchd_sim";
const LIST_WAIT: Duration = Duration::from_secs(5);

fn simctl(arguments: &[&str]) -> Command {
    let mut command = Command::new("xcrun");
    command.arg("simctl").args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

pub(crate) fn names_by_device() -> HashMap<String, String> {
    read_list().as_ref().and_then(parse).unwrap_or_default()
}

fn read_list() -> Option<Value> {
    let mut list = simctl(&["list", "devices", "booted", "-j"]).stdout(Stdio::piped()).spawn().ok()?;
    let mut output = list.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        output.read_to_string(&mut text).ok().map(|_| text)
    });
    let deadline = Instant::now() + LIST_WAIT;
    while matches!(list.try_wait(), Ok(None)) {
        if Instant::now() >= deadline {
            let _ = list.kill();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    json::loads_str(&reader.join().ok()??).ok()
}

fn parse(list: &Value) -> Option<HashMap<String, String>> {
    let runtimes = list.get("devices")?.as_object()?;
    let mut names = HashMap::new();
    for (runtime, devices) in runtimes.iter() {
        let version = system_from_runtime_id(&runtime.display());
        for device in devices.as_array()?.iter().filter_map(Value::as_object) {
            let shown = |device: &Object| Some((text_of(device, "udid")?.to_string(), format!("{}, {version}", text_of(device, "name")?)));
            names.extend(shown(device));
        }
    }
    Some(names)
}

fn system_from_runtime_id(runtime: &str) -> String {
    let name = runtime.rsplit('.').next().unwrap_or(runtime);
    name.split_once('-').map_or(name.to_string(), |(system, version)| format!("{system} {}", version.replace('-', ".")))
}

pub(crate) struct Shutdown(Child);

impl Shutdown {
    pub(crate) fn start(device: &str) -> Outcome<Self> {
        simctl(&["shutdown", device]).spawn().map(Self).map_err(|e| format!("unable to run xcrun simctl: {e}"))
    }

    pub(crate) fn failure(&mut self) -> Option<String> {
        let status = self.0.try_wait().ok()?.filter(|status| !status.success())?;
        Some(format!("xcrun simctl did not shut the simulator down ({status})"))
    }

    pub(crate) fn finish_alone(mut self) {
        std::thread::spawn(move || self.0.wait());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_is_read_from_the_name_of_the_runtime() {
        let names = ["com.apple.CoreSimulator.SimRuntime.iOS-27-3", "com.apple.CoreSimulator.SimRuntime.watchOS-13-0-1", "other"].map(system_from_runtime_id);
        assert_eq!(names, ["iOS 27.3", "watchOS 13.0.1", "other"]);
    }
}
