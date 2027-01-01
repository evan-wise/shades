//! Where the sun and moon are, for shaders that follow the time of day.
//!
//! The place is `$SHADES_LOCATION` ("lat,lon" in degrees, north and east
//! positive), else the coordinates zoneinfo lists for the system's time zone,
//! else latitude 40 at the longitude the UTC offset implies. Nothing is looked
//! up over the network. `$SHADES_CLOCK` (seconds since 1970) stops the sky at
//! that instant, to preview another time of day or year.

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use nix::libc;

/// Days from 1970-01-01 to 2000-01-01 12:00 UTC.
const J2000: f64 = 10957.5;
const OBLIQUITY: f64 = 23.44;
/// A new moon (2000-01-06 18:14 UTC) and the mean month, in days since 1970.
const NEW_MOON: f64 = 10962.76;
const MONTH: f64 = 29.530_589;

/// Each body is (side, height): `side` runs from -1 (left of the view) to 1,
/// `height` is the sine of the elevation. The view faces the equator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    pub sun: [f32; 2],
    /// The third value is the phase: 0 new, 0.5 full.
    pub moon: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    lat: f64,
    lon: f64,
}

pub fn now() -> Sky {
    static CLOCK: OnceLock<Option<f64>> = OnceLock::new();
    let unix = CLOCK
        .get_or_init(|| std::env::var("SHADES_CLOCK").ok()?.trim().parse().ok())
        .unwrap_or_else(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()));
    at(here(), unix)
}

/// Latitude and longitude in degrees, north and east positive.
pub fn place() -> (f64, f64) {
    let place = here();
    (place.lat, place.lon)
}

fn here() -> Place {
    static PLACE: OnceLock<Place> = OnceLock::new();
    *PLACE.get_or_init(find_place)
}

fn at(place: Place, unix: f64) -> Sky {
    let days = unix / 86400.0;
    // Days into the year, to within a day, which is all the declination needs.
    let year_day = (days - J2000).rem_euclid(365.2422);
    // The second term is for the orbit's eccentricity.
    let declination = |d: f64| {
        let turn = std::f64::consts::TAU / 365.2422;
        let longitude = turn * (d + 10.0) + 0.0334 * (turn * (d - 2.0)).sin();
        -(OBLIQUITY.to_radians().sin() * longitude.cos()).asin()
    };
    // Solar time runs ahead of or behind the clock by the equation of time.
    let b = std::f64::consts::TAU * (year_day - 81.0) / 364.0;
    let eot = 9.87 * (2.0 * b).sin() - 7.53 * b.cos() - 1.5 * b.sin(); // minutes
    let hours = days.rem_euclid(1.0) * 24.0 + place.lon / 15.0 + eot / 60.0;
    let hour_angle = ((hours - 12.0) * 15.0).to_radians();
    let phase = ((days - NEW_MOON) / MONTH).rem_euclid(1.0);

    let lat = place.lat.to_radians();
    let see = |h: f64, dec: f64| -> [f32; 2] {
        let up = lat.sin() * dec.sin() + lat.cos() * dec.cos() * h.cos();
        // Facing the equator, east is on the left north of it, on the right south.
        let west = dec.cos() * h.sin();
        let side = if place.lat >= 0.0 { west } else { -west };
        [side as f32, up as f32]
    };
    // The moon trails the sun by its phase, and sits where the sun will be then.
    let moon = see(hour_angle - std::f64::consts::TAU * phase, declination(year_day + 365.2422 * phase));
    Sky { sun: see(hour_angle, declination(year_day)), moon: [moon[0], moon[1], phase as f32] }
}

fn find_place() -> Place {
    let env = std::env::var("SHADES_LOCATION").ok();
    if let Some(value) = &env {
        match parse_pair(value) {
            Some(place) => return place,
            None => eprintln!("shades: SHADES_LOCATION should be \"lat,lon\", not {value:?}"),
        }
    }
    let zone = zone_name();
    let read = |file: &str| std::fs::read_to_string(format!("/usr/share/zoneinfo/{file}")).unwrap_or_default();
    let table = read("zone1970.tab");
    // The table has no old names, such as US/Central.
    zone.and_then(|z| lookup(&table, &z).or_else(|| lookup(&table, target(&read("tzdata.zi"), &z)?))).unwrap_or_else(|| Place { lat: 40.0, lon: utc_offset_hours() * 15.0 })
}

fn parse_pair(value: &str) -> Option<Place> {
    let (lat, lon) = value.split_once(',')?;
    let (lat, lon): (f64, f64) = (lat.trim().parse().ok()?, lon.trim().parse().ok()?);
    (lat.abs() <= 90.0 && lon.abs() <= 180.0).then_some(Place { lat, lon })
}

