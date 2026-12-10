// Appointments from a calendar published as an ICS link (Outlook im Web:
// Einstellungen > Kalender > Freigegebene Kalender > Kalender
// veröffentlichen). The link is set in the settings and kept only in
// settings.json: it lets anyone who has it read the calendar, so it is never
// logged, only its host.
//
// The file is read here, its series unrolled for the days around now in
// the wall-clock time of their zone (a weekly 09:00 stays 09:00 across the
// change to summer time), and every appointment turned into UTC through
// Windows' own zones: Outlook names them as Windows does ("W. Europe
// Standard Time"). What is not understood is left out and counted, never
// guessed.
//
// The reading itself is pure (`appointments`, the zones handed in), so the
// tests need no Windows; fetching and the zones are at the end.

use std::collections::{BTreeSet, HashMap};

/// How long before an appointment the folded island names it.
pub const AHEAD_MIN: i64 = 10;
/// How long after its start it still says "jetzt".
pub const NOW_MIN: i64 = 5;

/// A day, as days since 1970-01-01.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

/// The day of the week, 0 Monday to 6 Sunday.
fn weekday(day: i64) -> u32 {
    (day + 3).rem_euclid(7) as u32
}

fn days_in_month(y: i64, m: u32) -> u32 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (days_from_civil(ny, nm, 1) - days_from_civil(y, m, 1)) as u32
}

/// A moment on a clock that knows no zone: the day and the second in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Wall {
    pub day: i64,
    pub second: u32,
}

impl Wall {
    fn seconds(self) -> i64 {
        self.day * 86_400 + self.second as i64
    }
}

/// When something starts, as the file writes it.
#[derive(Clone, Debug, PartialEq)]
enum When {
    Utc(Wall),
    /// In a zone, by its name.
    Zoned(String, Wall),
    /// On whatever clock the reader has.
    Floating(Wall),
    /// A whole day.
    Date(i64),
}

/// Turns a time in the zone named (empty: this computer's) into seconds
/// since 1970 in UTC.
pub type Zones<'a> = dyn FnMut(&str, Wall) -> i64 + 'a;

impl When {
    fn wall(&self) -> Wall {
        match self {
            When::Utc(w) | When::Zoned(_, w) | When::Floating(w) => *w,
            When::Date(day) => Wall { day: *day, second: 0 },
        }
    }

    fn zone(&self) -> &str {
        match self {
            When::Utc(_) => "UTC",
            When::Zoned(zone, _) => zone,
            When::Floating(_) | When::Date(_) => "",
        }
    }

    fn utc(&self, zones: &mut Zones) -> i64 {
        at(self.zone(), self.wall(), zones)
    }
}

fn at(zone: &str, wall: Wall, zones: &mut Zones) -> i64 {
    if zone == "UTC" { wall.seconds() } else { zones(zone, wall) }
}

/// One appointment: its title, start and end in seconds since 1970, UTC.
#[derive(Clone, Debug, PartialEq)]
pub struct Appointment {
    pub title: String,
    pub start: i64,
    pub end: i64,
}

/// What the file held, for the log: no titles, only its shape.
#[derive(Debug, Default, PartialEq)]
pub struct Shape {
    pub events: usize,
    pub series: usize,
    pub zones: BTreeSet<String>,
    /// Series whose rule is not understood, left out.
    pub skipped: usize,
}

#[derive(Default)]
struct Event {
    uid: String,
    title: String,
    start: Option<When>,
    end: Option<When>,
    duration: Option<i64>,
    rule: Option<String>,
    except: Vec<When>,
    replaces: Option<When>,
    cancelled: bool,
}

/// The file's lines, folded ones joined.
fn lines(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(last) = out.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        out.push(line.to_string());
    }
    out
}

