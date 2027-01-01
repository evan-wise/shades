//! The time, the date, and the weather from open-meteo.com.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gio, glib};
use serde::Deserialize;

use crate::config::{Config, Units};
use crate::deck::{card, label};
use crate::net;

const STALE: Duration = Duration::from_secs(900);

#[derive(Debug, Deserialize)]
struct Forecast {
    current: Current,
    daily: Daily,
}

#[derive(Debug, Deserialize)]
struct Current {
    temperature_2m: f64,
    apparent_temperature: f64,
    weather_code: u8,
    wind_speed_10m: f64,
}

#[derive(Debug, Deserialize)]
struct Daily {
    temperature_2m_max: Vec<f64>,
    temperature_2m_min: Vec<f64>,
    /// Null where the model has none.
    precipitation_probability_max: Vec<Option<f64>>,
}

pub struct Clock {
    pub root: gtk4::Box,
    time: gtk4::Label,
    date: gtk4::Label,
    sky: gtk4::Label,
    details: gtk4::Label,
    hours: &'static str,
    units: Units,
    weather: bool,
    place: Option<(f64, f64)>,
    place_name: Option<String>,
    asked: Cell<Option<Instant>>,
    tick: RefCell<Option<glib::SourceId>>,
}

impl Clock {
    pub fn new(config: &Config) -> Rc<Self> {
        let root = card("clock", "");
        let (time, date) = (label("", "time"), label("", "date"));
        let (sky, details) = (label("", "sky"), label("", "dim"));
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 20);
        let (left, right) =
            (gtk4::Box::new(gtk4::Orientation::Vertical, 0), gtk4::Box::new(gtk4::Orientation::Vertical, 4));
        right.set_valign(gtk4::Align::Center);
        right.set_hexpand(true);
        details.set_ellipsize(gtk4::pango::EllipsizeMode::None);
        details.set_wrap(true);
        for (to, what) in [(&left, &time), (&left, &date), (&right, &sky), (&right, &details)] {
            to.append(what);
        }
        row.append(&left);
        row.append(&right);
        root.append(&row);
        Rc::new(Clock {
            root,
            time,
            date,
            sky,
            details,
            hours: if config.clock_24h { "%H:%M" } else { "%-I:%M %p" },
            units: config.units.unwrap_or_else(|| local_units(&locale())),
            weather: config.weather,
            place: config.place(),
            place_name: config.place_name.clone(),
            asked: Cell::new(None),
            tick: RefCell::new(None),
        })
    }

    /// Keeps the time right while the deck is open.
    pub fn start(self: &Rc<Self>) {
        self.show();
        let me = Rc::downgrade(self);
        let id = glib::timeout_add_seconds_local(1, move || match me.upgrade() {
            Some(me) => {
                me.show();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        if let Some(old) = self.tick.replace(Some(id)) {
            old.remove();
        }
    }

    pub fn stop(&self) {
        if let Some(id) = self.tick.take() {
            id.remove();
        }
    }

    fn show(&self) {
        let Ok(now) = glib::DateTime::now_local() else { return };
        for (label, format) in [(&self.time, self.hours), (&self.date, "%A, %-d %B")] {
            if let Ok(text) = now.format(format) {
                label.set_text(&text);
            }
        }
    }

    /// Fetches the weather if it is stale. `sun` is where `shades` takes us to be.
    pub fn refresh(self: &Rc<Self>, force: bool, sun: Option<(f64, f64)>) {
        if !self.weather || (!force && self.asked.get().is_some_and(|t| t.elapsed() < STALE)) {
            return;
        }
        let Some((lat, lon)) = self.place.or(sun) else {
            self.details.set_text("For the weather, set place in deck.toml");
            return;
        };
        self.asked.set(Some(Instant::now()));
        let units = match self.units {
            Units::Metric => "",
            Units::Imperial => "&temperature_unit=fahrenheit&wind_speed_unit=mph",
        };
        let url = format!(
            "https://api.open-meteo.com/v1/forecast?latitude={lat:.2}&longitude={lon:.2}\
             &current=temperature_2m,apparent_temperature,weather_code,wind_speed_10m\
             &daily=temperature_2m_max,temperature_2m_min,precipitation_probability_max\
             &forecast_days=1&timezone=auto{units}"
        );
        // Say so when the place is a guess: a time zone can be a thousand miles wide.
        let place = match (&self.place_name, self.place) {
            (Some(name), _) => name.clone(),
            (None, Some(_)) => String::new(),
            (None, None) => format!("near {lat:.1}, {lon:.1}, by time zone"),
        };
        let me = self.clone();
        glib::spawn_future_local(async move {
            let answer = gio::spawn_blocking(move || {
                serde_json::from_slice::<Forecast>(&net::get(&url)?).map_err(|e| format!("bad reply: {e}"))
            })
            .await
            .unwrap_or_else(|_| Err("no weather".into()));
            match answer {
                Ok(forecast) => {
                    let (sky, details) = describe(&forecast, me.units);
                    me.sky.set_text(&sky);
                    me.details.set_text(&[details, place].join("\n"));
                }
                Err(e) => {
                    me.asked.set(None);
                    if me.sky.text().is_empty() {
                        me.details.set_text(&format!("No weather: {e}"));
                    }
                }
            }
        });
    }
}

fn describe(f: &Forecast, units: Units) -> (String, String) {
    let speed = if units == Units::Metric { "km/h" } else { "mph" };
    let c = &f.current;
    let sky = format!("{:.0}° {}", c.temperature_2m, words(c.weather_code));
    let mut parts = Vec::new();
    if let (Some(high), Some(low)) = (f.daily.temperature_2m_max.first(), f.daily.temperature_2m_min.first()) {
        parts.push(format!("{low:.0}° to {high:.0}°"));
    }
    parts.push(format!("feels {:.0}°", c.apparent_temperature));
    parts.push(format!("wind {:.0} {speed}", c.wind_speed_10m));
    if let Some(Some(rain)) = f.daily.precipitation_probability_max.first().filter(|r| r.is_some_and(|r| r >= 10.0)) {
        parts.push(format!("rain {rain:.0}%"));
    }
    (sky, parts.join("  ·  "))
}

/// WMO weather codes.
fn words(code: u8) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Overcast",
        45 | 48 => "Fog",
        51..=57 => "Drizzle",
        61 | 80 => "Light rain",
        63 | 81 => "Rain",
        65 | 82 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71..=77 | 85 | 86 => "Snow",
        95..=99 => "Thunderstorm",
        _ => "",
    }
}

fn locale() -> String {
    ["LC_ALL", "LC_MEASUREMENT", "LANG"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default()
}

fn local_units(locale: &str) -> Units {
    let imperial = ["_US", "_LR", "_MM"].iter().any(|c| locale.contains(c));
    if imperial { Units::Imperial } else { Units::Metric }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_forecast() {
        let f: Forecast = serde_json::from_str(r#"{"latitude":1,"current":{"time":"x","temperature_2m":41.6,
            "apparent_temperature":37.2,"weather_code":61,"wind_speed_10m":8.4},"daily":{"time":["x"],
            "temperature_2m_max":[48.1],"temperature_2m_min":[33.0],"precipitation_probability_max":[70]}}"#).unwrap();
        let (sky, details) = describe(&f, Units::Imperial);
        assert_eq!(sky, "42° Light rain");
        assert_eq!(details, "33° to 48°  ·  feels 37°  ·  wind 8 mph  ·  rain 70%");
    }

    #[test]
    fn units_by_locale() {
        assert_eq!(local_units("en_US.UTF-8"), Units::Imperial);
        assert_eq!(local_units("en_GB.UTF-8"), Units::Metric);
        assert_eq!(local_units("C"), Units::Metric);
    }
}
