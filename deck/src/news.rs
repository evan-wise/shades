//! Headlines from RSS and Atom feeds.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gtk4::prelude::*;
use gtk4::{gio, glib};
use quick_xml::events::Event;

use crate::config::Feed;
use crate::card::{empty, label, marked, section, After, Card, Frame, Item, Items};
use crate::net;
use crate::query::Query;

/// How old headlines may be before opening the deck fetches new ones.
const STALE: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Default, PartialEq)]
struct Story {
    title: String,
    link: String,
    /// Seconds since 1970; 0 if the feed doesn't say.
    at: i64,
}

type Column = Result<Vec<Story>, String>;

pub struct News {
    frame: Frame,
    body: gtk4::Box,
    feeds: Vec<Feed>,
    count: usize,
    /// What each feed last gave; None while it has never answered.
    got: RefCell<Vec<Option<Column>>>,
    asked: Cell<Option<Instant>>,
}

impl News {
    pub fn new(feeds: Vec<Feed>, count: usize) -> Rc<Self> {
        let frame = Frame::new("news", "NEWS");
        let body = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        frame.root.append(&gtk4::ScrolledWindow::builder()
            .child(&body)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .build());
        let got = RefCell::new(vec![None; feeds.len()]);
        Rc::new(News { frame, body, feeds, count, got, asked: Cell::new(None) })
    }
}

impl Card for News {
    fn frame(&self) -> &Frame {
        &self.frame
    }

    fn searchable(&self) -> bool {
        true
    }

    fn refresh(self: Rc<Self>, force: bool, changed: Rc<dyn Fn()>) {
        if !force && self.asked.get().is_some_and(|t| t.elapsed() < STALE) {
            return;
        }
        self.asked.set(Some(Instant::now()));
        for (i, feed) in self.feeds.iter().enumerate() {
            let (me, changed, url) = (self.clone(), changed.clone(), feed.url.clone());
            glib::spawn_future_local(async move {
                let answer = gio::spawn_blocking(move || {
                    let stories = parse(&net::get(&url)?);
                    if stories.is_empty() { Err("no stories in this feed".to_string()) } else { Ok(stories) }
                })
                .await
                .unwrap_or_else(|_| Err("could not read this feed".into()));
                let mut got = me.got.borrow_mut();
                if answer.is_err() {
                    me.asked.set(None); // so that the next opening tries again
                }
                // Old headlines beat an error message.
                if answer.is_ok() || !matches!(got[i], Some(Ok(_))) {
                    got[i] = Some(answer);
                }
                drop(got);
                changed();
            });
        }
    }

    /// A search goes through all that the feeds hold, not only what is shown.
    fn draw(self: Rc<Self>, items: &Items, query: &Query) -> usize {
        empty(&self.body);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let mut best = (0, i32::MIN);
        for (feed, got) in self.feeds.iter().zip(self.got.borrow().iter()) {
            self.body.append(&section(&feed.name));
            let stories = match got {
                None => {
                    self.body.append(&label("Fetching…", "dim"));
                    continue;
                }
                Some(Err(e)) => {
                    self.body.append(&label(e, "dim"));
                    continue;
                }
                Some(Ok(stories)) => query.rank(stories, |s| s.title.clone()),
            };
            for (story, hit) in stories.into_iter().take(self.count) {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                row.add_css_class("row");
                let title = marked(&story.title, "headline", &hit);
                title.set_hexpand(true);
                row.append(&title);
                row.append(&label(&age(now - story.at, story.at), "age"));
                self.body.append(&row);
                if hit.score > best.1 {
                    best = (items.len(), hit.score);
                }
                let link = story.link.clone();
                items.add(Item::new(&row, move || {
                    let link = link.clone();
                    After::CloseThen(Box::new(move || net::browse(&link)))
                }));
            }
        }
        best.0
    }
}

fn age(seconds: i64, at: i64) -> String {
    match seconds {
        _ if at == 0 => String::new(),
        ..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86_400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86_400),
    }
}

/// The stories of an RSS or Atom feed, newest first. What can't be read is left
/// out: feeds are often a little broken.
fn parse(xml: &[u8]) -> Vec<Story> {
    let mut reader = quick_xml::Reader::from_reader(xml);
    reader.config_mut().check_end_names = false;
    let (mut stories, mut story, mut field, mut source) = (Vec::new(), None::<Story>, Vec::new(), String::new());
    let mut text = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                text.clear();
                field = tag.local_name().as_ref().to_vec();
                match field.as_slice() {
                    b"item" | b"entry" => (story, source) = (Some(Story::default()), String::new()),
                    b"link" => atom_link(&tag, &mut story),
                    _ => {}
                }
            }
            Ok(Event::Empty(tag)) if tag.local_name().as_ref() == b"link" => atom_link(&tag, &mut story),
            Ok(Event::Text(t)) => text += &String::from_utf8_lossy(&t),
            Ok(Event::CData(t)) => text += &String::from_utf8_lossy(&t),
            Ok(Event::GeneralRef(r)) => text += &entity(&String::from_utf8_lossy(&r)),
            Ok(Event::End(tag)) => {
                let name = tag.local_name().as_ref().to_vec();
                if name == b"item" || name == b"entry" {
                    if let Some(mut s) = story.take() {
                        // Google News adds the publisher to every title.
                        if let Some(short) = s.title.strip_suffix(&source).and_then(|t| t.strip_suffix(" - ")) {
                            if !source.is_empty() {
                                s.title = short.to_string();
                            }
                        }
                        if !s.title.is_empty() && net::is_web(&s.link) {
                            stories.push(s);
                        }
                    }
                } else if let Some(s) = story.as_mut().filter(|_| name == field) {
                    let value = text.split_whitespace().collect::<Vec<_>>().join(" ");
                    match name.as_slice() {
                        b"title" if s.title.is_empty() => s.title = value.chars().take(300).collect(),
                        b"link" if s.link.is_empty() => s.link = value,
                        b"source" => source = value,
                        b"pubDate" | b"published" | b"updated" if s.at == 0 => s.at = date(&value).unwrap_or(0),
                        _ => {}
                    }
                }
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    stories.sort_by_key(|s: &Story| std::cmp::Reverse(s.at));
    stories
}