/// A line's name, parameters and value: `DTSTART;TZID="W. Europe":2026...`.
fn split(line: &str) -> Option<(String, Vec<(String, String)>, &str)> {
    let mut quoted = false;
    let colon = line.char_indices().find(|&(_, c)| {
        if c == '"' {
            quoted = !quoted;
        }
        c == ':' && !quoted
    })?;
    let (head, value) = (&line[..colon.0], &line[colon.0 + 1..]);
    let mut parts = head.split(';');
    let name = parts.next()?.trim().to_ascii_uppercase();
    let params = parts
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_uppercase(), v.trim().trim_matches('"').to_string()))
        .collect();
    Some((name, params, value))
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push(' '),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn date(text: &str) -> Option<i64> {
    if text.len() < 8 || !text.is_char_boundary(8) {
        return None;
    }
    let y = text[0..4].parse().ok()?;
    let m = text[4..6].parse().ok()?;
    let d = text[6..8].parse().ok()?;
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

/// `20261210T090000Z`, `20261210T090000` or `20261210`.
fn when(value: &str, params: &[(String, String)]) -> Option<When> {
    let value = value.trim();
    let day = date(value)?;
    let Some(time) = value.get(8..).and_then(|t| t.strip_prefix('T')) else {
        return Some(When::Date(day));
    };
    let (time, utc) = match time.strip_suffix('Z') {
        Some(t) => (t, true),
        None => (time, false),
    };
    let field = |i: usize| time.get(i..i + 2).and_then(|f| f.parse::<u32>().ok());
    let second = field(0)? * 3600 + field(2)? * 60 + field(4).unwrap_or(0);
    let wall = Wall { day, second };
    let zone = params.iter().find(|(k, _)| k == "TZID").map(|(_, v)| v.clone());
    Some(match (utc, zone) {
        (true, _) => When::Utc(wall),
        (false, Some(zone)) => When::Zoned(zone, wall),
        (false, None) => When::Floating(wall),
    })
}

/// `PT1H30M`, `P1D`, `-PT15M`: seconds.
fn duration(text: &str) -> Option<i64> {
    let (sign, text) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let text = text.strip_prefix('P')?;
    let (mut total, mut number) = (0i64, String::new());
    for c in text.chars() {
        match c {
            '0'..='9' => number.push(c),
            'T' => {}
            unit => {
                let n: i64 = number.parse().ok()?;
                number.clear();
                total += n * match unit {
                    'W' => 604_800,
                    'D' => 86_400,
                    'H' => 3_600,
                    'M' => 60,
                    'S' => 1,
                    _ => return None,
                };
            }
        }
    }
    Some(sign * total)
}

fn events(text: &str, shape: &mut Shape) -> Vec<Event> {
    let mut out = Vec::new();
    let mut current: Option<Event> = None;
    let mut depth = 0usize;
    for line in lines(text) {
        let Some((name, params, value)) = split(&line) else { continue };
        match (name.as_str(), value.trim().to_ascii_uppercase().as_str()) {
            ("BEGIN", "VEVENT") => {
                current = Some(Event::default());
                depth = 0;
                continue;
            }
            ("END", "VEVENT") => {
                if let Some(event) = current.take() {
                    out.push(event);
                }
                continue;
            }
            ("BEGIN", _) if current.is_some() => depth += 1,
            ("END", _) if current.is_some() => depth = depth.saturating_sub(1),
            _ => {}
        }
        // An alarm's lines inside the event are not the event's.
        let Some(event) = current.as_mut().filter(|_| depth == 0) else { continue };
        let zone = params.iter().find(|(k, _)| k == "TZID").map(|(_, v)| v.clone());
        if let Some(zone) = zone {
            shape.zones.insert(zone);
        }
        match name.as_str() {
            "UID" => event.uid = value.trim().to_string(),
            "SUMMARY" => event.title = unescape(value).trim().to_string(),
            "DTSTART" => event.start = when(value, &params),
            "DTEND" => event.end = when(value, &params),
            "DURATION" => event.duration = duration(value.trim()),
            "RRULE" => event.rule = Some(value.trim().to_string()),
            "EXDATE" => event.except.extend(value.split(',').filter_map(|v| when(v, &params))),
            "RECURRENCE-ID" => event.replaces = when(value, &params),
            "STATUS" => event.cancelled = value.trim().eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, PartialEq)]
struct Rule {
    freq: Freq,
    interval: i64,
    count: Option<u32>,
    until: Option<When>,
    /// A weekday (0 Monday) with its place in the month: 2 the second, -1
    /// the last, 0 every.
    by_day: Vec<(i32, u32)>,
    by_month_day: Vec<i32>,
    by_month: Vec<u32>,
    week_start: u32,
}

fn weekday_of(text: &str) -> Option<u32> {
    ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|d| *d == text).map(|i| i as u32)
}

/// The rule, None when it asks for more than is understood here.
fn rule(text: &str) -> Option<Rule> {
    let mut rule = Rule {
        freq: Freq::Daily,
        interval: 1,
        count: None,
        until: None,
        by_day: Vec::new(),
        by_month_day: Vec::new(),
        by_month: Vec::new(),
        week_start: 0,
    };
    let mut freq = None;
    for part in text.split(';').filter(|p| !p.is_empty()) {
        let (key, value) = part.split_once('=')?;
        match key.to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = Some(match value {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return None,
                })
            }
            "INTERVAL" => rule.interval = value.parse().ok().filter(|&n: &i64| n > 0)?,
            "COUNT" => rule.count = Some(value.parse().ok()?),
            "UNTIL" => rule.until = Some(when(value, &[])?),
            "WKST" => rule.week_start = weekday_of(value)?,
            "BYDAY" => {
                for day in value.split(',') {
                    let split = day.len().checked_sub(2)?;
                    let (place, name) = day.split_at(split);
                    let place = if place.is_empty() { 0 } else { place.trim_start_matches('+').parse().ok()? };
                    rule.by_day.push((place, weekday_of(name)?));
                }
            }
            "BYMONTHDAY" => {
                for n in value.split(',') {
                    rule.by_month_day.push(n.parse().ok().filter(|&n: &i32| n != 0 && n.abs() <= 31)?);
                }
            }
            "BYMONTH" => {
                for n in value.split(',') {
                    rule.by_month.push(n.parse().ok().filter(|n| (1..=12).contains(n))?);
                }
            }
            _ => return None,
        }
    }
    rule.freq = freq?;
    // A place in the month only means something to a monthly rule, or a
    // yearly one by its months.
    let placed = rule.by_day.iter().any(|&(place, _)| place != 0);
    if placed && (matches!(rule.freq, Freq::Daily | Freq::Weekly) || rule.freq == Freq::Yearly && rule.by_month.is_empty()) {
        return None;
    }
    Some(rule)
}

