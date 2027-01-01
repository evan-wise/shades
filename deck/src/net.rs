//! Fetching, with curl, which every system has and which keeps TLS and proxies
//! out of this program. Blocking: call it from `gio::spawn_blocking`.

use std::process::{Command, Stdio};

/// Whether this is a web address, and so safe to hand to curl or a browser.
pub fn is_web(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && !url.chars().any(|c| c.is_control() || c == ' ')
}

pub fn get(url: &str) -> Result<Vec<u8>, String> {
    if !is_web(url) {
        return Err("not a web address".into());
    }
    let out = Command::new("curl")
        .args(["--silent", "--show-error", "--fail", "--location", "--max-time", "15", "--max-filesize", "4M"])
        .args(["--proto", "=http,https", "--globoff", "--user-agent", "shades-deck", "--url", url])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("curl: ").to_string())
    }
}

/// Opens a page in the browser.
pub fn browse(url: &str) {
    if !is_web(url) {
        return;
    }
    match Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("shades-deck: cannot run xdg-open: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses() {
        assert!(is_web("https://a.b/c?d"));
        for bad in ["file:///etc/passwd", "--output", "javascript:alert(1)", "https://a b", ""] {
            assert!(!is_web(bad), "{bad}");
        }
    }
}
