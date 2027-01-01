//! When to animate: power and lock state, read straight from the kernel / procfs.
//!
//! AC state comes from `/sys/class/power_supply`. Instead of polling it, we
//! subscribe to kernel uevents on a netlink socket (the same events udev
//! sees) and re-read sysfs whenever a power_supply event arrives. The caller
//! should still re-check occasionally as a safety net; see `Watcher::open`.

use std::fs;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::time::{Duration, Instant};

use nix::sys::socket::{
    bind, recv, socket, AddressFamily, MsgFlags, NetlinkAddr, SockFlag, SockProtocol, SockType,
};

/// What to do on battery power.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BatteryMode {
    Run,
    Throttle,
    Pause,
}

/// Whether the animation is paused. Unplugging (in `BatteryMode::Pause`),
/// plugging in and the user's toggle all set the same flag, so whichever
/// happened last wins.
pub struct Power {
    battery: BatteryMode,
    on_ac: bool,
    paused: bool,
    /// Something covers the wallpaper until then.
    rest: Option<Instant>,
}

impl Power {
    pub fn new(battery: BatteryMode, on_ac: bool) -> Self {
        Power { battery, on_ac, paused: !on_ac && battery == BatteryMode::Pause, rest: None }
    }

    /// Acts only when the state differs from the last call, so re-checks never
    /// undo a toggle.
    pub fn set_ac(&mut self, on_ac: bool) {
        if on_ac == self.on_ac {
            return;
        }
        self.on_ac = on_ac;
        if on_ac {
            self.paused = false;
        } else if self.battery == BatteryMode::Pause {
            self.paused = true;
        }
    }

    pub fn toggle(&mut self) {
        self.paused = !self.paused;
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Stands still for `time`. Nothing else ends or outlasts it, and it changes
    /// nothing of whether the animation is paused.
    pub fn set_rest(&mut self, time: Duration, now: Instant) {
        self.rest = (!time.is_zero()).then(|| now + time);
    }

    pub fn resting(&self, now: Instant) -> bool {
        self.rest.is_some_and(|until| now < until)
    }

    pub fn throttled(&self) -> bool {
        !self.on_ac && self.battery == BatteryMode::Throttle
    }
}

const POWER_SUPPLY_DIR: &str = "/sys/class/power_supply";

/// Whether the machine is running on mains power.
///
/// Mains adapters are authoritative: on AC if any is online. Without any
/// (a machine whose firmware only reports a battery), a discharging battery
/// means battery power. With neither, assume a desktop on AC.
pub fn on_ac() -> bool {
    on_ac_in(Path::new(POWER_SUPPLY_DIR))
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_owned())
}

fn on_ac_in(root: &Path) -> bool {
    let Ok(entries) = fs::read_dir(root) else { return true };
    let (mut mains_seen, mut mains_online, mut discharging) = (false, false, false);
    for entry in entries.filter_map(|e| e.ok()) {
        let dir = entry.path();
        match read_trimmed(&dir.join("type")).as_deref() {
            Some("Mains") => {
                mains_seen = true;
                mains_online |= read_trimmed(&dir.join("online")).as_deref() == Some("1");
            }
            Some("Battery") => {
                discharging |= read_trimmed(&dir.join("status")).as_deref() == Some("Discharging");
            }
            _ => {}
        }
    }
    if mains_seen {
        mains_online
    } else {
        !discharging
    }
}

/// Whether hyprlock is running (the screen is locked, so nothing is visible).
pub fn screen_locked() -> bool {
    let Ok(entries) = fs::read_dir("/proc") else { return false };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .any(|e| read_trimmed(&e.path().join("comm")).as_deref() == Some("hyprlock"))
}

/// Listens for kernel uevents so power changes are noticed immediately.
pub struct Watcher(Option<OwnedFd>);

impl Watcher {
    /// If the socket can't be opened, the watcher is inert and the caller's
    /// periodic re-check is the only source of updates.
    pub fn open() -> Self {
        let open = || -> nix::Result<OwnedFd> {
            let flags = SockFlag::SOCK_NONBLOCK | SockFlag::SOCK_CLOEXEC;
            let protocol = SockProtocol::NetlinkKObjectUEvent;
            let fd = socket(AddressFamily::Netlink, SockType::Datagram, flags, protocol)?;
            // Group 1: events broadcast by the kernel itself; readable without privileges.
            bind(fd.as_raw_fd(), &NetlinkAddr::new(0, 1))?;
            Ok(fd)
        };
        Watcher(
            open()
                .map_err(|e| eprintln!("shades: cannot listen for power events ({e}); polling instead"))
                .ok(),
        )
    }

    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        self.0.as_ref().map(|s| s.as_fd())
    }

    /// Drains pending events; true if any of them concerned a power supply.
    pub fn drain(&self) -> bool {
        let Some(sock) = &self.0 else { return false };
        let mut buf = [0u8; 8192];
        let mut seen = false;
        while let Ok(n @ 1..) = recv(sock.as_raw_fd(), &mut buf, MsgFlags::empty()) {
            seen |= is_power_supply_event(&buf[..n]);
        }
        seen
    }
}

