//! The deck's own socket, `$XDG_RUNTIME_DIR/shades-deck.sock`. A client writes one
//! message and hangs up: `toggle`, `open`, `close`, or `clip` and a line break
//! followed by new clipboard text.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

use gtk4::glib;

use crate::Result;

/// Longest clipboard text kept. Larger copies are left out of the history.
pub const CLIP_MAX: usize = 256 * 1024;

pub enum Message {
    Toggle,
    Open,
    Close,
    Clip(String),
}

fn parse(bytes: Vec<u8>) -> Option<Message> {
    match bytes.as_slice() {
        b"toggle" => Some(Message::Toggle),
        b"open" => Some(Message::Open),
        b"close" => Some(Message::Close),
        _ => Some(Message::Clip(String::from_utf8(bytes.strip_prefix(b"clip\n")?.to_vec()).ok()?)),
    }
}

fn path() -> Result<PathBuf> {
    Ok(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?).join("shades-deck.sock"))
}

pub fn send(message: &[u8]) -> Result<()> {
    let mut stream = UnixStream::connect(path()?)?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    Ok(stream.write_all(message)?)
}

pub fn listen() -> Result<UnixListener> {
    let path = path()?;
    if UnixStream::connect(&path).is_ok() {
        return Err("already running".into());
    }
    let _ = std::fs::remove_file(&path); // left by a crash
    let listener = UnixListener::bind(&path).map_err(|e| format!("cannot listen on {}: {e}", path.display()))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

pub fn remove() {
    if let Ok(path) = path() {
        let _ = std::fs::remove_file(path);
    }
}

/// Calls `act` on the main loop for each message that arrives.
pub fn serve(listener: UnixListener, act: impl Fn(Message) + 'static) {
    glib_unix::unix_fd_add_local(listener.as_raw_fd(), glib::IOCondition::IN, move |_, _| {
        while let Ok((stream, _)) = listener.accept() {
            if let Some(message) = read(stream) {
                act(message);
            }
        }
        glib::ControlFlow::Continue
    });
}

fn read(stream: UnixStream) -> Option<Message> {
    stream.set_nonblocking(false).ok()?;
    // Clients send at once; one that doesn't must not hold up the screen.
    stream.set_read_timeout(Some(Duration::from_millis(100))).ok()?;
    let mut bytes = Vec::new();
    stream.take(CLIP_MAX as u64 + 6).read_to_end(&mut bytes).ok()?;
    parse(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_messages() {
        assert!(matches!(parse(b"toggle".to_vec()), Some(Message::Toggle)));
        assert!(matches!(parse(b"clip\na\nb".to_vec()), Some(Message::Clip(t)) if t == "a\nb"));
        assert!(parse(b"clip\n\xff".to_vec()).is_none());
        assert!(parse(b"rm".to_vec()).is_none());
    }
}
