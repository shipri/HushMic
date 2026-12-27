//! What Windows has plugged in: microphones and playback devices, by name.
//!
//! HushMic's Windows setup needs two of them: a microphone to listen to, and
//! an output that some other program treats as a microphone. The second one
//! is VB-CABLE's `CABLE Input`: HushMic plays into it, and apps pick up
//! `CABLE Output`. Nothing here talks to a driver directly; the endpoints are
//! whatever Windows' sound stack reports.

use cpal::traits::{DeviceTrait, HostTrait};
use cpal::Device;

/// A device together with the name Windows shows for it (the picker in
/// Settings, the Device Manager, this program's `devices` output).
///
/// No `Debug`: cpal's `Device` does not implement it, and every message here
/// uses the name rather than the handle.
#[derive(Clone)]
pub struct NamedDevice {
    pub name: String,
    pub device: Device,
}

fn host() -> cpal::Host {
    cpal::default_host()
}

fn named(device: Device) -> NamedDevice {
    // A device whose name cannot be read is still usable; a placeholder beats
    // dropping it from the list.
    let name = device
        .name()
        .unwrap_or_else(|_| "<unnamed device>".to_string());
    NamedDevice { name, device }
}

/// Every capture endpoint Windows offers.
pub fn inputs() -> Result<Vec<NamedDevice>, String> {
    host()
        .input_devices()
        .map_err(|e| format!("Windows did not list the microphones: {e}"))
        .map(|devices| devices.map(named).collect())
}

/// Every playback endpoint Windows offers.
pub fn outputs() -> Result<Vec<NamedDevice>, String> {
    host()
        .output_devices()
        .map_err(|e| format!("Windows did not list the playback devices: {e}"))
        .map(|devices| devices.map(named).collect())
}

/// Windows' default microphone.
pub fn default_input() -> Result<NamedDevice, String> {
    host().default_input_device().map(named).ok_or_else(|| {
        "Windows has no default microphone (Settings > System > Sound > Input)".to_string()
    })
}

/// Windows' default playback device (the speakers).
pub fn default_output() -> Result<NamedDevice, String> {
    host().default_output_device().map(named).ok_or_else(|| {
        "Windows has no default playback device (Settings > System > Sound > Output)".to_string()
    })
}

/// Does a device name answer to what the user typed? `--input usb` finds
/// `Microphone (USB Audio)`; the comparison ignores case and surrounding
/// spaces, and an empty needle matches nothing.
pub fn name_matches(name: &str, needle: &str) -> bool {
    let needle = needle.trim().to_ascii_lowercase();
    !needle.is_empty() && name.to_ascii_lowercase().contains(&needle)
}

/// Is this endpoint the playback side of a virtual cable? VB-CABLE's is
/// `CABLE Input`; the vendor string catches a renamed copy, while
/// `CABLE Output` (the side apps record from) must never be played into.
pub fn is_virtual_cable(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if n.contains("cable output") {
        return false;
    }
    n.contains("cable input") || n.contains("vb-audio")
}

/// The first device answering to `needle`.
pub fn find<'a>(list: &'a [NamedDevice], needle: &str) -> Option<&'a NamedDevice> {
    list.iter().find(|d| name_matches(&d.name, needle))
}

/// The first playback endpoint that is a virtual cable.
pub fn find_cable(list: &[NamedDevice]) -> Option<&NamedDevice> {
    list.iter().find(|d| is_virtual_cable(&d.name))
}

/// One device as a numbered line for `hushmic devices`.
pub fn line(index: usize, name: &str, default: bool) -> String {
    let mark = if default { "  (default)" } else { "" };
    format!("  {}. {}{}", index + 1, name, mark)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_ignores_case_and_padding() {
        assert!(name_matches("Microphone (USB Audio)", "usb AUDIO"));
        assert!(name_matches("Microphone (USB Audio)", "  usb  "));
    }

    #[test]
    fn an_empty_needle_matches_nothing() {
        assert!(!name_matches("Microphone (USB Audio)", ""));
        assert!(!name_matches("Microphone (USB Audio)", "   "));
    }

    #[test]
    fn the_cable_output_is_never_the_playback_side() {
        assert!(is_virtual_cable("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(!is_virtual_cable("CABLE Output (VB-Audio Virtual Cable)"));
        assert!(!is_virtual_cable("Speakers (Realtek(R) Audio)"));
        // A renamed cable still counts, through its vendor string.
        assert!(is_virtual_cable("HushMic cable (VB-Audio)"));
    }

    #[test]
    fn numbered_lines_start_at_one() {
        assert_eq!(line(0, "Speakers", true), "  1. Speakers  (default)");
        assert_eq!(line(1, "Cable", false), "  2. Cable");
    }
}

/// `hushmic devices`: both lists, the defaults marked, and the endpoint
/// HushMic would play into.
pub fn print_all() {
    match inputs() {
        Ok(list) => {
            println!("Microphones (HushMic listens to one of these)");
            if list.is_empty() {
                println!("  none: Settings > System > Sound > Input");
            }
            let default = default_input().ok().map(|d| d.name);
            for (i, d) in list.iter().enumerate() {
                let is_default = default.as_deref() == Some(d.name.as_str());
                println!("{}", line(i, &d.name, is_default));
            }
        }
        Err(e) => println!("Microphones\n  {e}"),
    }
    println!();
    match outputs() {
        Ok(list) => {
            println!("Playback (HushMic plays into a virtual cable)");
            if list.is_empty() {
                println!("  none: Settings > System > Sound > Output");
            }
            let default = default_output().ok().map(|d| d.name);
            let cable = find_cable(&list).map(|d| d.name.clone());
            for (i, d) in list.iter().enumerate() {
                let is_default = default.as_deref() == Some(d.name.as_str());
                let mut text = line(i, &d.name, is_default);
                if cable.as_deref() == Some(d.name.as_str()) {
                    text.push_str("  <- HushMic plays here");
                }
                println!("{text}");
            }
            if cable.is_none() {
                println!();
                println!("No virtual cable: install VB-CABLE (vb-audio.com) so apps can");
                println!("pick HushMic up as a microphone.");
            }
        }
        Err(e) => println!("Playback\n  {e}"),
    }
}
