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
    Shades,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// Its share of the screen's height.
    #[serde(default = "one")]
    pub height: i32,
    pub cards: Vec<Kind>,
    /// Each card's share of the width. All the same if left out.
    #[serde(default)]
    pub widths: Vec<i32>,
}

impl Row {
    pub fn sized(&self) -> impl Iterator<Item = (Kind, i32)> + '_ {
        self.cards.iter().enumerate().map(|(i, &card)| (card, self.widths.get(i).copied().unwrap_or(1)))
    }

    fn valid(&self) -> bool {
        let sizes = 1..=20;
        sizes.contains(&self.height)
            && self.widths.iter().all(|w| sizes.contains(w))
            && !self.cards.is_empty()
            && (self.widths.is_empty() || self.widths.len() == self.cards.len())
    }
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
    pub rows: Vec<Row>,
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
        // Neither agency has a public feed any more, so these are Bing's listings
        // of their sites, which have summaries and pictures.
        let bing = |site: &str| format!("https://www.bing.com/news/search?q=site%3A{site}&format=rss");
        Config {
            colors: "~/.config/theme/generated/waybar.css".into(),
            rows: vec![
                Row { height: 1, cards: vec![Kind::Clock, Kind::Shades], widths: vec![] },
                Row { height: 2, cards: vec![Kind::Windows], widths: vec![] },
                Row { height: 1, cards: vec![Kind::Clipboard, Kind::News], widths: vec![1, 2] },
            ],
            feeds: vec![
                Feed { name: "Reuters".into(), url: bing("reuters.com") },
                Feed { name: "AP News".into(), url: bing("apnews.com") },
            ],
            headlines: 12,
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
        if config.rows.is_empty() || !config.rows.iter().all(Row::valid) {
            return Err("rows need cards, a height from 1 to 20, and as many widths as cards or none".into());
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
        for bad in ["colour = 1", "place = 'here'", "rows = []", "[[feeds]]\nname = 'x'\nurl = 'file:///etc/passwd'",
                    "[[rows]]\ncards = ['stocks']", "[[rows]]\ncards = ['news']\nwidths = [1, 2]", "[[rows]]\nheight = 0\ncards = ['news']"] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_example_is_valid() {
        Config::parse(include_str!("../deck.example.toml")).unwrap();
    }
}
