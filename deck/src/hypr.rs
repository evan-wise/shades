//! Hyprland over its request socket: which windows there are, and acting on one.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;

use crate::Result;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    pub address: String,
    pub class: String,
    pub title: String,
    pub workspace: Workspace,
    pub mapped: bool,
    /// The same as ext-foreign-toplevel-list's identifier. Since 0.53.
    #[serde(default)]
    pub stable_id: String,
    /// 0 is the focused window, 1 the one before it, and so on.
    #[serde(rename = "focusHistoryID", default)]
    pub recency: i32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Workspace {
    /// Missing for special workspaces.
    #[serde(default)]
    id: Option<i64>,
    pub name: String,
}

impl Workspace {
    /// Ordinary workspaces by number, then named and special ones.
    fn order(&self) -> (bool, i64, &str) {
        let number = self.id.filter(|&i| i > 0);
        (number.is_none(), number.unwrap_or(0), &self.name)
    }

    /// Its name, after the word when that is only a number.
    pub fn heading(&self) -> String {
        let name = self.name.strip_prefix("special:").unwrap_or(&self.name);
        let number = name.bytes().all(|b| b.is_ascii_digit());
        if number { format!("workspace {name}") } else { name.into() }
    }
}

fn request(text: &str) -> Result<String> {
    let missing = "Hyprland is not running";
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or(missing)?;
    let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").ok_or(missing)?;
    let mut stream = UnixStream::connect(PathBuf::from(runtime).join("hypr").join(instance).join(".socket.sock"))?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.write_all(text.as_bytes())?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    Ok(reply)
}

/// Windows grouped by workspace, each group with the latest used first.
pub fn clients() -> Result<Vec<(Workspace, Vec<Client>)>> {
    Ok(group(serde_json::from_str(&request("j/clients")?)?))
}

fn group(mut clients: Vec<Client>) -> Vec<(Workspace, Vec<Client>)> {
    clients.retain(|c| c.mapped);
    clients.sort_by(|a, b| a.workspace.order().cmp(&b.workspace.order()).then(a.recency.cmp(&b.recency)));
    let mut groups: Vec<(Workspace, Vec<Client>)> = Vec::new();
    for client in clients {
        match groups.last_mut() {
            Some((workspace, group)) if *workspace == client.workspace => group.push(client),
            _ => groups.push((client.workspace.clone(), vec![client])),
        }
    }
    groups
}

/// A window as both of Hyprland's config languages name it. Addresses are hex, but
/// what goes into a command is checked all the same.
fn selector(client: &Client) -> Option<String> {
    let hex = client.address.strip_prefix("0x")?;
    hex.bytes().all(|b| b.is_ascii_hexdigit()).then(|| format!("address:0x{hex}"))
}

/// Dispatches in the Lua form, and in the older one if that is refused.
fn dispatch(client: &Client, lua: &str, plain: &str) {
    let Some(window) = selector(client) else { return };
    let lua = request(&format!("/dispatch {}", lua.replace('$', &window)));
    if lua.is_ok_and(|reply| reply.trim() == "ok") {
        return;
    }
    match request(&format!("/dispatch {plain} {window}")) {
        Ok(reply) if reply.trim() == "ok" => {}
        Ok(reply) => eprintln!("shades-deck: Hyprland: {}", reply.trim()),
        Err(e) => eprintln!("shades-deck: Hyprland: {e}"),
    }
}

pub fn focus(client: &Client) {
    dispatch(client, "hl.dsp.focus({ window = '$' })", "focuswindow");
}

/// Asks a window to close, as its own close button would.
pub fn close(client: &Client) {
    dispatch(client, "hl.dsp.window.close({ window = '$' })", "closewindow");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_workspace_with_the_latest_first() {
        let json = r#"[
            {"address":"0x1","mapped":true,"class":"a","title":"","workspace":{"type":"special","name":"special:magic"},"focusHistoryID":1},
            {"address":"0x2","mapped":true,"class":"b","title":"","workspace":{"id":10,"name":"10"},"focusHistoryID":3},
            {"address":"0x3","mapped":true,"class":"c","title":"","workspace":{"id":2,"name":"2"},"focusHistoryID":2},
            {"address":"0x4","mapped":true,"class":"d","title":"","workspace":{"id":2,"name":"2"},"focusHistoryID":0},
            {"address":"0x5","mapped":false,"class":"e","title":"","workspace":{"id":1,"name":"1"}}]"#;
        let groups = group(serde_json::from_str(json).unwrap());
        let seen: Vec<(String, Vec<&str>)> =
            groups.iter().map(|(w, c)| (w.heading(), c.iter().map(|c| c.class.as_str()).collect())).collect();
        assert_eq!(seen, [("workspace 2".into(), vec!["d", "c"]), ("workspace 10".into(), vec!["b"]), ("magic".into(), vec!["a"])]);
    }

    #[test]
    fn only_an_address_reaches_a_command() {
        let mut c: Client = serde_json::from_str(
            r#"{"address":"0xab","mapped":true,"class":"","title":"","workspace":{"name":"1"}}"#).unwrap();
        assert_eq!(selector(&c).as_deref(), Some("address:0xab"));
        c.address = "0x1' }) os.exit(".into();
        assert_eq!(selector(&c), None);
    }
}
