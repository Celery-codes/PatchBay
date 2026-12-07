//! Audio endpoint enumeration and virtual-cable detection.

use serde::Serialize;
use wasapi::{DeviceEnumerator, Direction, SessionState};

/// Shaped like the browser's `MediaDeviceInfo` so the UI code is unchanged.
/// `device_id` is the real WASAPI endpoint id — there are no "default" alias
/// entries, so the mix can never silently follow the Windows default device
/// into the user's speakers.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub device_id: String,
    pub label: String,
    /// "audioinput" | "audiooutput"
    pub kind: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
}

/// COM must be initialised on every thread that touches WASAPI. Calling this
/// more than once per thread is harmless.
pub fn init_com() {
    let _ = wasapi::initialize_mta();
}

pub fn list_devices() -> Vec<DeviceInfo> {
    init_com();
    let mut out = Vec::new();
    let Ok(enumerator) = DeviceEnumerator::new() else {
        return out;
    };
    for (direction, kind) in
        [(Direction::Capture, "audioinput"), (Direction::Render, "audiooutput")]
    {
        let Ok(collection) = enumerator.get_device_collection(direction) else {
            continue;
        };
        for device in &collection {
            let Ok(device) = device else { continue };
            let (Ok(id), Ok(name)) = (device.get_id(), device.get_friendlyname()) else {
                continue;
            };
            out.push(DeviceInfo { device_id: id, label: name, kind: kind.to_string() });
        }
    }
    out
}

/// Any VB-CABLE playback endpoint ("CABLE Input", "CABLE In 16ch", and the
/// A/B variants). Used to keep the cable out of the monitor-output picker:
/// monitoring into the cable would feed the user's own audio back into the call.
pub fn is_cable_render_label(label: &str) -> bool {
    let l = label.to_ascii_lowercase();
    l.contains("cable input") || (l.contains("vb-audio") && l.contains("cable"))
}

/// The endpoint the mix is rendered into: the standard stereo "CABLE Input".
pub fn is_cable_input(d: &DeviceInfo) -> bool {
    d.kind == "audiooutput" && d.label.to_ascii_lowercase().contains("cable input")
}

pub fn default_device_id(direction: Direction) -> Option<String> {
    init_com();
    DeviceEnumerator::new().ok()?.get_default_device(direction).ok()?.get_id().ok()
}

/// The device Windows hands to call apps ("default communications device").
pub fn default_communications_id(direction: Direction) -> Option<String> {
    init_com();
    DeviceEnumerator::new()
        .ok()?
        .get_default_device_for_role(direction, wasapi::Role::Communications)
        .ok()?
        .get_id()
        .ok()
}

/// Processes that currently hold an audio render session, for the per-app
/// sharing picker.
pub fn list_audio_processes() -> Vec<ProcessInfo> {
    init_com();
    let mut out: Vec<ProcessInfo> = Vec::new();
    let Ok(enumerator) = DeviceEnumerator::new() else {
        return out;
    };
    let Ok(collection) = enumerator.get_device_collection(Direction::Render) else {
        return out;
    };
    let own = std::process::id();
    for device in &collection {
        let Ok(device) = device else { continue };
        let Ok(manager) = device.get_iaudiosessionmanager() else { continue };
        let Ok(sessions) = manager.get_audiosessionenumerator() else { continue };
        for control in &sessions {
            let Ok(control) = control else { continue };
            if matches!(control.get_state(), Ok(SessionState::Expired)) {
                continue;
            }
            let Ok(pid) = control.get_process_id() else { continue };
            if pid == 0 || pid == own || out.iter().any(|p| p.pid == pid) {
                continue;
            }
            let Some(name) = process_name(pid) else { continue };
            out.push(ProcessInfo { pid, name });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn process_name(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let res =
            QueryFullProcessImageNameW(handle, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(handle);
        res.ok()?;
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let file = path.rsplit(['\\', '/']).next()?.to_string();
        Some(file.strip_suffix(".exe").map(str::to_string).unwrap_or(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(label: &str) -> DeviceInfo {
        DeviceInfo { device_id: "x".into(), label: label.into(), kind: "audiooutput".into() }
    }

    #[test]
    fn recognises_cable_endpoints() {
        assert!(is_cable_input(&out("CABLE Input (VB-Audio Virtual Cable)")));
        assert!(!is_cable_input(&out("CABLE In 16ch (VB-Audio Virtual Cable)")));
        assert!(!is_cable_input(&out("Headphones (HyperX Cloud III)")));
        let mic = DeviceInfo {
            device_id: "x".into(),
            label: "CABLE Output (VB-Audio Virtual Cable)".into(),
            kind: "audioinput".into(),
        };
        assert!(!is_cable_input(&mic));
    }

    #[test]
    fn monitor_picker_excludes_every_cable_render_endpoint() {
        assert!(is_cable_render_label("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_cable_render_label("CABLE In 16ch (VB-Audio Virtual Cable)"));
        assert!(is_cable_render_label("CABLE-A Input (VB-Audio Cable A)"));
        assert!(!is_cable_render_label("Speakers (Realtek Audio)"));
        assert!(!is_cable_render_label("VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)"));
    }
}
