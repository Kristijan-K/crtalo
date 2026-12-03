//! Until Rune handles Wayland's tablet protocol, use XWayland when a pen is present.
//!
//! Re-exec before Rune starts any threads instead of changing the process environment
//! in place. If X11 is unavailable, retain the normal Wayland launch.

use std::fs;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preference {
    Auto,
    X11,
    Wayland,
}

fn preference(value: Option<&str>) -> Option<Preference> {
    match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        None | Some("") | Some("auto") => Some(Preference::Auto),
        Some("x11") => Some(Preference::X11),
        Some("wayland") => Some(Preference::Wayland),
        _ => None,
    }
}

fn should_try_x11(pref: Preference, wayland: bool, display: bool, tablet: bool) -> bool {
    wayland
        && display
        && match pref {
            Preference::Auto => tablet,
            Preference::X11 => true,
            Preference::Wayland => false,
        }
}

/// udev marks pen-capable input devices with ID_INPUT_TABLET. Reading sysfs and
/// the udev database needs no access to the actual input device or special group.
fn has_tablet(input_dir: &Path, udev_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(input_dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return false;
        };
        let Some(number) = name.strip_prefix("event") else {
            return false;
        };
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let Ok(device) = fs::read_to_string(entry.path().join("dev")) else {
            return false;
        };
        let device = device.trim();
        let Some((major, minor)) = device.split_once(':') else {
            return false;
        };
        if major.is_empty()
            || minor.is_empty()
            || !major.bytes().all(|b| b.is_ascii_digit())
            || !minor.bytes().all(|b| b.is_ascii_digit())
        {
            return false;
        }
        fs::read_to_string(udev_dir.join(format!("c{major}:{minor}")))
            .is_ok_and(|data| data.lines().any(|line| line == "E:ID_INPUT_TABLET=1"))
    })
}

fn env_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty())
}

pub fn prefer_tablet_backend() {
    if rune::is_headless() {
        return;
    }

    let setting = std::env::var("OPENDRAW_BACKEND").ok();
    let pref = preference(setting.as_deref()).unwrap_or_else(|| {
        eprintln!("OpenDraw: OPENDRAW_BACKEND must be auto, x11, or wayland; using auto");
        Preference::Auto
    });
    let wayland = env_set("WAYLAND_DISPLAY") || env_set("WAYLAND_SOCKET");
    let display = env_set("DISPLAY");
    let tablet = pref == Preference::Auto
        && wayland
        && display
        && has_tablet(Path::new("/sys/class/input"), Path::new("/run/udev/data"));
    if !should_try_x11(pref, wayland, display, tablet) {
        return;
    }

    // DISPLAY can be set even when no X server is available. Don't sacrifice a
    // working Wayland window unless a connection can actually be established.
    if x11rb::connect(None).is_err() {
        eprintln!("OpenDraw: X11 is unavailable; continuing with native Wayland");
        return;
    }
    let executable = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("OpenDraw: cannot start XWayland compatibility mode: {error}");
            return;
        }
    };
    eprintln!("OpenDraw: using XWayland for tablet input (OPENDRAW_BACKEND=wayland disables this)");
    let error = Command::new(executable)
        .args(std::env::args_os().skip(1))
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .exec();
    eprintln!(
        "OpenDraw: cannot start XWayland compatibility mode: {error}; continuing with Wayland"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_selection_respects_tablets_and_overrides() {
        assert!(should_try_x11(Preference::Auto, true, true, true));
        assert!(!should_try_x11(Preference::Auto, true, true, false));
        assert!(!should_try_x11(Preference::Auto, false, true, true));
        assert!(!should_try_x11(Preference::Auto, true, false, true));
        assert!(should_try_x11(Preference::X11, true, true, false));
        assert!(!should_try_x11(Preference::X11, true, false, true));
        assert!(!should_try_x11(Preference::Wayland, true, true, true));
        assert_eq!(preference(None), Some(Preference::Auto));
        assert_eq!(preference(Some(" WayLand ")), Some(Preference::Wayland));
        assert_eq!(preference(Some("x11")), Some(Preference::X11));
        assert_eq!(preference(Some("bogus")), None);
    }

    #[test]
    fn tablet_detection_uses_udev_properties_not_device_names() {
        let root =
            std::env::temp_dir().join(format!("opendraw-tablet-test-{}", uuid::Uuid::new_v4()));
        let input = root.join("input");
        let udev = root.join("udev");
        fs::create_dir_all(input.join("event7")).unwrap();
        fs::create_dir_all(&udev).unwrap();
        fs::write(input.join("event7/dev"), "13:71\n").unwrap();
        fs::write(udev.join("c13:71"), "E:ID_INPUT_MOUSE=1\n").unwrap();
        assert!(!has_tablet(&input, &udev));
        fs::write(udev.join("c13:71"), "E:ID_INPUT_TABLET=1\n").unwrap();
        assert!(has_tablet(&input, &udev));
        fs::write(input.join("event7/dev"), "../../bad\n").unwrap();
        assert!(!has_tablet(&input, &udev));
        fs::remove_dir_all(root).unwrap();
    }
}