/// Atom keeps the address in an attribute, and may have several for one entry.
fn atom_link(tag: &quick_xml::events::BytesStart, story: &mut Option<Story>) {
    let get = |name: &str| {
        let a = tag.try_get_attribute(name).ok()??;
        Some(unescape(&String::from_utf8_lossy(&a.value)))
    };
    if let (Some(s), Some(href)) = (story.as_mut(), get("href")) {
        if s.link.is_empty() && get("rel").is_none_or(|r| r == "alternate") {
            s.link = href;
        }
    }
}

fn unescape(text: &str) -> String {
    quick_xml::escape::unescape(text).map_or_else(|_| text.to_string(), |t| t.into_owned())
}

fn entity(name: &str) -> String {
    match name {
        "nbsp" => " ".into(),
        "mdash" => "—".into(),
        "ndash" => "–".into(),
        "rsquo" => "’".into(),
        "lsquo" => "‘".into(),
        "rdquo" => "”".into(),
        "ldquo" => "“".into(),
        "hellip" => "…".into(),
        _ => unescape(&format!("&{name};")),
    }
}

/// "Fri, 01 Jan 2027 07:45:00 GMT" (RSS) or "2027-01-01T07:45:00Z" (Atom).
fn date(text: &str) -> Option<i64> {
    if text.as_bytes().get(4) == Some(&b'-') {
        return glib::DateTime::from_iso8601(text, Some(&glib::TimeZone::utc())).ok().map(|d| d.to_unix());
    }
    let text = text.split_once(',').map_or(text, |(_, rest)| rest);
    let mut words = text.split_whitespace();
    let day: i32 = words.next()?.parse().ok()?;
    let name = words.next()?.get(..3)?.to_ascii_lowercase();
    let month = "janfebmaraprmayjunjulaugsepoctnovdec".find(&name).filter(|i| i % 3 == 0)? / 3 + 1;
    let year: i32 = words.next()?.parse().ok()?;
    let mut clock = words.next()?.split(':').map(|n| n.parse::<i32>().ok());
    let (hour, minute, second) = (clock.next()??, clock.next()??, clock.next().flatten().unwrap_or(0));
    let zone = words.next().unwrap_or("GMT");
    let offset = match (zone, zone.parse::<i64>()) {
        ("EST" | "CDT", _) => -5 * 3600,
        ("EDT", _) => -4 * 3600,
        ("CST" | "MDT", _) => -6 * 3600,
        ("MST" | "PDT", _) => -7 * 3600,
        ("PST", _) => -8 * 3600,
        (_, Ok(n)) => (n / 100 * 60 + n % 100) * 60,
        _ => 0,
    };
    let utc = glib::DateTime::from_utc(year, month as i32, day, hour, minute, f64::from(second)).ok()?;
    Some(utc.to_unix() - offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rss() {
        let xml = br#"<?xml version="1.0"?><rss><channel><title>Feed</title><link>https://feed</link>
            <item><title>Old &amp; gray - Reuters</title><link>https://a/1?x=1&amp;y=2</link>
              <pubDate>Fri, 01 Jan 2027 07:45:00 GMT</pubDate><source url="https://r">Reuters</source></item>
            <item><title><![CDATA[New <b> thing]]></title><link>https://a/2</link><pubDate>Fri, 01 Jan 2027 03:00:00 -0500</pubDate></item>
            <item><title>Evil</title><link>file:///etc/passwd</link></item>
            </channel></rss>"#;
        let s = parse(xml);
        let seen: Vec<(&str, &str, i64)> = s.iter().map(|s| (s.title.as_str(), s.link.as_str(), s.at)).collect();
        assert_eq!(seen, [("New <b> thing", "https://a/2", 1_798_790_400), ("Old & gray", "https://a/1?x=1&y=2", 1_798_789_500)]);
    }

    #[test]
    fn reads_atom() {
        let xml = br#"<feed xmlns="http://www.w3.org/2005/Atom"><title>F</title><entry><title type="html">One</title>
            <link rel="self" href="https://a/self"/><link href="https://a/one?a&amp;b"/><updated>2027-01-01T07:45:00Z</updated></entry></feed>"#;
        let s = parse(xml);
        assert_eq!(s, [Story { title: "One".into(), link: "https://a/one?a&b".into(), at: 1_798_789_500 }]);
    }

    #[test]
    fn survives_rubbish() {
        for bad in [&b"<html><body>No"[..], b"", b"<item><title>x</item>", b"\xff\xfe<item>"] {
            parse(bad);
        }
        assert_eq!(date("yesterday"), None);
        assert_eq!(date("Fri, 99 Jan 2027 07:45:00 GMT"), None);
    }

    #[test]
    fn ages() {
        assert_eq!([age(5, 1), age(7200, 1), age(200_000, 1), age(5, 0)], ["now", "2h", "2d", ""]);
    }
}
