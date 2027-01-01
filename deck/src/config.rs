//! `~/.config/shades/deck.toml`. Every setting has a default, so the file can be
//! missing or hold only what differs.

use std::path::PathBuf;

use serde::Deserialize;

use crate::Result;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Windows,
    Clipboard,
    News,
    Clock,
    Settings,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    /// Its share of the screen's width.
    #[serde(default = "one")]
    pub width: i32,
    pub cards: Vec<Kind>,
}

fn one() -> i32 {
    1
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feed {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Units {
    Metric,
    Imperial,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// A file of `@define-color` lines that recolors the deck.
    pub colors: PathBuf,
    pub columns: Vec<Column>,
    pub feeds: Vec<Feed>,
    /// Headlines shown from each feed.
    pub headlines: usize,
    /// "lat,lon" for the weather; else where `shades` takes the sun to be, which
    /// is the time zone's main city unless $SHADES_LOCATION says otherwise.
    pub place: Option<String>,
    pub place_name: Option<String>,
    pub weather: bool,
    pub units: Option<Units>,
    pub clock_24h: bool,
    /// Clipboard texts remembered, in memory only; 0 for just the current one.
    pub clips: usize,
}

impl Default for Config {
    fn default() -> Self {
        // Neither agency has a public feed any more, so these are Google News's
        // listings of their sites.
        let google = |site: &str| {
            format!("https://news.google.com/rss/search?q=when:24h+site:{site}&hl=en-US&gl=US&ceid=US:en")
        };
        Config {
            colors: "~/.config/theme/generated/waybar.css".into(),
            columns: vec![
                Column { width: 5, cards: vec![Kind::Windows, Kind::Clipboard] },
                Column { width: 3, cards: vec![Kind::Clock, Kind::News, Kind::Settings] },
            ],
            feeds: vec![
                Feed { name: "Reuters".into(), url: google("reuters.com") },
                // Only the articles; its section pages are listed too.
                Feed { name: "AP News".into(), url: google("apnews.com/article") },
            ],
            headlines: 8,
            place: None,
            place_name: None,
            weather: true,
            units: None,
            clock_24h: true,
            clips: 30,
        }
    }
}

pub fn folder() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".config"))
        .join("shades")
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

pub fn expand(path: &std::path::Path) -> PathBuf {
    path.strip_prefix("~").map_or_else(|_| path.to_path_buf(), |rest| home().join(rest))
}

impl Config {
    pub fn read() -> Result<Self> {
        let file = folder().join("deck.toml");
        match std::fs::read_to_string(&file) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", file.display()).into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("cannot read {}: {e}", file.display()).into()),
        }
    }

    fn parse(text: &str) -> Result<Self> {
        let config: Config = toml::from_str(text)?;
        if config.columns.is_empty() || config.columns.iter().any(|c| !(1..=20).contains(&c.width)) {
            return Err("columns need widths from 1 to 20".into());
        }
        if let Some(feed) = config.feeds.iter().find(|f| !crate::net::is_web(&f.url)) {
            return Err(format!("feed {}: only http and https", feed.name).into());
        }
        if config.place.as_deref().is_some_and(|p| parse_place(p).is_none()) {
            return Err("place should be \"lat,lon\"".into());
        }
        Ok(config)
    }

    pub fn place(&self) -> Option<(f64, f64)> {
        self.place.as_deref().and_then(parse_place)
    }
}

pub fn parse_place(text: &str) -> Option<(f64, f64)> {
    let (lat, lon) = text.split_once([',', ' '])?;
    let (lat, lon): (f64, f64) = (lat.trim().parse().ok()?, lon.trim().parse().ok()?);
    (lat.abs() <= 90.0 && lon.abs() <= 180.0).then_some((lat, lon))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_missing_has_a_default() {
        let c = Config::parse("headlines = 3\n").unwrap();
        assert_eq!((c.headlines, c.feeds.len()), (3, 2));
        assert!(Config::parse("").unwrap().weather);
    }

    #[test]
    fn rejects_mistakes() {
        for bad in ["colour = 1", "place = 'here'", "columns = []", "[[feeds]]\nname = 'x'\nurl = 'file:///etc/passwd'",
                    "[[columns]]\ncards = ['stocks']"] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_example_is_valid() {
        Config::parse(include_str!("../deck.example.toml")).unwrap();
    }
}