/// Uevents are NUL-separated `KEY=value` strings after an `action@path` header.
fn is_power_supply_event(msg: &[u8]) -> bool {
    msg.split(|&b| b == 0).any(|field| field == b"SUBSYSTEM=power_supply")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_mode_follows_ac_changes() {
        assert!(!Power::new(BatteryMode::Pause, true).paused());
        let mut p = Power::new(BatteryMode::Pause, false);
        assert!(p.paused());
        p.set_ac(true);
        assert!(!p.paused());
        p.set_ac(false);
        assert!(p.paused());
    }

    #[test]
    fn toggle_survives_rechecks_but_not_ac_changes() {
        let mut p = Power::new(BatteryMode::Pause, false);
        p.toggle();
        p.set_ac(false);
        assert!(!p.paused());
        p.set_ac(true); // already running: stays running
        assert!(!p.paused());
        p.toggle();
        p.set_ac(true);
        assert!(p.paused());
        p.set_ac(false); // already paused: stays paused
        assert!(p.paused());
        p.set_ac(true);
        assert!(!p.paused());
    }

    #[test]
    fn a_rest_ends_by_itself_and_leaves_the_pause_alone() {
        let (mut p, now) = (Power::new(BatteryMode::Pause, true), Instant::now());
        p.set_rest(Duration::from_secs(5), now);
        assert!(p.resting(now) && !p.paused());
        assert!(!p.resting(now + Duration::from_secs(5)));
        p.set_paused(true);
        p.set_rest(Duration::ZERO, now);
        assert!(!p.resting(now) && p.paused());
    }

    #[test]
    fn other_modes_do_not_pause_on_battery() {
        for (mode, throttled) in [(BatteryMode::Throttle, true), (BatteryMode::Run, false)] {
            let mut p = Power::new(mode, true);
            assert!(!p.throttled());
            p.set_ac(false);
            assert!(!p.paused());
            assert_eq!(p.throttled(), throttled);
        }
    }

    fn fake_supply(root: &Path, name: &str, files: &[(&str, &str)]) {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        for (file, content) in files {
            fs::write(dir.join(file), format!("{content}\n")).unwrap();
        }
    }

    fn tempdir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("shades-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn mains_online_is_ac() {
        let d = tempdir("online");
        fake_supply(&d, "AC", &[("type", "Mains"), ("online", "1")]);
        fake_supply(&d, "BAT0", &[("type", "Battery"), ("status", "Charging")]);
        assert!(on_ac_in(&d));
    }

    #[test]
    fn mains_offline_is_battery_even_with_usb_sources() {
        let d = tempdir("offline");
        fake_supply(&d, "AC", &[("type", "Mains"), ("online", "0")]);
        fake_supply(&d, "BAT0", &[("type", "Battery"), ("status", "Discharging")]);
        // Like the ucsi-source entries on the ThinkPad: these power peripherals.
        fake_supply(&d, "ucsi-source-psy-USBC000:001", &[("type", "USB"), ("online", "1")]);
        assert!(!on_ac_in(&d));
    }

    #[test]
    fn falls_back_to_battery_status_without_mains() {
        let d = tempdir("nomains");
        fake_supply(&d, "BAT0", &[("type", "Battery"), ("status", "Discharging")]);
        assert!(!on_ac_in(&d));
        fake_supply(&d, "BAT0", &[("type", "Battery"), ("status", "Full")]);
        assert!(on_ac_in(&d));
    }

    #[test]
    fn desktop_without_supplies_is_ac() {
        assert!(on_ac_in(&tempdir("empty")));
    }

    #[test]
    fn recognizes_power_supply_uevents() {
        let msg = b"change@/devices/LNXSYSTM:00/ACPI0003:00/power_supply/AC\0ACTION=change\0SUBSYSTEM=power_supply\0POWER_SUPPLY_ONLINE=0\0";
        assert!(is_power_supply_event(msg));
        assert!(!is_power_supply_event(b"add@/devices/x\0ACTION=add\0SUBSYSTEM=usb\0"));
    }
}