fn zone_name() -> Option<String> {
    if let Ok(tz) = std::env::var("TZ") {
        return Some(tz.trim_start_matches(':').to_string());
    }
    let link = std::fs::read_link("/etc/localtime").ok()?;
    Some(link.to_str()?.split_once("zoneinfo/")?.1.to_string())
}

/// Finds `zone` in zone1970.tab: codes, ±DDMM[SS]±DDDMM[SS], name, comment.
fn lookup(table: &str, zone: &str) -> Option<Place> {
    let line = table.lines().filter(|l| !l.starts_with('#')).find(|l| l.split('\t').nth(2) == Some(zone))?;
    let coords = line.split('\t').nth(1)?;
    let split = coords.get(1..)?.find(['+', '-'])? + 1;
    let degrees = |s: &str, width: usize| -> Option<f64> {
        let sign = if s.starts_with('-') { -1.0 } else { 1.0 };
        let whole: f64 = s.get(1..1 + width)?.parse().ok()?;
        let minutes: f64 = s.get(1 + width..3 + width)?.parse().ok()?;
        Some(sign * (whole + minutes / 60.0))
    };
    Some(Place { lat: degrees(&coords[..split], 2)?, lon: degrees(&coords[split..], 3)? })
}

/// What `zone` is another name for: a line "L TARGET NAME" in tzdata.zi.
fn target<'a>(data: &'a str, zone: &str) -> Option<&'a str> {
    data.lines().filter_map(|l| l.strip_prefix("L ")?.split_once(' ')).find(|(_, name)| *name == zone).map(|(to, _)| to)
}

fn utc_offset_hours() -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    // SAFETY: localtime_r only writes the struct it is given, which may start zeroed.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    };
    tm.tm_gmtoff as f64 / 3600.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORTH: Place = Place { lat: 40.0, lon: 0.0 };
    // 2026-06-21, 2026-12-21 and 2026-03-20, all 00:00 UTC.
    #[test]
    fn finds_old_names_of_zones() {
        let data = "# version 2026c\nZ America/Chicago -5:50:36 - LMT 1883\nL America/Chicago US/Central\n";
        assert_eq!(target(data, "US/Central"), Some("America/Chicago"));
        assert_eq!(target(data, "US/Nowhere"), None);
    }

    const JUNE: f64 = 1_782_000_000.0;
    const DECEMBER: f64 = 1_797_811_200.0;
    const MARCH: f64 = 1_773_964_800.0;

    fn elevation(place: Place, unix: f64) -> f64 {
        f64::from(at(place, unix).sun[1]).asin().to_degrees()
    }

    #[test]
    fn noon_height_follows_the_season() {
        assert!((elevation(NORTH, JUNE + 43200.0) - 73.4).abs() < 1.0);
        assert!((elevation(NORTH, DECEMBER + 43200.0) - 26.6).abs() < 1.0);
        assert!((elevation(NORTH, MARCH + 43200.0) - 50.0).abs() < 1.0);
        assert!(elevation(NORTH, JUNE) < -20.0);
    }

    #[test]
    fn days_are_longer_in_summer() {
        let daylight = |day: f64| (0..1440).filter(|m| elevation(NORTH, day + f64::from(*m) * 60.0) > 0.0).count();
        assert!(daylight(JUNE) > 14 * 60 && daylight(DECEMBER) < 10 * 60);
    }

    #[test]
    fn the_sun_crosses_from_the_east() {
        let south = Place { lat: -40.0, lon: 0.0 };
        assert!(at(NORTH, MARCH + 8.0 * 3600.0).sun[0] < -0.5); // morning, left
        assert!(at(NORTH, MARCH + 16.0 * 3600.0).sun[0] > 0.5);
        assert!(at(south, MARCH + 8.0 * 3600.0).sun[0] > 0.5); // facing north, right
    }

    #[test]
    fn a_full_moon_is_up_at_night() {
        // 2026-01-03 10:00 UTC was a full moon.
        let sky = at(NORTH, 1_767_398_400.0);
        assert!((sky.moon[2] - 0.5).abs() < 0.05 && sky.moon[1] > 0.5);
    }

    #[test]
    fn reads_places() {
        let table = "# c\nUS\t+404251-0740023\tAmerica/New_York\tEastern\nAR\t-3436-05827\tAmerica/Argentina/Buenos_Aires\n";
        let ny = lookup(table, "America/New_York").unwrap();
        assert!((ny.lat - 40.7).abs() < 0.01 && (ny.lon + 74.0).abs() < 0.01);
        assert!(lookup(table, "America/Argentina/Buenos_Aires").unwrap().lat < -34.0);
        assert_eq!(lookup(table, "Nowhere"), None);
        assert_eq!(parse_pair("51.5, -0.1"), Some(Place { lat: 51.5, lon: -0.1 }));
        assert_eq!(parse_pair("95,0"), None);
    }
}
