//! `shades-forge watch`: waits for triggers and runs their recipes, one at a time.

use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nix::libc;

use crate::forge;
use crate::process::{self, Group};
use crate::recipe::{base, Book, Command, Trigger};
use crate::Result;

/// How often the clock is looked at. A longer sleep would miss a suspend, since
/// `Instant` stands still in one.
const TICK: Duration = Duration::from_secs(20);
/// Before a watched command that ended is started again.
const RESTART: Duration = Duration::from_secs(30);

struct Watch<'a> {
    name: &'a str,
    trigger: &'a Trigger,
    /// An event waiting for things to settle, and when it arrived.
    pending: Option<(String, Instant)>,
    last: Option<Instant>,
}

pub fn watch(book: &Book) -> Result<()> {
    let mut watches: Vec<Watch> = book
        .recipes
        .values()
        .filter(|r| r.trigger != Trigger::Manual)
        .map(|r| Watch { name: &r.name, trigger: &r.trigger, pending: None, last: None })
        .collect();
    if watches.is_empty() {
        return Err("no recipe has a trigger".into());
    }
    let (send, events) = mpsc::channel();
    for (i, w) in watches.iter().enumerate() {
        if let Trigger::Lines { command, .. } = w.trigger {
            let (command, send) = (command.clone(), send.clone());
            std::thread::spawn(move || follow(i, &command, &send));
        }
    }
    loop {
        let wait = watches.iter().filter_map(|w| w.due_in(Instant::now())).fold(TICK, Duration::min);
        match events.recv_timeout(wait) {
            Ok((i, line)) => {
                take(&mut watches[i], line);
                // Events that piled up during a run count as one.
                while let Ok((i, line)) = events.try_recv() {
                    take(&mut watches[i], line);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("no more events".into()),
        }
        for w in &mut watches {
            if let Some(event) = w.fire(Instant::now()) {
                if let Err(e) = forge::run(book, w.name, &event) {
                    eprintln!("shades-forge: {}: {e}", w.name);
                }
                // From the end, so that a slow recipe does not run back to back.
                w.last = Some(Instant::now());
            }
        }
    }
}

fn take(w: &mut Watch, line: String) {
    w.pending = Some((line, Instant::now()));
}

impl Watch<'_> {
    fn due_in(&self, now: Instant) -> Option<Duration> {
        let Trigger::Lines { settle, at_most_every, .. } = self.trigger else { return None };
        let (_, since) = self.pending.as_ref()?;
        let rested = self.last.map_or(*since, |l| l + *at_most_every);
        Some((*since + *settle).max(rested).saturating_duration_since(now))
    }

    /// The event to run for, if it is time.
    fn fire(&mut self, now: Instant) -> Option<String> {
        match self.trigger {
            Trigger::Manual => None,
            Trigger::Lines { .. } => {
                if self.due_in(now)? > Duration::ZERO {
                    return None;
                }
                self.pending.take().map(|(line, _)| line)
            }
            Trigger::Every(period) => {
                let (unix, _) = clock()?;
                let last = recall(self.name);
                (last.is_none_or(|l| unix < l || unix - l >= period.as_secs())).then(|| self.note(unix))
            }
            Trigger::Daily(at) => {
                let (unix, midnight) = clock()?;
                let today = midnight + u64::from(*at) * 60;
                (unix >= today && recall(self.name).is_none_or(|l| l < today)).then(|| self.note(unix))
            }
        }
    }

    /// Remembers a timed run across restarts. Noted before it, so that one that
    /// fails is not retried (and paid for) again and again.
    fn note(&self, unix: u64) -> String {
        let written = stamp(self.name).and_then(|file| {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            Ok(std::fs::write(file, unix.to_string())?)
        });
        if let Err(e) = written {
            eprintln!("shades-forge: {}: cannot note the run: {e}", self.name);
        }
        String::new()
    }
}

fn stamp(name: &str) -> Result<std::path::PathBuf> {
    Ok(base("XDG_STATE_HOME", ".local/state")?.join("shades/forge").join(name))
}

fn recall(name: &str) -> Option<u64> {
    std::fs::read_to_string(stamp(name).ok()?).ok()?.trim().parse().ok()
}

/// Seconds since 1970 now, and at the last local midnight.
fn clock() -> Option<(u64, u64)> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    // SAFETY: both only read and write the struct they are given, which may start zeroed.
    let midnight = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&(now as libc::time_t), &mut tm);
        (tm.tm_hour, tm.tm_min, tm.tm_sec) = (0, 0, 0);
        tm.tm_isdst = -1; // it may have changed since midnight
        libc::mktime(&mut tm)
    };
    Some((now, u64::try_from(midnight).ok()?))
}

/// Sends each line `command` prints, starting it again whenever it ends.
fn follow(index: usize, command: &Command, send: &Sender<(usize, String)>) {
    let mut last = String::new();
    loop {
        let mut p = process::program(command);
        p.stdin(Stdio::null()).stdout(Stdio::piped());
        match Group::spawn(&mut p) {
            Ok(mut group) => {
                let Some(out) = group.0.stdout.take() else { return };
                for line in BufReader::new(out).split(b'\n').map_while(std::result::Result::ok) {
                    let line = String::from_utf8_lossy(&line).trim().chars().take(2000).collect::<String>();
                    // Players repeat themselves on pause and seek.
                    if line.is_empty() || line == last {
                        continue;
                    }
                    last.clone_from(&line);
                    if send.send((index, line)).is_err() {
                        return;
                    }
                }
            }
            Err(e) => eprintln!("shades-forge: cannot run {}: {e}", command[0]),
        }
        std::thread::sleep(RESTART);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_settle_and_are_spaced_out() {
        let trigger = Trigger::Lines {
            command: vec!["x".into()],
            settle: Duration::from_secs(20),
            at_most_every: Duration::from_secs(600),
        };
        let mut w = Watch { name: "a", trigger: &trigger, pending: None, last: None };
        let now = Instant::now();
        let at = |s| now + Duration::from_secs(s);
        assert_eq!(w.fire(at(0)), None);
        w.pending = Some(("one".into(), at(0)));
        assert_eq!(w.fire(at(10)), None);
        w.pending = Some(("two".into(), at(15))); // skipped ahead
        assert_eq!(w.fire(at(30)), None);
        assert_eq!(w.fire(at(35)), Some("two".into()));
        w.last = Some(at(35));
        w.pending = Some(("three".into(), at(100)));
        assert_eq!(w.fire(at(300)), None);
        assert_eq!(w.fire(at(635)), Some("three".into()));
    }

    #[test]
    fn midnight_is_today() {
        let (now, midnight) = clock().unwrap();
        assert!(midnight <= now && now - midnight < 25 * 3600);
    }
}
