//! The control socket, `$XDG_RUNTIME_DIR/shades.sock`, used by `shades-menu`.
//!
//! One request per connection, a single line:
//!
//!     status                    what is showing, and every shader
//!     show NAME                 switch to a shader
//!     hold on|off|toggle        stay on the current shader, or resume cycling
//!     load PATH                 add a shader file, or replace the one of its name
//!     pause on|off|toggle       stop the animation, or resume it
//!     rest SECONDS              stand still at once, for that long at most; 0 ends it.
//!                               For something that covers the wallpaper: apart from
//!                               `pause`, and over by itself if the asker dies
//!     night on|off|toggle       warmer colors after dark
//!     red on|off|toggle         a red screen, which keeps eyes adapted to the dark
//!
//! The reply is the status after the request, or a line starting with `error`.

use nix::errno::Errno;
use nix::sys::socket::{connect, socket, AddressFamily, SockFlag, SockType, UnixAddr};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Longest request: a verb and a path (PATH_MAX).
const REQUEST_MAX: u64 = 4096 + 16;

/// Longest rest, in seconds. Who wants more asks again.
const REST_MAX: u64 = 60;

#[derive(Debug, PartialEq)]
pub enum Request<'a> {
    Status,
    Show(&'a str),
    Load(&'a Path),
    Hold(Switch),
    Pause(Switch),
    Rest(Duration),
    Night(Switch),
    Red(Switch),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Switch {
    On,
    Off,
    Toggle,
}

impl Switch {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "on" => Some(Switch::On),
            "off" => Some(Switch::Off),
            "toggle" => Some(Switch::Toggle),
            _ => None,
        }
    }

    /// The new state of something that is `on` now.
    pub fn apply(self, on: bool) -> bool {
        match self {
            Switch::On => true,
            Switch::Off => false,
            Switch::Toggle => !on,
        }
    }
}

pub fn parse(line: &str) -> Option<Request<'_>> {
    let line = line.trim();
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    match (verb, rest) {
        ("status", "") => Some(Request::Status),
        ("show", name) if !name.is_empty() => Some(Request::Show(name)),
        // The daemon's working directory means nothing to its clients.
        ("load", path) if path.starts_with('/') => Some(Request::Load(Path::new(path))),
        ("hold", word) => Switch::parse(word).map(Request::Hold),
        ("pause", word) => Switch::parse(word).map(Request::Pause),
        ("rest", seconds) => {
            seconds.parse().ok().filter(|s| *s <= REST_MAX).map(|s| Request::Rest(Duration::from_secs(s)))
        }
        ("night", word) => Switch::parse(word).map(Request::Night),
        ("red", word) => Switch::parse(word).map(Request::Red),
        _ => None,
    }
}

pub struct Control {
    listener: Option<UnixListener>,
}

impl Control {
    /// Without a socket the wallpaper still works, so failure is only logged.
    pub fn open() -> Self {
        let listener = std::env::var_os("XDG_RUNTIME_DIR")
            .and_then(|dir| listen(&PathBuf::from(dir).join("shades.sock")));
        Control { listener }
    }

    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        self.listener.as_ref().map(|l| l.as_fd())
    }

    /// The next waiting client, if any.
    pub fn accept(&self) -> Option<UnixStream> {
        Some(self.listener.as_ref()?.accept().ok()?.0)
    }
}

/// Whether something is listening at `path`. Never blocks: a listener too busy
/// to accept answers EAGAIN, and counts as live.
fn is_live(path: &Path) -> bool {
    let flags = SockFlag::SOCK_NONBLOCK | SockFlag::SOCK_CLOEXEC;
    let Ok(fd) = socket(AddressFamily::Unix, SockType::Stream, flags, None) else { return false };
    let Ok(addr) = UnixAddr::new(path) else { return false };
    matches!(connect(fd.as_raw_fd(), &addr), Ok(()) | Err(Errno::EAGAIN))
}

/// Binds the socket, replacing one left over from a dead instance. A socket
/// that still answers belongs to a running instance and is left alone.
fn listen(path: &Path) -> Option<UnixListener> {
    if is_live(path) {
        eprintln!("shades: another instance is listening on {}", path.display());
        return None;
    }
    let _ = std::fs::remove_file(path);
    UnixListener::bind(path)
        .and_then(|l| l.set_nonblocking(true).map(|()| l))
        .map_err(|e| eprintln!("shades: cannot listen on {}: {e}", path.display()))
        .ok()
}

/// Reads a client's request and answers it. A slow or vanished client is
/// given up on, so that it cannot stall the animation.
pub fn serve(stream: UnixStream, answer: impl FnOnce(Option<Request>) -> String) {
    let limit = Some(Duration::from_millis(50));
    if stream.set_read_timeout(limit).and(stream.set_write_timeout(limit)).is_err() {
        return;
    }
    let mut line = String::new();
    if BufReader::new((&stream).take(REQUEST_MAX)).read_line(&mut line).is_ok() {
        let _ = (&stream).write_all(answer(parse(&line)).as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_requests() {
        assert_eq!(parse("status\n"), Some(Request::Status));
        assert_eq!(parse("show stars"), Some(Request::Show("stars")));
        assert_eq!(parse("hold toggle"), Some(Request::Hold(Switch::Toggle)));
        assert_eq!(parse("night off"), Some(Request::Night(Switch::Off)));
        assert_eq!(parse("red on"), Some(Request::Red(Switch::On)));
        assert_eq!(parse("pause toggle"), Some(Request::Pause(Switch::Toggle)));
        assert_eq!(parse("load /a b/c.frag"), Some(Request::Load(Path::new("/a b/c.frag"))));
        assert_eq!(parse("load c.frag"), None);
        assert_eq!(parse("rest 12"), Some(Request::Rest(Duration::from_secs(12))));
        assert_eq!(parse("rest 3600"), None);
        assert_eq!(parse("rest -1"), None);
        assert_eq!(parse("night"), None);
        assert_eq!(parse("show"), None);
        assert_eq!(parse("hold maybe"), None);
    }

    #[test]
    fn leaves_a_live_socket_alone() {
        let path = std::env::temp_dir().join(format!("shades-test-{}.sock", std::process::id()));
        let first = listen(&path).unwrap();
        assert!(listen(&path).is_none());
        drop(first); // the file stays behind, as after a crash
        assert!(listen(&path).is_some());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_full_backlog_counts_as_live_without_blocking() {
        use nix::sys::socket::{bind, listen as nix_listen, Backlog};
        let path = std::env::temp_dir().join(format!("shades-busy-{}.sock", std::process::id()));
        let server = socket(AddressFamily::Unix, SockType::Stream, SockFlag::empty(), None).unwrap();
        bind(server.as_raw_fd(), &UnixAddr::new(&path).unwrap()).unwrap();
        nix_listen(&server, Backlog::new(0).unwrap()).unwrap();
        let _waiting = UnixStream::connect(&path).unwrap(); // fills the backlog
        assert!(is_live(&path));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn answers_over_the_socket() {
        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(b"hold on\n").unwrap();
        serve(server, |r| format!("{r:?}"));
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert_eq!(reply, "Some(Hold(On))");
    }
}
