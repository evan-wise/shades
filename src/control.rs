//! The control socket, `$XDG_RUNTIME_DIR/shades.sock`, used by `shades-menu`.
//!
//! One request per connection, a single line:
//!
//!     status                    what is showing, and every shader
//!     show NAME                 switch to a shader
//!     hold on|off|toggle        stay on the current shader, or resume cycling
//!
//! The reply is the status after the request, or a line starting with `error`.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, PartialEq)]
pub enum Request<'a> {
    Status,
    Show(&'a str),
    /// None toggles.
    Hold(Option<bool>),
}

pub fn parse(line: &str) -> Option<Request<'_>> {
    let line = line.trim();
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    match (verb, rest) {
        ("status", "") => Some(Request::Status),
        ("show", name) if !name.is_empty() => Some(Request::Show(name)),
        ("hold", "on") => Some(Request::Hold(Some(true))),
        ("hold", "off") => Some(Request::Hold(Some(false))),
        ("hold", "toggle") => Some(Request::Hold(None)),
        _ => None,
    }
}

pub struct Control {
    listener: Option<UnixListener>,
}

impl Control {
    /// Without a socket the wallpaper still works, so failure is only logged.
    pub fn open() -> Self {
        let listener = std::env::var_os("XDG_RUNTIME_DIR").and_then(|dir| {
            let path = PathBuf::from(dir).join("shades.sock");
            let _ = std::fs::remove_file(&path); // left over from the last run
            UnixListener::bind(&path)
                .and_then(|l| l.set_nonblocking(true).map(|()| l))
                .map_err(|e| eprintln!("shades: cannot listen on {}: {e}", path.display()))
                .ok()
        });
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

/// Reads a client's request and answers it. A slow or vanished client is
/// given up on, so that it cannot stall the animation.
pub fn serve(stream: UnixStream, answer: impl FnOnce(Option<Request>) -> String) {
    let limit = Some(Duration::from_millis(50));
    if stream.set_read_timeout(limit).and(stream.set_write_timeout(limit)).is_err() {
        return;
    }
    let mut line = String::new();
    if BufReader::new((&stream).take(512)).read_line(&mut line).is_ok() {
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
        assert_eq!(parse("hold toggle"), Some(Request::Hold(None)));
        assert_eq!(parse("show"), None);
        assert_eq!(parse("hold maybe"), None);
    }

    #[test]
    fn answers_over_the_socket() {
        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(b"hold on\n").unwrap();
        serve(server, |r| format!("{r:?}"));
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert_eq!(reply, "Some(Hold(Some(true)))");
    }
}