/// The days of month `m` the rule picks, in order; `dom` is the start's day.
fn month_days(y: i64, m: u32, rule: &Rule, dom: u32) -> Vec<i64> {
    let first = days_from_civil(y, m, 1);
    let len = days_in_month(y, m);
    let mut days: Vec<u32> = if !rule.by_month_day.is_empty() {
        rule.by_month_day
            .iter()
            .filter_map(|&n| {
                let d = if n > 0 { n } else { len as i32 + 1 + n };
                (1..=len as i32).contains(&d).then_some(d as u32)
            })
            .filter(|&d| rule.by_day.is_empty() || rule.by_day.iter().any(|&(_, w)| weekday(first + d as i64 - 1) == w))
            .collect()
    } else if !rule.by_day.is_empty() {
        let mut days = Vec::new();
        for &(place, w) in &rule.by_day {
            let all: Vec<u32> = (1..=len).filter(|&d| weekday(first + d as i64 - 1) == w).collect();
            match place {
                0 => days.extend(all),
                p if p > 0 => days.extend(all.get(p as usize - 1)),
                p => days.extend(all.len().checked_sub(p.unsigned_abs() as usize).and_then(|i| all.get(i))),
            }
        }
        days
    } else if dom <= len {
        vec![dom]
    } else {
        Vec::new()
    };
    days.sort_unstable();
    days.dedup();
    days.into_iter().map(|d| first + d as i64 - 1).collect()
}

