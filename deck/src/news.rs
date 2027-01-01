//! Headlines from RSS and Atom feeds, a column for each, and a look at a story
//! before going to its page: what the feed says of it, and its picture.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use quick_xml::events::Event;

use crate::config::Feed;
use crate::card::{self, empty, label, marked, section, After, Card, Frame, Item, Items};
use crate::net;
use crate::query::Query;

/// How old headlines may be before opening the deck fetches new ones.
const STALE: Duration = Duration::from_secs(600);
/// Feeds side by side.
const COLUMNS: usize = 3;
/// Width of a story's picture.
const SIDE: i32 = 300;
/// Characters kept of a story.
const LONGEST: usize = 3000;

#[derive(Clone, Debug, Default, PartialEq)]
struct Story {
    title: String,
    link: String,
    /// Seconds since 1970; 0 if the feed doesn't say.
    at: i64,
    /// What the feed says of it, as plain text.
    text: String,
    picture: String,
}

/// A story that is being looked at.
struct Preview {
    story: Story,
    feed: String,
    picture: Picture,
}

enum Picture {
    None,
    Coming,
    Here(gdk::Texture),
}

type Column = Result<Vec<Story>, String>;

pub struct News {
    frame: Frame,
    body: gtk4::Box,
    page: Cell<usize>,
    preview: RefCell<Option<Preview>>,
    /// Where in the story the view is.
    reading: RefCell<Option<gtk4::Adjustment>>,
    /// The story to come back to.
    left: RefCell<String>,
    changed: RefCell<Option<Rc<dyn Fn()>>>,
    feeds: Vec<Feed>,
    count: usize,
    /// What each feed last gave; None while it has never answered.
    got: RefCell<Vec<Option<Column>>>,
    asked: Cell<Option<Instant>>,
}

impl News {
    pub fn new(feeds: Vec<Feed>, count: usize) -> Rc<Self> {
        let frame = Frame::new("news", "NEWS");
        let body = gtk4::Box::builder().spacing(22).vexpand(true).build();
        frame.root.append(&body);
        let got = RefCell::new(vec![None; feeds.len()]);
        Rc::new(News {
            frame,
            body,
            page: Cell::new(0),
            preview: RefCell::new(None),
            reading: RefCell::new(None),
            left: RefCell::default(),
            changed: RefCell::new(None),
            feeds,
            count,
            got,
            asked: Cell::new(None),
        })
    }

    fn pages(&self) -> usize {
        self.feeds.len().div_ceil(COLUMNS).max(1)
    }

    /// Opens the look at a story and sends for its picture.
    fn look(self: &Rc<Self>, story: &Story, feed: &str) {
        let wanted = !story.picture.is_empty();
        let picture = if wanted { Picture::Coming } else { Picture::None };
        self.left.replace(story.link.clone());
        self.preview.replace(Some(Preview { story: story.clone(), feed: feed.into(), picture }));
        if !wanted {
            return;
        }
        let (me, url) = (self.clone(), story.picture.clone());
        glib::spawn_future_local(async move {
            let from = url.clone();
            let answer = gio::spawn_blocking(move || {
                let bytes = glib::Bytes::from_owned(net::get(&from)?);
                gdk::Texture::from_bytes(&bytes).map_err(|e| e.to_string())
            })
            .await;
            // Another story may be open by now.
            if let Some(p) = me.preview.borrow_mut().as_mut().filter(|p| p.story.picture == url) {
                p.picture = match answer {
                    Ok(Ok(texture)) => Picture::Here(texture),
                    _ => Picture::None,
                };
            }
            let changed = me.changed.borrow().clone();
            if let Some(changed) = changed {
                changed();
            }
        });
    }

