//! The recipe file. What is read from it is checked once, here: a `Recipe` has
//! a harness that exists and a trigger that makes sense.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::Result;

/// A program and its arguments. `~/` at the start of a word is the home folder.
pub type Command = Vec<String>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    /// Colors to test shaders with, as `shades --palette` takes.
    palette: Option<PathBuf>,
    #[serde(default)]
    harness: BTreeMap<String, Command>,
    #[serde(default)]
    recipe: BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    daily: Option<String>,
    every: Option<String>,
    watch: Option<Command>,
    settle: Option<String>,
    at_most_every: Option<String>,
    harness: String,
    prompt: String,
    #[serde(default)]
    context: Vec<Command>,
    #[serde(default = "yes")]
    show: bool,
    then: Option<Command>,
    attempts: Option<u32>,
    timeout: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trigger {
    /// Only by `run`.
    Manual,
    /// At this many minutes past local midnight, or as soon after as the
    /// computer is awake.
    Daily(u32),
    Every(Duration),
    /// On each line a command prints, once no other has come for `settle`.
    Lines { command: Command, settle: Duration, at_most_every: Duration },
}

impl fmt::Display for Trigger {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Trigger::Manual => write!(f, "by hand"),
            Trigger::Daily(at) => write!(f, "daily at {:02}:{:02}", at / 60, at % 60),
            Trigger::Every(d) => write!(f, "every {} min", d.as_secs() / 60),
            Trigger::Lines { command, .. } => write!(f, "on lines from {}", command[0]),
        }
    }
}

pub struct Recipe {
    pub name: String,
    pub trigger: Trigger,
    pub harness_name: String,
    pub harness: Command,
    pub prompt: String,
    pub context: Vec<Command>,
    pub show: bool,
    pub then: Option<Command>,
    pub attempts: u32,
    pub timeout: Duration,
    pub palette: Option<PathBuf>,
}

pub struct Book {
    pub recipes: BTreeMap<String, Recipe>,
}

pub fn home() -> Result<PathBuf> {
    Ok(PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?))
}

/// An XDG base directory: `$variable`, or `fallback` under the home folder.
pub fn base(variable: &str, fallback: &str) -> Result<PathBuf> {
    match std::env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(dir) => Ok(dir),
        None => Ok(home()?.join(fallback)),
    }
}

pub fn default_file() -> Result<PathBuf> {
    Ok(base("XDG_CONFIG_HOME", ".config")?.join("shades/forge.toml"))
}

pub fn expand(word: &str) -> String {
    match (word.strip_prefix("~/"), home()) {
        (Some(rest), Ok(home)) => home.join(rest).to_string_lossy().into_owned(),
        _ => word.to_string(),
    }
}

/// A name that is safe as a file name and as a word on the control socket.
pub fn is_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Book {
    pub fn read(file: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        Self::parse(&text).map_err(|e| format!("{}: {e}", file.display()).into())
    }

    fn parse(text: &str) -> Result<Self> {
        let file: File = toml::from_str(text)?;
        let palette = file.palette.map(|p| PathBuf::from(expand(&p.to_string_lossy())));
        let mut recipes = BTreeMap::new();
        for (name, entry) in file.recipe {
            let recipe = check(&name, entry, &file.harness, palette.clone()).map_err(|e| format!("recipe {name}: {e}"))?;
            recipes.insert(name, recipe);
        }
        Ok(Book { recipes })
    }

    pub fn get(&self, name: &str) -> Result<&Recipe> {
        self.recipes.get(name).ok_or_else(|| format!("no recipe {name}").into())
    }
}

fn check(name: &str, e: Entry, harnesses: &BTreeMap<String, Command>, palette: Option<PathBuf>) -> Result<Recipe> {
    if !is_name(name) {
        return Err("names are letters, digits, - and _".into());
    }
    let harness = harnesses.get(&e.harness).ok_or_else(|| format!("no harness {}", e.harness))?;
    let commands = e.context.iter().chain(&e.then).chain(&e.watch).chain([harness]);
    if commands.into_iter().any(Vec::is_empty) {
        return Err("a command is empty".into());
    }
    let time = |t: &Option<String>, default: u64| match t {
        Some(t) => duration(t).ok_or_else(|| format!("bad duration {t:?}: use 30s, 5m or 2h")),
        None => Ok(Duration::from_secs(default)),
    };
    let (settle, at_most_every) = (time(&e.settle, 20)?, time(&e.at_most_every, 600)?);
    let trigger = match (e.daily, e.every, e.watch) {
        (None, None, None) => Trigger::Manual,
        (Some(at), None, None) => Trigger::Daily(clock(&at).ok_or_else(|| format!("bad time {at:?}: use HH:MM"))?),
        (None, every @ Some(_), None) => Trigger::Every(time(&every, 0)?.max(Duration::from_secs(60))),
        (None, None, Some(command)) => Trigger::Lines { command, settle, at_most_every },
        _ => return Err("only one of daily, every and watch".into()),
    };
    if !matches!(trigger, Trigger::Lines { .. }) && (e.settle.is_some() || e.at_most_every.is_some()) {
        return Err("settle and at_most_every go with watch".into());
    }
    Ok(Recipe {
        name: name.to_string(),
        trigger,
        harness_name: e.harness,
        harness: harness.clone(),
        prompt: e.prompt,
        context: e.context,
        show: e.show,
        then: e.then,
        attempts: e.attempts.unwrap_or(3).clamp(1, 10),
        timeout: time(&e.timeout, 600)?,
        palette,
    })
}

/// "30s", "5m" or "2h".
fn duration(text: &str) -> Option<Duration> {
    let unit = match text.chars().last()? {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        _ => return None,
    };
    let n: u64 = text[..text.len() - 1].trim().parse().ok().filter(|&n| n > 0)?;
    n.checked_mul(unit).filter(|&s| s <= 7 * 86_400).map(Duration::from_secs)
}

/// "HH:MM" as minutes past midnight.
fn clock(text: &str) -> Option<u32> {
    let (h, m) = text.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "[harness]\nx = ['cat']\n[recipe.a]\nharness = 'x'\nprompt = 'p'\n";

    fn trigger(line: &str) -> Result<Trigger> {
        Ok(Book::parse(&format!("{BASE}{line}\n"))?.recipes.remove("a").unwrap().trigger)
    }

    #[test]
    fn reads_triggers() {
        assert_eq!(trigger("").unwrap(), Trigger::Manual);
        assert_eq!(trigger("daily = '07:30'").unwrap(), Trigger::Daily(450));
        assert_eq!(trigger("every = '2h'").unwrap(), Trigger::Every(Duration::from_secs(7200)));
        assert!(matches!(trigger("watch = ['playerctl']").unwrap(), Trigger::Lines { .. }));
    }

    #[test]
    fn rejects_what_makes_no_sense() {
        for bad in ["daily = '25:00'", "every = '5'", "every = '-5m'", "every = ''", "daily = '07:00'\nevery = '1h'",
                    "settle = '5s'", "watch = []", "colour = 1", "every = '9999999999999h'"] {
            assert!(trigger(bad).is_err(), "{bad}");
        }
        assert!(Book::parse("[recipe.a]\nharness = 'x'\nprompt = 'p'\n").is_err());
        assert!(Book::parse("[harness]\nx = ['cat']\n[recipe.'../a']\nharness = 'x'\nprompt = 'p'\n").is_err());
    }

    #[test]
    fn the_example_is_valid() {
        let book = Book::parse(include_str!("../forge.example.toml")).unwrap();
        assert!(book.recipes.contains_key("today") && book.recipes.contains_key("listening"));
    }
}