/// The series' starts from `first_day` up to `last_day`, on its own clock.
/// Earlier ones are only counted (for COUNT), not turned into UTC: a daily
/// series of years would cost a zone lookup per day at every fetch.
fn unroll(
    start: Wall,
    rule: &Rule,
    until: Option<i64>,
    (first_day, last_day): (i64, i64),
    mut utc: impl FnMut(Wall) -> i64,
) -> Vec<Wall> {
    let (y0, m0, d0) = civil_from_days(start.day);
    let mut out = Vec::new();
    let mut counted = 0u32;
    for k in 0i64..100_000 {
        let step = k * rule.interval;
        let days: Vec<i64> = match rule.freq {
            Freq::Daily => vec![start.day + step],
            Freq::Weekly => {
                let week = start.day - ((weekday(start.day) + 7 - rule.week_start) % 7) as i64 + step * 7;
                let picked = |d: i64| {
                    if rule.by_day.is_empty() {
                        weekday(d) == weekday(start.day)
                    } else {
                        rule.by_day.iter().any(|&(_, w)| w == weekday(d))
                    }
                };
                (week..week + 7).filter(|&d| picked(d)).collect()
            }
            Freq::Monthly => {
                let index = y0 * 12 + m0 as i64 - 1 + step;
                month_days(index.div_euclid(12), index.rem_euclid(12) as u32 + 1, rule, d0)
            }
            Freq::Yearly => {
                let y = y0 + step;
                let months = if rule.by_month.is_empty() { vec![m0] } else { rule.by_month.clone() };
                let mut days: Vec<i64> = months.iter().flat_map(|&m| month_days(y, m, rule, d0)).collect();
                days.sort_unstable();
                days
            }
        };
        let period_start = match rule.freq {
            Freq::Daily => start.day + step,
            Freq::Weekly => start.day + step * 7 - 6,
            Freq::Monthly => start.day + step * 28 - 31,
            Freq::Yearly => start.day + step * 365 - 366,
        };
        if period_start > last_day {
            break;
        }
        for day in days {
            if day < start.day {
                continue;
            }
            let month = civil_from_days(day).1;
            if !rule.by_month.is_empty() && rule.freq != Freq::Yearly && !rule.by_month.contains(&month) {
                continue;
            }
            if rule.freq == Freq::Daily && !rule.by_day.is_empty() && !rule.by_day.iter().any(|&(_, w)| w == weekday(day)) {
                continue;
            }
            let wall = Wall { day, second: start.second };
            // Before the days asked for, the end is told by the day alone:
            // the exact moment only matters around it.
            let past_end = match until {
                Some(until) if day < first_day => day > until.div_euclid(86_400) + 1,
                Some(until) => utc(wall) > until,
                None => false,
            };
            if past_end {
                return out;
            }
            counted += 1;
            if rule.count.is_some_and(|count| counted > count) {
                return out;
            }
            if day > last_day {
                return out;
            }
            if day >= first_day {
                out.push(wall);
            }
        }
    }
    out
}

/// The appointments in `text` that end after `from` and start before `to`
/// (seconds since 1970, UTC), soonest first. Whole-day entries and
/// cancelled ones are left out.
pub fn appointments(text: &str, from: i64, to: i64, zones: &mut Zones) -> (Vec<Appointment>, Shape) {
    let mut shape = Shape::default();
    let events = events(text, &mut shape);
    shape.events = events.len();
    // Single changes to a series, by the series and the start they replace.
    let mut replaced: HashMap<(String, i64), ()> = HashMap::new();
    for event in events.iter().filter(|e| e.replaces.is_some()) {
        let start = event.replaces.as_ref().map(|w| w.utc(zones)).unwrap_or_default();
        replaced.insert((event.uid.clone(), start), ());
    }
    let mut out = Vec::new();
    // Two days either side: enough for any zone's difference to UTC.
    let days = (from.div_euclid(86_400) - 2, to.div_euclid(86_400) + 2);
    for event in &events {
        let Some(start) = &event.start else { continue };
        if event.cancelled || matches!(start, When::Date(_)) {
            continue;
        }
        let first = start.utc(zones);
        let length = match (&event.end, event.duration) {
            (Some(end), _) => end.utc(zones) - first,
            (None, Some(d)) => d,
            (None, None) => 0,
        };
        let mut push = |begin: i64| {
            if begin < to && begin + length.max(0) > from || begin >= from && begin < to {
                out.push(Appointment { title: event.title.clone(), start: begin, end: begin + length.max(0) });
            }
        };
        let Some(text) = &event.rule else {
            push(first);
            continue;
        };
        shape.series += 1;
        let Some(rule) = rule(text) else {
            shape.skipped += 1;
            continue;
        };
        let zone = start.zone().to_string();
        let until = match &rule.until {
            // A date as the end: the whole of that day.
            Some(When::Date(day)) => Some(at(&zone, Wall { day: day + 1, second: 0 }, zones) - 1),
            Some(other) => Some(other.utc(zones)),
            None => None,
        };
        let walls = unroll(start.wall(), &rule, until, days, |wall| at(&zone, wall, zones));
        let except: Vec<i64> = event.except.iter().map(|w| w.utc(zones)).collect();
        for wall in walls {
            let begin = at(&zone, wall, zones);
            if except.contains(&begin) || replaced.contains_key(&(event.uid.clone(), begin)) {
                continue;
            }
            push(begin);
        }
    }
    out.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.title.cmp(&b.title)));
    out.dedup();
    (out, shape)
}