    /// The look at a story, as a pager would print it.
    fn show(self: &Rc<Self>, p: &Preview, items: &Items) {
        let side = gtk4::Box::builder().width_request(SIDE).build();
        side.set_hexpand(false); // whatever is in it
        side.add_css_class("picture");
        match &p.picture {
            Picture::Here(texture) => {
                let picture = gtk4::Picture::for_paintable(texture);
                picture.set_content_fit(gtk4::ContentFit::Cover);
                picture.set_hexpand(true);
                side.append(&picture);
            }
            other => {
                let text = if matches!(other, Picture::Coming) { "fetching the picture…" } else { "no picture" };
                let text = label(text, "dim");
                text.set_hexpand(true);
                text.set_xalign(0.5);
                side.append(&text);
            }
        }
        let text = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(6).build();
        let wrapped = |what: &str, class: &str| {
            let label = label(what, class);
            label.set_ellipsize(gtk4::pango::EllipsizeMode::None);
            label.set_wrap(true);
            label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            label
        };
        text.append(&wrapped(&p.story.title, "story-title"));
        let when = glib::DateTime::from_unix_local(p.story.at).and_then(|d| d.format("%a %-d %b %H:%M"));
        let when = when.ok().filter(|_| p.story.at != 0).map(|w| format!("{w}, {} ago", age(now() - p.story.at, p.story.at)));
        let site = p.story.link.split('/').nth(2).unwrap_or_default();
        let facts = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        for (name, value) in [("from", p.feed.as_str()), ("date", when.as_deref().unwrap_or("not given")), ("site", site)] {
            facts.append(&label(&format!("{name}:"), "field"));
            facts.append(&label(value, "value"));
        }
        text.append(&facts);
        if !card::small() {
            text.append(&section("story"));
        }
        let story = if p.story.text.is_empty() { "The feed gives no more than the headline." } else { &p.story.text };
        text.append(&wrapped(story, "story"));
        let scroller = gtk4::ScrolledWindow::builder()
            .child(&text)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .hexpand(true)
            .build();
        self.reading.replace(Some(scroller.vadjustment()));
        let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let (open, back) = (label("↵ open in browser", "chip"), label("esc back", "chip"));
        buttons.append(&open);
        buttons.append(&back);
        let link = p.story.link.clone();
        items.add(Item::new(&open, move || {
            let link = link.clone();
            After::CloseThen(Box::new(move || net::browse(&link)))
        }));
        let me = self.clone();
        items.add(Item::new(&back, move || {
            me.back();
            After::Turn
        }));
        let right = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(8).build();
        right.append(&scroller);
        right.append(&buttons);
        self.body.set_homogeneous(false);
        self.body.append(&side);
        self.body.append(&right);
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Card for News {
    fn frame(&self) -> &Frame {
        &self.frame
    }

    fn searchable(&self) -> bool {
        self.preview.borrow().is_none()
    }

    fn hints(&self) -> &'static str {
        match (self.preview.borrow().is_some(), self.pages() > 1) {
            (true, _) => "f b scroll  Esc back",
            (false, true) => "[ ] page",
            (false, false) => "",
        }
    }

    fn load(self: Rc<Self>, changed: Rc<dyn Fn()>) {
        self.changed.replace(Some(changed));
    }

    fn back(&self) -> bool {
        self.preview.take().is_some()
    }

    fn closed(&self) {
        self.preview.take();
        self.left.take();
    }

    fn key(self: Rc<Self>, key: char) -> bool {
        let (page, pages) = (self.page.get(), self.pages());
        if let ('f' | 'b', true, Some(at)) = (key, self.preview.borrow().is_some(), &*self.reading.borrow()) {
            // As in a pager. It keeps itself within the story.
            let way = if key == 'f' { 0.8 } else { -0.8 };
            at.set_value(at.value() + at.page_size() * way);
            return false; // drawn anew, it would be at the top
        }
        match key {
            _ if pages == 1 || self.preview.borrow().is_some() => return false,
            ']' => self.page.set((page + 1) % pages),
            '[' => self.page.set((page + pages - 1) % pages),
            _ => return false,
        }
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

    /// A search goes through all that the feeds hold, on every page, and leaves out
    /// those where it finds nothing.
    fn draw(self: Rc<Self>, items: &Items, query: &Query) -> usize {
        empty(&self.body);
        if let Some(preview) = &*self.preview.borrow() {
            self.show(preview, items);
            return 0;
        }
        self.body.set_homogeneous(true);
        let got = self.got.borrow();
        let mut columns: Vec<_> = self
            .feeds
            .iter()
            .zip(got.iter())
            .map(|(feed, got)| (feed, got.as_ref().map(|g| g.as_ref().map(|all| query.rank(all, |s| s.title.clone())))))
            .collect();
        if query.is_empty() {
            columns = columns.into_iter().skip(self.page.get() * COLUMNS).collect();
        } else {
            columns.retain(|(_, got)| matches!(got, Some(Ok(found)) if !found.is_empty()));
        }
        columns.truncate(COLUMNS);
        if columns.is_empty() {
            self.body.append(&label("Nothing found", "dim"));
        }
        let (mut best, left) = ((0, i32::MIN), self.left.borrow());
        for (feed, got) in columns {
            let column = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            column.append(&section(&feed.name));
            let list = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            let scroller = gtk4::ScrolledWindow::builder()
                .child(&list)
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .vexpand(true)
                .build();
            column.append(&scroller);
            self.body.append(&column);
            let stories = match got {
                None => {
                    list.append(&label("Fetching…", "dim"));
                    continue;
                }
                Some(Err(e)) => {
                    list.append(&label(e, "dim"));
                    continue;
                }
                Some(Ok(stories)) => stories,
            };
            for (story, hit) in stories.into_iter().take(self.count) {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                row.add_css_class("row");
                let title = marked(&story.title, "headline", &hit);
                title.set_hexpand(true);
                row.append(&title);
                row.append(&label(&age(now() - story.at, story.at), "age"));
                list.append(&row);
                let score = if story.link == *left { i32::MAX } else { hit.score };
                if score > best.1 {
                    best = (items.len(), score);
                }
                let (me, story, feed) = (self.clone(), story.clone(), feed.name.clone());
                items.add(Item::new(&row, move || {
                    me.look(&story, &feed);
                    After::Turn
                }));
            }
        }
        if self.pages() > 1 && query.is_empty() {
            // For the pointer, which has no keys.
            let next = label(&format!("page {}/{} ]", self.page.get() + 1, self.pages()), "chip");
            next.set_halign(gtk4::Align::End);
            if let Some(last) = self.body.last_child().and_downcast::<gtk4::Box>() {
                last.append(&next);
            }
            let me = self.clone();
            items.add(Item::new(&next, move || {
                me.clone().key(']');
                After::Turn
            }));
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
    let (mut text, mut size) = (String::new(), String::new());
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                field = tag.name().as_ref().to_vec();
                match field.as_slice() {
                    b"item" | b"entry" => (story, source) = (Some(Story::default()), String::new()),
                    _ => attributes(&tag, &mut story),
                }
                text.clear();
            }
            Ok(Event::Empty(tag)) => attributes(&tag, &mut story),
            Ok(Event::Text(t)) => text += &String::from_utf8_lossy(&t),
            Ok(Event::CData(t)) => text += &String::from_utf8_lossy(&t),
            Ok(Event::GeneralRef(r)) => text += &entity(&String::from_utf8_lossy(&r)),
            Ok(Event::End(tag)) => {
                let name = tag.name().as_ref().to_vec();
                if name == b"item" || name == b"entry" {
                    if let Some(mut s) = story.take() {
                        // Google News adds the publisher to every title.
                        if let Some(short) = s.title.strip_suffix(&source).and_then(|t| t.strip_suffix(" - ")) {
                            if !source.is_empty() {
                                s.title = short.to_string();
                            }
                        }
                        // Some only say the headline again.
                        if s.text.starts_with(&s.title) && s.text.len() < s.title.len() + 60 {
                            s.text.clear();
                        }
                        s.link = direct(s.link);
                        if !size.is_empty() && !s.picture.is_empty() {
                            s.picture += &format!("&{}", size.replace("{0}", "600").replace("{1}", "400"));
                        }
                        size.clear();
                        if !net::is_web(&s.picture) {
                            s.picture.clear();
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
                        b"pubDate" | b"published" | b"updated" | b"dc:date" if s.at == 0 => s.at = date(&value).unwrap_or(0),
                        // Where there are several, the longest says the most.
                        b"description" | b"summary" | b"content" | b"content:encoded" | b"media:description" => {
                            let (plain, picture) = strip(&text);
                            if plain.len() > s.text.len() {
                                s.text = plain;
                            }
                            if s.picture.is_empty() {
                                s.picture = picture;
                            }
                        }
                        b"News:Image" if s.picture.is_empty() => s.picture = value,
                        b"News:ImageSize" => size = value,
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

/// Takes the links and pictures that feeds keep in attributes.
fn attributes(tag: &quick_xml::events::BytesStart, story: &mut Option<Story>) {
    let get = |name: &str| {
        let a = tag.try_get_attribute(name).ok()??;
        Some(unescape(&String::from_utf8_lossy(&a.value)))
    };
    match tag.name().as_ref() {
        b"link" | b"atom:link" => atom_link(tag, story),
        kind @ (b"media:content" | b"media:thumbnail" | b"enclosure") => {
            let typed = get("type").or_else(|| get("medium")).unwrap_or_default();
            let is_picture = kind == b"media:thumbnail" || typed.starts_with("image");
            if let (Some(s), Some(url), true) = (story.as_mut(), get("url"), is_picture) {
                if s.picture.is_empty() {
                    s.picture = url;
                }
            }
        }
        _ => {}
    }
}

/// Bing counts clicks on the way to a page; the address of the page is in the link.
fn direct(link: String) -> String {
    let inner = link.split_once("bing.com/news/apiclick.aspx?").and_then(|(_, query)| {
        let url = query.split('&').find_map(|part| part.strip_prefix("url="))?;
        let url = glib::Uri::unescape_string(url, None::<&str>)?;
        net::is_web(&url).then(|| url.to_string())
    });
    inner.unwrap_or(link)
}

/// HTML as plain text, and the address of its first picture.
fn strip(html: &str) -> (String, String) {
    let (mut plain, mut picture, mut rest) = (String::new(), String::new(), html);
    while let Some((before, after)) = rest.split_once('<') {
        plain += before;
        // Not a tag, but a sign.
        if !after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
            plain.push('<');
            rest = after;
            continue;
        }
        let Some((tag, after)) = after.split_once('>') else {
            rest = "";
            break;
        };
        let name = tag.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or_default().to_ascii_lowercase();
        rest = after;
        match name.as_str() {
            "img" if picture.is_empty() => {
                let quoted = |q: char| tag.split_once(&format!("src={q}")).and_then(|(_, t)| t.split_once(q)).map(|(u, _)| u);
                picture = quoted('"').or_else(|| quoted('\'')).map(unescape).unwrap_or_default();
            }
            // What is in these is not for reading.
            "script" | "style" => rest = after.split_once("</").map_or("", |(_, t)| t.split_once('>').map_or("", |(_, t)| t)),
            "a" | "b" | "i" | "em" | "strong" | "span" | "font" | "u" | "" => {}
            _ => plain.push(' '),
        }
    }
    plain += rest;
    let mut text = String::new();
    for word in plain.split('&').enumerate().map(|(i, part)| match part.split_once(';') {
        Some((name, after)) if i > 0 && name.len() < 9 && !name.contains(' ') => entity(name) + after,
        _ if i > 0 => format!("&{part}"),
        _ => part.to_string(),
    }) {
        text += &word;
    }
    (text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LONGEST).collect(), picture)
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
        assert_eq!((s.len(), s[0].title.as_str(), s[0].link.as_str(), s[0].at), (1, "One", "https://a/one?a&b", 1_798_789_500));
    }

    #[test]
    fn finds_text_and_pictures_wherever_feeds_put_them() {
        let item = |inner: &str| {
            let xml = format!("<rss><item><title>T</title><link>https://a/1</link>{inner}</item></rss>");
            let s = parse(xml.as_bytes()).remove(0);
            (s.text, s.picture)
        };
        let want = |t: &str, p: &str| (t.to_string(), p.to_string());
        assert_eq!(item(r#"<description>&lt;p&gt;Hi &amp;amp; bye&lt;/p&gt;&lt;img src="https://a/i.jpg"/&gt;</description>"#),
                   want("Hi & bye", "https://a/i.jpg"));
        assert_eq!(item(r#"<media:content url="https://a/m.jpg" medium="image"><media:title>X</media:title></media:content>"#),
                   want("", "https://a/m.jpg"));
        assert_eq!(item(r#"<enclosure url="https://a/e.mp3" type="audio/mpeg"/><description>5 &lt; 6</description>"#), want("5 < 6", ""));
        assert_eq!(item(r#"<media:thumbnail url="file:///etc/passwd"/>"#), want("", ""));
        assert_eq!(item("<description>T Reuters</description>"), want("", ""));
        assert_eq!(item("<News:Image>https://b/th?id=1</News:Image><News:ImageSize>w={0}&amp;h={1}</News:ImageSize>"),
                   want("", "https://b/th?id=1&w=600&h=400"));
    }

    #[test]
    fn goes_straight_to_the_page() {
        let bing = "http://www.bing.com/news/apiclick.aspx?ref=x&url=https%3a%2f%2fa.b%2fc&c=1";
        assert_eq!(direct(bing.into()), "https://a.b/c");
        let evil = "http://www.bing.com/news/apiclick.aspx?url=file%3a%2f%2f%2fetc";
        assert_eq!(direct(evil.into()), evil);
        assert_eq!(direct("https://a/b".into()), "https://a/b");
    }

    #[test]
    fn strips_html() {
        for (html, text) in [("a<br>b", "a b"), ("<b>a</b>b", "ab"), ("<style>x</style>y", "y"), ("a <b", "a"), ("R&D & co &nbsp;x", "R&D & co x")] {
            assert_eq!(strip(html).0, text, "{html}");
        }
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
