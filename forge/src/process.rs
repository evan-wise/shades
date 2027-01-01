//! Running other programs, with a limit on their time and output.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use nix::sys::signal::{killpg, Signal};
use nix::unistd::Pid;

use crate::recipe::expand;
use crate::Result;

/// Most of a program's output that is kept.
const OUTPUT_MAX: u64 = 4 << 20;

pub struct Output {
    pub ok: bool,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// A program to run, by its words. `~/` is expanded.
pub fn program(words: &[String]) -> Process {
    let mut p = Process::new(expand(&words[0]));
    p.args(words[1..].iter().map(|w| expand(w)));
    p
}

/// Ends the whole group when dropped, so that nothing a program started is
/// left running after it.
pub struct Group(pub Child);

impl Group {
    pub fn spawn(p: &mut Process) -> std::io::Result<Self> {
        p.process_group(0).spawn().map(Group)
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // The child has not been reaped by anyone else, so its id is still its own
        // unless `wait` succeeded; then only its orphans can be in the group.
        let _ = killpg(Pid::from_raw(self.0.id() as i32), Signal::SIGKILL);
        let _ = self.0.wait();
    }
}

/// Runs `p` with `input` on its stdin, for `limit` at most.
pub fn run(p: &mut Process, input: &str, dir: Option<&Path>, limit: Duration) -> Result<Output> {
    let name = p.get_program().to_string_lossy().into_owned();
    if let Some(dir) = dir {
        p.current_dir(dir);
    }
    let end = Instant::now() + limit;
    p.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut group = Group::spawn(p).map_err(|e| format!("cannot run {name}: {e}"))?;
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (group.0.stdin.take(), group.0.stdout.take(), group.0.stderr.take())
    else {
        return Err("no pipes".into());
    };
    // Each pipe has its own thread, since a program may fill one while we wait on
    // another. They end when the pipes close, at the latest with the group.
    let input = input.to_string();
    std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let (send, results) = mpsc::channel();
    let sender = send.clone();
    std::thread::spawn(move || sender.send((true, slurp(stdout))));
    std::thread::spawn(move || send.send((false, slurp(stderr))));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    for _ in 0..2 {
        let left = end.saturating_duration_since(Instant::now());
        match results.recv_timeout(left) {
            Ok((true, bytes)) => out = bytes,
            Ok((false, bytes)) => err = bytes,
            Err(_) => return Err(format!("{name} took longer than {} s", limit.as_secs()).into()),
        }
    }
    // Closed pipes nearly always mean it has ended, but not for certain.
    let status = loop {
        if let Some(status) = group.0.try_wait()? {
            break status;
        }
        if Instant::now() >= end {
            return Err(format!("{name} took longer than {} s", limit.as_secs()).into());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    Ok(Output { ok: status.success(), stdout: out, stderr: String::from_utf8_lossy(&err).into_owned() })
}

/// The start of a stream. The rest is read too, or its writer would stop.
fn slurp(mut stream: impl Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    let _ = stream.by_ref().take(OUTPUT_MAX).read_to_end(&mut bytes);
    let _ = std::io::copy(&mut stream, &mut std::io::sink());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str, input: &str, ms: u64) -> Result<Output> {
        run(Process::new("sh").args(["-c", script]), input, None, Duration::from_millis(ms))
    }

    #[test]
    fn passes_input_and_output_larger_than_a_pipe() {
        let input = "x".repeat(300_000);
        let out = sh("cat; echo no >&2; exit 3", &input, 5000).unwrap();
        assert!(!out.ok);
        assert_eq!((out.stdout.len(), out.stderr.trim()), (300_000, "no"));
    }

    #[test]
    fn stops_a_program_and_its_children_at_the_limit() {
        let start = Instant::now();
        assert!(sh("sleep 30 & sleep 30", "", 200).is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