/// An appointment's title for the island: "Termin" for one without, and one
/// longer than `max` characters cut, so what stands after it still shows.
pub fn short_title(title: &str, max: usize) -> String {
    let title = title.trim();
    if title.is_empty() {
        return "Termin".into();
    }
    if title.chars().count() <= max {
        return title.to_string();
    }
    let cut: String = title.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// What the folded island says about the appointments at `now`: the one
/// starting within `AHEAD_MIN` minutes or begun less than `NOW_MIN` ago,
/// with the minutes left (0 once begun).
pub fn soon(list: &[Appointment], now: i64) -> Option<(&Appointment, i64)> {
    list.iter()
        .filter(|a| a.start - now <= AHEAD_MIN * 60 && now - a.start < NOW_MIN * 60)
        .min_by_key(|a| (a.start - now).abs())
        .map(|a| (a, ((a.start - now).max(0) + 59) / 60))
}

/// The ones still to come or under way, soonest first: the open island's list.
pub fn ahead(list: &[Appointment], now: i64) -> impl Iterator<Item = &Appointment> {
    list.iter().filter(move |a| a.end.max(a.start + 60) > now)
}

// ---- Windows: the web and the zones ----

use windows::Foundation::Uri;
use windows::Storage::Streams::DataReader;
use windows::Web::Http::Filters::{HttpBaseProtocolFilter, HttpCacheReadBehavior};
use windows::Web::Http::HttpClient;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::HSTRING;
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::Time::{
    DYNAMIC_TIME_ZONE_INFORMATION, EnumDynamicTimeZoneInformation, GetDynamicTimeZoneInformation,
    SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTimeEx,
};

/// The link as it is fetched: Outlook also hands it out as `webcal://`.
pub fn web_link(link: &str) -> Option<String> {
    let link = link.trim();
    let rest = link
        .strip_prefix("webcal://")
        .or_else(|| link.strip_prefix("webcals://"))
        .map(|r| format!("https://{r}"))
        .or_else(|| (link.starts_with("https://") || link.starts_with("http://")).then(|| link.to_string()))?;
    (!rest.contains(char::is_whitespace) && rest.len() > 12).then_some(rest)
}

/// The link's host, all of it the log and the settings may show.
pub fn host(link: &str) -> String {
    let rest = link.split_once("://").map(|(_, r)| r).unwrap_or(link);
    rest.split(['/', '?', '#']).next().unwrap_or_default().to_string()
}

/// What `fetch` says when the link answers with something else.
pub const NOT_A_CALENDAR: &str = "no calendar at the link";

/// The calendar's text. Blocks: call it from a thread of its own.
pub fn fetch(link: &str) -> Result<String, String> {
    let link = web_link(link).ok_or("kein Link")?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let client = (|| -> windows::core::Result<HttpClient> {
        // Always the calendar as it is now, never a copy Windows kept.
        let filter = HttpBaseProtocolFilter::new()?;
        filter.CacheControl()?.SetReadBehavior(HttpCacheReadBehavior::NoCache)?;
        HttpClient::Create(&filter)
    })()
    .map_err(|e| format!("no web client: {e}"))?;
    let uri = Uri::CreateUri(&HSTRING::from(link)).map_err(|e| e.to_string())?;
    let buffer = client.GetBufferAsync(&uri).and_then(|op| op.join()).map_err(|e| e.message().to_string())?;
    let mut bytes = vec![0u8; buffer.Length().map_err(|e| e.to_string())? as usize];
    DataReader::FromBuffer(&buffer).and_then(|r| r.ReadBytes(&mut bytes)).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if !text.trim_start_matches('\u{feff}').trim_start().starts_with("BEGIN:VCALENDAR") {
        return Err(NOT_A_CALENDAR.into());
    }
    Ok(text)
}

fn wide(text: &[u16]) -> String {
    String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())])
}

fn system_time(wall: Wall) -> SYSTEMTIME {
    let (y, m, d) = civil_from_days(wall.day);
    SYSTEMTIME {
        wYear: y as u16,
        wMonth: m as u16,
        wDayOfWeek: 0,
        wDay: d as u16,
        wHour: (wall.second / 3600) as u16,
        wMinute: (wall.second / 60 % 60) as u16,
        wSecond: (wall.second % 60) as u16,
        wMilliseconds: 0,
    }
}

fn wall_of(time: &SYSTEMTIME) -> Wall {
    Wall {
        day: days_from_civil(time.wYear as i64, time.wMonth as u32, time.wDay as u32),
        second: time.wHour as u32 * 3600 + time.wMinute as u32 * 60 + time.wSecond as u32,
    }
}

/// Windows' zones by their names, looked up once each.
#[derive(Default)]
pub struct WindowsZones {
    found: HashMap<String, Option<DYNAMIC_TIME_ZONE_INFORMATION>>,
    /// Names Windows does not know; read as this computer's zone.
    pub unknown: BTreeSet<String>,
}

impl WindowsZones {
    fn find(name: &str) -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
        for index in 0.. {
            let mut info: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
            if unsafe { EnumDynamicTimeZoneInformation(index, &mut info) } != 0 {
                return None;
            }
            if wide(&info.TimeZoneKeyName).eq_ignore_ascii_case(name) || wide(&info.StandardName).eq_ignore_ascii_case(name) {
                return Some(info);
            }
        }
        None
    }

    pub fn utc(&mut self, zone: &str, wall: Wall) -> i64 {
        let info = if zone.is_empty() {
            None
        } else {
            *self.found.entry(zone.to_string()).or_insert_with(|| Self::find(zone))
        };
        let info = info.unwrap_or_else(|| {
            if !zone.is_empty() {
                self.unknown.insert(zone.to_string());
            }
            let mut here: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
            unsafe { GetDynamicTimeZoneInformation(&mut here) };
            here
        });
        let local = system_time(wall);
        let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
        if unsafe { TzSpecificLocalTimeToSystemTimeEx(&info, &local, &mut utc) } == 0 {
            return wall.seconds();
        }
        wall_of(&utc).seconds()
    }
}

/// Seconds since 1970 in UTC as this computer's clock shows them.
pub fn local(utc: i64) -> Wall {
    let wall = Wall { day: utc.div_euclid(86_400), second: utc.rem_euclid(86_400) as u32 };
    let from = system_time(wall);
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &from, &mut local) } == 0 {
        return wall;
    }
    wall_of(&local)
}

/// Now, in seconds since 1970, UTC.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Berlin as a fixed rule: summer time from the last Sunday in March to
    /// the last Sunday in October, at 02:00 local.
    fn berlin(zone: &str, wall: Wall) -> i64 {
        let (y, _, _) = civil_from_days(wall.day);
        let last_sunday = |m: u32| {
            let end = days_from_civil(y, m, days_in_month(y, m));
            end - ((weekday(end) + 1) % 7) as i64
        };
        let summer = Wall { day: last_sunday(3), second: 7200 } <= wall && wall < Wall { day: last_sunday(10), second: 10800 };
        assert!(zone.is_empty() || zone == "W. Europe Standard Time", "{zone}");
        wall.seconds() - if summer { 7200 } else { 3600 }
    }

    fn utc(y: i64, m: u32, d: u32, h: u32, min: u32) -> i64 {
        days_from_civil(y, m, d) * 86_400 + (h * 3600 + min * 60) as i64
    }

    fn read(text: &str, from: i64, to: i64) -> Vec<(String, i64)> {
        let (list, _) = appointments(text, from, to, &mut berlin);
        list.into_iter().map(|a| (a.title, a.start)).collect()
    }

    fn calendar(events: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{events}END:VCALENDAR\r\n")
    }

    const Z: &str = "TZID=W. Europe Standard Time";

    #[test]
    fn days_count_as_the_calendar_does() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 10)), (2026, 12, 10));
        assert_eq!(weekday(days_from_civil(2026, 12, 10)), 3);
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
    }

    #[test]
    fn a_single_appointment_with_folded_and_escaped_text() {
        let ics = calendar(&format!(
            "BEGIN:VEVENT\r\nUID:1\r\nSUMMARY:Abstimmung\\, Team \r\n Nord\r\nDTSTART;{Z}:20261210T093000\r\nDTEND;{Z}:20261210T100000\r\nEND:VEVENT\r\n"
        ));
        let (list, shape) = appointments(&ics, utc(2026, 12, 10, 0, 0), utc(2026, 12, 12, 0, 0), &mut berlin);
        assert_eq!(list, [Appointment { title: "Abstimmung, Team Nord".into(), start: utc(2026, 12, 10, 8, 30), end: utc(2026, 12, 10, 9, 0) }]);
        assert_eq!(shape.zones.into_iter().collect::<Vec<_>>(), ["W. Europe Standard Time"]);
    }

    #[test]
    fn utc_whole_days_alarms_and_cancelled() {
        let ics = calendar(
            "BEGIN:VEVENT\r\nUID:1\r\nSUMMARY:Utc\r\nDTSTART:20261210T120000Z\r\nDURATION:PT30M\r\n\
             BEGIN:VALARM\r\nSUMMARY:Alarm\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:2\r\nSUMMARY:Urlaub\r\nDTSTART;VALUE=DATE:20261210\r\nDTEND;VALUE=DATE:20261211\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:3\r\nSUMMARY:Abgesagt\r\nSTATUS:CANCELLED\r\nDTSTART:20261210T130000Z\r\nEND:VEVENT\r\n",
        );
        assert_eq!(read(&ics, utc(2026, 12, 10, 0, 0), utc(2026, 12, 11, 0, 0)), [("Utc".to_string(), utc(2026, 12, 10, 12, 0))]);
    }

    #[test]
    fn a_weekly_series_keeps_its_hour_across_summer_time() {
        let ics = calendar(&format!(
            "BEGIN:VEVENT\r\nUID:d\r\nSUMMARY:Daily\r\nDTSTART;{Z}:20260302T090000\r\nDTEND;{Z}:20260302T091500\r\n\
             RRULE:FREQ=WEEKLY;BYDAY=MO,WE;WKST=MO\r\nEND:VEVENT\r\n"
        ));
        // Winter: 09:00 is 08:00 UTC; summer: 07:00 UTC.
        assert_eq!(read(&ics, utc(2026, 3, 23, 0, 0), utc(2026, 3, 24, 0, 0)), [("Daily".to_string(), utc(2026, 3, 23, 8, 0))]);
        assert_eq!(read(&ics, utc(2026, 4, 1, 0, 0), utc(2026, 4, 2, 0, 0)), [("Daily".to_string(), utc(2026, 4, 1, 7, 0))]);
        assert!(read(&ics, utc(2026, 4, 2, 0, 0), utc(2026, 4, 6, 0, 0)).is_empty());
    }

    #[test]
    fn exceptions_and_moved_occurrences() {
        let ics = calendar(&format!(
            "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Sync\r\nDTSTART;{Z}:20261201T140000\r\nDTEND;{Z}:20261201T143000\r\n\
             RRULE:FREQ=DAILY;COUNT=10\r\nEXDATE;{Z}:20261203T140000\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Sync (später)\r\nRECURRENCE-ID;{Z}:20261204T140000\r\n\
             DTSTART;{Z}:20261204T160000\r\nDTEND;{Z}:20261204T163000\r\nEND:VEVENT\r\n"
        ));
        let got = read(&ics, utc(2026, 12, 3, 0, 0), utc(2026, 12, 5, 0, 0));
        assert_eq!(got, [("Sync (später)".to_string(), utc(2026, 12, 4, 15, 0))]);
        // COUNT=10: the 10th is on the 10th, none on the 11th.
        assert_eq!(read(&ics, utc(2026, 12, 10, 0, 0), utc(2026, 12, 12, 0, 0)).len(), 1);
    }

    #[test]
    fn monthly_on_the_second_tuesday_and_the_last_friday() {
        let ics = calendar(&format!(
            "BEGIN:VEVENT\r\nUID:m\r\nSUMMARY:Review\r\nDTSTART;{Z}:20260113T100000\r\nDTEND;{Z}:20260113T110000\r\n\
             RRULE:FREQ=MONTHLY;BYDAY=2TU\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:f\r\nSUMMARY:Monatsende\r\nDTSTART;{Z}:20260130T150000\r\nDTEND;{Z}:20260130T160000\r\n\
             RRULE:FREQ=MONTHLY;BYDAY=-1FR;UNTIL=20261231T230000Z\r\nEND:VEVENT\r\n"
        ));
        let got = read(&ics, utc(2026, 12, 1, 0, 0), utc(2027, 1, 1, 0, 0));
        assert_eq!(got, [("Review".to_string(), utc(2026, 12, 8, 9, 0)), ("Monatsende".to_string(), utc(2026, 12, 25, 14, 0))]);
        assert_eq!(read(&ics, utc(2027, 1, 20, 0, 0), utc(2027, 2, 1, 0, 0)), []);
    }

    #[test]
    fn every_other_week_and_yearly() {
        let ics = calendar(&format!(
            "BEGIN:VEVENT\r\nUID:w\r\nSUMMARY:Sprint\r\nDTSTART;{Z}:20261130T100000\r\nDTEND;{Z}:20261130T110000\r\n\
             RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO;WKST=MO\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:y\r\nSUMMARY:Jahrestag\r\nDTSTART;{Z}:20201210T120000\r\nDTEND;{Z}:20201210T130000\r\n\
             RRULE:FREQ=YEARLY;BYMONTH=12;BYMONTHDAY=10\r\nEND:VEVENT\r\n"
        ));
        let got = read(&ics, utc(2026, 12, 7, 0, 0), utc(2026, 12, 15, 0, 0));
        assert_eq!(got, [("Jahrestag".to_string(), utc(2026, 12, 10, 11, 0)), ("Sprint".to_string(), utc(2026, 12, 14, 9, 0))]);
    }

    #[test]
    fn a_rule_not_understood_is_left_out() {
        let ics = calendar(&format!(
            "BEGIN:VEVENT\r\nUID:x\r\nSUMMARY:Werktag\r\nDTSTART;{Z}:20261201T090000\r\n\
             RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1\r\nEND:VEVENT\r\n"
        ));
        let (list, shape) = appointments(&ics, utc(2026, 12, 1, 0, 0), utc(2027, 1, 1, 0, 0), &mut berlin);
        assert!(list.is_empty());
        assert_eq!((shape.series, shape.skipped), (1, 1));
    }

    #[test]
    fn soon_names_the_next_ten_minutes_and_the_first_five() {
        let a = |title: &str, start: i64| Appointment { title: title.into(), start, end: start + 1800 };
        let list = [a("Daily", 10_000), a("Review", 20_000)];
        assert_eq!(soon(&list, 10_000 - 601), None);
        assert_eq!(soon(&list, 10_000 - 600).map(|(a, m)| (a.title.as_str(), m)), Some(("Daily", 10)));
        assert_eq!(soon(&list, 10_000 - 61).map(|(_, m)| m), Some(2));
        assert_eq!(soon(&list, 10_000 + 299).map(|(_, m)| m), Some(0));
        assert_eq!(soon(&list, 10_000 + 300), None);
        assert_eq!(ahead(&list, 10_000 + 1800).map(|a| a.title.as_str()).collect::<Vec<_>>(), ["Review"]);
    }

    #[test]
    fn titles_for_the_island() {
        assert_eq!(short_title("  ", 16), "Termin");
        assert_eq!(short_title("Daily", 16), "Daily");
        assert_eq!(short_title("Quartalsplanung Vertrieb und Marketing Nord", 16), "Quartalsplanung…");
    }

    #[test]
    fn a_series_of_years_counts_from_its_start() {
        // Daily since 2020, ending in 2026.
        let ics = calendar(&format!(
            "BEGIN:VEVENT\r\nUID:o\r\nSUMMARY:Alt\r\nDTSTART;{Z}:20200101T080000\r\nDTEND;{Z}:20200101T081500\r\n\
             RRULE:FREQ=DAILY;COUNT=2536\r\nEND:VEVENT\r\n"
        ));
        // 2020-01-01 + 2535 days = 2026-12-10, the 2536th and last.
        assert_eq!(read(&ics, utc(2026, 12, 10, 0, 0), utc(2026, 12, 11, 0, 0)), [("Alt".to_string(), utc(2026, 12, 10, 7, 0))]);
        assert!(read(&ics, utc(2026, 12, 11, 0, 0), utc(2026, 12, 12, 0, 0)).is_empty());
    }

    #[test]
    fn links_and_hosts() {
        assert_eq!(web_link(" webcal://outlook.office365.com/owa/calendar/a/b/calendar.ics ").as_deref(), Some("https://outlook.office365.com/owa/calendar/a/b/calendar.ics"));
        assert_eq!(web_link("kein link"), None);
        assert_eq!(host("https://outlook.office365.com/owa/calendar/a/b/calendar.ics"), "outlook.office365.com");
    }
}
