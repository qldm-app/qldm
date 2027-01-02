//! Formatting of sizes, speeds, times and messages.

use qldm_language::{n, t};
use std::path::PathBuf;

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use qldm_ipc::torrent::{Link, Sharing};
use qldm_ipc::{Download, State, video};

const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

fn unit_of(bytes: u64) -> usize {
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    unit
}

fn digits(bytes: u64, unit: usize) -> String {
    let value = bytes as f64 / 1024f64.powi(unit as i32);
    match value {
        _ if unit == 0 => format!("{value:.0}"),
        v if v < 9.995 => format!("{v:.2}"),
        v if v < 99.95 => format!("{v:.1}"),
        v => format!("{v:.0}"),
    }
}

pub fn size(bytes: u64) -> String {
    let unit = unit_of(bytes);
    format!("{} {}", digits(bytes, unit), UNITS[unit])
}

pub fn part_of(done: u64, total: u64) -> String {
    let (a, b) = (unit_of(done), unit_of(total));
    if a == b || done == 0 {
        t!("{} of {}", digits(done, b), size(total))
    } else {
        t!("{} of {}", size(done), size(total))
    }
}

pub fn speed_parts(bytes: u64) -> (String, String) {
    let unit = unit_of(bytes).max(1);
    let value = bytes as f64 / 1024f64.powi(unit as i32);
    let number = if value < 9.95 {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    };
    (number, format!("{}/s", UNITS[unit]))
}

pub use qldm_language::number;

pub fn speed(bytes: u64) -> String {
    let (number, unit) = speed_parts(bytes);
    format!("{number} {unit}")
}

pub fn duration(seconds: f64) -> String {
    let s = seconds;
    match s {
        _ if s < 59.5 => t!("{:.0} s", s.max(1.0)),
        _ if s < 3570.0 => t!("{:.0} min", s / 60.0),
        _ if s < 86400.0 => {
            let minutes = (s / 60.0).round() as u64;
            match minutes % 60 {
                0 => t!("{} h", minutes / 60),
                m => t!("{} h {m} min", minutes / 60),
            }
        }
        _ => n!((s / 86400.0).round().max(2.0), "1 day", "{n} days"),
    }
}

/// The seconds as `duration` shows them.
pub fn rounded(seconds: f64) -> f64 {
    match seconds {
        s if s < 59.5 => s.max(1.0).round(),
        s => (s / 60.0).round() * 60.0,
    }
}

/// Joins texts to a list in the direction of the language.
pub fn list<const N: usize>(parts: [&str; N]) -> String {
    let parts = parts.into_iter().filter(|p| !p.is_empty());
    let joined = parts.map(str::to_owned).reduce(|all, part| t!("{all}, {part}"));
    joined.unwrap_or_default()
}

/// Words that differ between the systems.
pub fn by_system(windows: &'static str, linux: &'static str) -> &'static str {
    if cfg!(windows) { windows } else { linux }
}

pub fn clock(seconds: f64) -> String {
    let s = seconds.round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn now() -> i64 {
    Timestamp::now().as_second()
}

fn local(seconds: i64) -> ZonedDateTime {
    let at = Timestamp::from_second(seconds).unwrap_or(Timestamp::UNIX_EPOCH);
    at.to_zoned_datetime(TimeZone::system())
}

pub fn time(seconds: i64) -> String {
    local(seconds).strftime("%H:%M").to_string()
}

pub fn days_ago(seconds: i64, now: i64) -> i64 {
    let (then, now) = (local(seconds).date(), local(now).date());
    then.until(now).map_or(0, |span| span.get_days().into())
}

pub fn day(seconds: i64, now: i64) -> String {
    let then = local(seconds);
    match days_ago(seconds, now) {
        i64::MIN..=0 => t!("Today").into(),
        1 => t!("Yesterday").into(),
        2..=6 => weekday(then.weekday().to_monday_zero_offset()).into(),
        _ if then.year() == local(now).year() => date(then.day(), then.month()),
        _ => t!("{day} {year}", day = date(then.day(), then.month()), year = then.year()),
    }
}

/// The day of the week, counted from Monday
pub fn weekday(day: i8) -> &'static str {
    match day {
        0 => t!("Monday"),
        1 => t!("Tuesday"),
        2 => t!("Wednesday"),
        3 => t!("Thursday"),
        4 => t!("Friday"),
        5 => t!("Saturday"),
        _ => t!("Sunday"),
    }
}

pub fn short_weekday(day: i8) -> &'static str {
    match day {
        0 => t!("Mon"),
        1 => t!("Tue"),
        2 => t!("Wed"),
        3 => t!("Thu"),
        4 => t!("Fri"),
        5 => t!("Sat"),
        _ => t!("Sun"),
    }
}

/// The day of the week from Monday, and the minute of the day
pub fn minute_of_week() -> (usize, u16) {
    let now = local(now());
    let day = now.weekday().to_monday_zero_offset() as usize;
    (day, now.hour() as u16 * 60 + now.minute() as u16)
}

/// Local days since 1970-01-01, as in the statistics
pub fn today() -> i32 {
    let start = jiff::civil::date(1970, 1, 1);
    let span = local(now()).date().since(start);
    span.map_or(0, |span| span.get_days())
}

fn date_of(day: i32) -> jiff::civil::Date {
    let days = jiff::Span::new().try_days(day).unwrap_or_default();
    jiff::civil::date(1970, 1, 1).saturating_add(days)
}

pub fn weekday_of(day: i32) -> i8 {
    date_of(day).weekday().to_monday_zero_offset()
}

/// Months since January 1970
pub fn month_of(day: i32) -> i32 {
    let date = date_of(day);
    (i32::from(date.year()) - 1970) * 12 + i32::from(date.month()) - 1
}

pub fn first_of_month(month: i32) -> i32 {
    let (year, month) = (1970 + month.div_euclid(12), month.rem_euclid(12) + 1);
    let first = jiff::civil::date(year as i16, month as i8, 1);
    first
        .since(jiff::civil::date(1970, 1, 1))
        .map_or(0, |span| span.get_days())
}

/// Such as `3 December`
pub fn day_name(day: i32) -> String {
    let there = date_of(day);
    date(there.day(), there.month())
}

/// Such as `3 Dec`
pub fn short_day(day: i32) -> String {
    format!("{} {}", date_of(day).day(), short_month(month_of(day)))
}

pub fn short_month(month: i32) -> String {
    let name = match month.rem_euclid(12) {
        0 => t!("Jan"),
        1 => t!("Feb"),
        2 => t!("Mar"),
        3 => t!("Apr"),
        4 => t!("May"),
        5 => t!("Jun"),
        6 => t!("Jul"),
        7 => t!("Aug"),
        8 => t!("Sep"),
        9 => t!("Oct"),
        10 => t!("Nov"),
        _ => t!("Dec"),
    };
    name.into()
}

pub fn month_name(month: i32) -> String {
    format!("{} {}", short_month(month), 1970 + month.div_euclid(12))
}

fn date(day: i8, month: i8) -> String {
    match month {
        1 => t!("{day} January"),
        2 => t!("{day} February"),
        3 => t!("{day} March"),
        4 => t!("{day} April"),
        5 => t!("{day} May"),
        6 => t!("{day} June"),
        7 => t!("{day} July"),
        8 => t!("{day} August"),
        9 => t!("{day} September"),
        10 => t!("{day} October"),
        11 => t!("{day} November"),
        _ => t!("{day} December"),
    }
}

pub fn when(seconds: i64, now: i64) -> String {
    match days_ago(seconds, now) {
        0 => time(seconds),
        1 => t!("yesterday {}", time(seconds)),
        _ => format!("{} {}", day(seconds, now), time(seconds)),
    }
}

/// The leading mark preserves the order of names with mixed text direction.
pub fn shown(name: &str) -> String {
    let safe = name.chars().filter(|c| !c.is_control());
    let safe = safe.filter(
        |c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'),
    );
    ['\u{200e}'].into_iter().chain(safe).collect()
}

pub fn extension(name: &str) -> String {
    let end = name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty());
    let end = end.map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let plain = (1..=8).contains(&end.len()) && end.bytes().all(|b| b.is_ascii_alphanumeric());
    if plain { end } else { String::new() }
}

pub fn stem_len(name: &str) -> usize {
    match extension(name).len() {
        0 => name.len(),
        n => name.len() - n - 1,
    }
}

fn unescaped(text: &str) -> String {
    let (bytes, mut out, mut i) = (text.as_bytes(), Vec::new(), 0);
    while i < bytes.len() {
        let code = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        match code
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .filter(|_| bytes[i] == b'%')
        {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.into())
}

pub fn name(d: &Download) -> String {
    if let Some(torrent) = &d.torrent
        && torrent.folder
        && let Some(chosen) = d.to.as_ref().and_then(|t| t.name.clone())
    {
        return chosen;
    }
    let file = d
        .file
        .as_ref()
        .and_then(|f| f.file_name())
        .map(|n| n.to_string_lossy().into_owned());
    if let Some(chosen) = d.to.as_ref().and_then(|t| t.name.clone()) {
        let end = extension(file.as_deref().unwrap_or_default());
        return if end.is_empty() || extension(&chosen) == end {
            chosen
        } else {
            format!("{chosen}.{end}")
        };
    }
    if let Some(file) = file {
        return file;
    }
    if let (Some(title), true) = (&d.title, d.torrent.is_some()) {
        return title.clone();
    }
    if let Some(member) = d.video.as_ref().and_then(|w| w.member.as_ref()) {
        return member.file_name().to_owned();
    }
    if let (Some(title), Some(wish)) = (&d.title, &d.video) {
        return format!("{title}.{}", if wish.ext.is_empty() { "mp4" } else { &wish.ext });
    }
    if let Some(list) = &d.list {
        return format!("{}, {}", list.title, list.number);
    }
    name_in(&d.url)
}

/// The links in a text file, or in a file that another download manager has exported
pub fn links_of_file(bytes: &[u8]) -> Vec<String> {
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => {
            let units = rest.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b));
            String::from_utf16_lossy(&units.collect::<Vec<_>>())
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    let is_link = |word: &&str| {
        let word = word.to_ascii_lowercase();
        ["http://", "https://", "ftp://", "ftps://", "magnet:"]
            .iter()
            .any(|start| word.starts_with(start))
    };
    let mut found: Vec<String> = Vec::new();
    // Lines such as "referer: https://…" describe the link before them.
    for link in text.lines().filter_map(|l| l.split_whitespace().next().filter(is_link)) {
        if !found.iter().any(|f| f == link) {
            found.push(link.to_owned());
        }
    }
    found
}

/// Identifies a video regardless of additions to its address.
pub fn video_key(address: &str) -> &str {
    let is = |site: &str| host(address) == site || host(address).ends_with(&format!(".{site}"));
    let id = if is("youtube.com") {
        let query = address.split_once('?').map_or("", |(_, q)| q);
        query.split(['&', '#']).find_map(|p| p.strip_prefix("v="))
    } else if is("youtu.be") {
        address.rsplit('/').next().and_then(|p| p.split(['?', '#']).next())
    } else {
        None
    };
    id.filter(|id| !id.is_empty()).unwrap_or(address)
}

/// The address of the playlist that a YouTube address names, or the address itself.
pub fn list_address(address: &str) -> String {
    let query = address.split_once('?').map_or("", |(_, q)| q);
    match query.split(['&', '#']).find_map(|p| p.strip_prefix("list=")) {
        Some(list) if is_in_list(address) => format!("https://www.youtube.com/playlist?list={list}"),
        _ => address.into(),
    }
}

pub fn name_in(address: &str) -> String {
    if is_magnet(address) {
        let name = magnet_part(address, "dn").map(|n| unescaped(&n.replace('+', " ")));
        return name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
            let hash = magnet_hash(address).unwrap_or_default();
            t!("Torrent {}", hash.get(..8).unwrap_or_default())
        });
    }
    let path = address.split(['?', '#']).next().unwrap_or_default();
    match path.split('/').skip(3).filter(|p| !p.is_empty()).last() {
        Some(last) => unescaped(last),
        None => address.to_owned(),
    }
}

pub use qldm_ipc::video::is_page as is_video_page;

pub fn is_magnet(address: &str) -> bool {
    address.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("magnet:?"))
}

fn magnet_part<'a>(magnet: &'a str, name: &str) -> Option<&'a str> {
    let parts = magnet.get(8..)?.split('&').filter_map(|p| p.split_once('='));
    parts
        .into_iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|p| p.1)
}

pub fn magnet_hash(magnet: &str) -> Option<String> {
    let hash = magnet_part(magnet, "xt")?.rsplit(':').next()?;
    (hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
}

pub fn torrent_file(typed: &str) -> Option<PathBuf> {
    let path = PathBuf::from(typed.trim().trim_matches('"'));
    let ends = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("torrent"));
    (ends && path.is_absolute()).then_some(path)
}

pub fn is_torrent_file(d: &Download) -> bool {
    d.state == State::Done && d.torrent.is_none() && extension(&name(d)) == "torrent"
}

pub fn host(address: &str) -> String {
    if is_magnet(address) {
        return "torrent".into();
    }
    let rest = address.split_once("://").map_or(address, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    host.strip_prefix("www.").unwrap_or(host).to_owned()
}

pub fn source(d: &Download) -> String {
    let host = host(&d.url);
    let Some(wish) = d.video.as_ref().filter(|w| w.member.is_none()) else {
        return host;
    };
    let site = host.trim_start_matches("m.");
    match (wish.kind, wish.height) {
        (video::Kind::Audio, _) => t!("{site}, audio"),
        (_, Some(h)) => t!("{site}, {h}p"),
        _ => site.into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    Video,
    Music,
    Picture,
    Document,
    Program,
    Archive,
    Disc,
    Other,
}

impl Kind {
    pub fn of_download(d: &Download) -> Kind {
        match &d.torrent {
            Some(t) if t.folder => Kind::Folder,
            _ => Kind::of(&name(d)),
        }
    }

    pub const FILTERS: [Kind; 6] = [
        Kind::Video,
        Kind::Music,
        Kind::Picture,
        Kind::Document,
        Kind::Program,
        Kind::Archive,
    ];

    pub fn of(name: &str) -> Kind {
        match extension(name).as_str() {
            "mp4" | "mkv" | "webm" | "avi" | "mov" | "wmv" | "m4v" | "mpg" | "mpeg" | "flv" | "ts" => Kind::Video,
            "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "wma" => Kind::Music,
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff" | "heic" | "avif" | "psd" => {
                Kind::Picture
            }
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "txt" | "rtf"
            | "epub" | "csv" | "md" => Kind::Document,
            "exe" | "msi" | "msix" | "appx" | "apk" | "dmg" | "pkg" | "deb" | "rpm" | "appimage" => Kind::Program,
            "zip" | "7z" | "rar" | "gz" | "tgz" | "xz" | "bz2" | "zst" | "tar" | "cab" => Kind::Archive,
            "iso" | "img" => Kind::Disc,
            _ => Kind::Other,
        }
    }

    pub fn covers(self, other: Kind) -> bool {
        self == other || (self, other) == (Kind::Archive, Kind::Disc)
    }

    pub fn icon(self) -> &'static str {
        match self {
            Kind::Folder => "folder",
            Kind::Video => "film",
            Kind::Music => "note",
            Kind::Picture => "picture",
            Kind::Document => "doc",
            Kind::Program => "prog",
            Kind::Archive => "zip",
            Kind::Disc => "disc",
            Kind::Other => "file",
        }
    }

    pub fn many(self) -> &'static str {
        match self {
            Kind::Folder => t!("Folders"),
            Kind::Video => t!("Videos"),
            Kind::Music => t!("Music"),
            Kind::Picture => t!("Images"),
            Kind::Document => t!("Documents"),
            Kind::Program => t!("Programs"),
            Kind::Archive | Kind::Disc => t!("Archives"),
            Kind::Other => t!("Other files"),
        }
    }

    pub fn one(self, name: &str) -> String {
        let end = extension(name).to_ascii_uppercase();
        let plain = end.is_empty();
        let (alone, with_end) = match self {
            Kind::Disc => return t!("Disc image").into(),
            Kind::Folder => return t!("Folder").into(),
            Kind::Video => (t!("Video"), t!("{end} video")),
            Kind::Music => (t!("Audio"), t!("{end} audio")),
            Kind::Picture => (t!("Picture"), t!("{end} picture")),
            Kind::Document => (t!("Document"), t!("{end} document")),
            Kind::Program => (t!("Program"), t!("{end} program")),
            Kind::Archive => (t!("Archive"), t!("{end} archive")),
            Kind::Other => (t!("File"), t!("{end} file")),
        };
        if plain { alone.into() } else { with_end }
    }
}

pub fn left(d: &Download) -> Option<f64> {
    let rest = d.total?.checked_sub(d.done)?;
    (d.speed > 0 && rest > 0).then_some(rest as f64 / d.speed as f64)
}

pub fn progress(d: &Download) -> Option<f32> {
    if d.state == State::Done {
        return Some(1.0);
    }
    let total = d.total.filter(|t| *t > 0)?;
    Some((d.done as f64 / total as f64).min(1.0) as f32)
}

pub fn percent(d: &Download) -> Option<String> {
    progress(d)
        .map(|p| if d.done < d.total.unwrap_or(0) { p.min(0.99) } else { p })
        .map(|p| format!("{:.0} %", p * 100.0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remedy {
    Page,
    Retry,
    Folder,
    SignIn,
}

pub use qldm_ipc::basic;

/// Converts error messages of the daemon to a title and a remedy. Matches parts of the message text.
pub fn trouble(d: &Download) -> (String, Remedy) {
    let error = d.error.as_deref().unwrap_or(t!("Unknown error"));
    let low = error.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    let code = low
        .split_once("http ")
        .and_then(|(_, r)| r.get(..3)?.parse::<u16>().ok());
    let at = percent(d)
        .filter(|_| d.done > 0)
        .map(|p| t!(" at {p}"))
        .unwrap_or_default();
    let on = if d.done > 0 { t!(", then resume") } else { "" };
    match code {
        Some(401) => return (t!("The site requires a user name and password.").into(), Remedy::SignIn),
        Some(403) => {
            let why = t!("The link may have expired, or you need to sign in.");
            return (
                t!("Access denied{at}. {why} Get a new link from the source page{on}."),
                Remedy::Page,
            );
        }
        Some(404) => return (t!("File not found on the server.").into(), Remedy::Page),
        Some(410) => {
            return (
                t!("The link has expired{at}. Get a new one from the source page{on}."),
                Remedy::Page,
            );
        }
        _ => {}
    }
    if has(&["web page instead"]) {
        let why = t!("The link may have expired, or you need to sign in.");
        return (
            t!("The server sent a web page instead of the file. {why}"),
            Remedy::Page,
        );
    }
    if has(&[
        "host not found",
        "no such host",
        "os error 11001",
        "failed to lookup",
        "resolve",
    ]) {
        return (
            t!("Server not found. Check the address and your internet connection.").into(),
            Remedy::Retry,
        );
    }
    if has(&[
        "os error 112",
        "os error 28)",
        "not enough space",
        "not enough disk space",
        "disk full",
    ]) {
        return (
            t!("Not enough disk space. Free up space or choose another folder.").into(),
            Remedy::Folder,
        );
    }
    if has(&[
        "os error 5)",
        "os error 13)",
        "os error 19)",
        "access is denied",
        "permission denied",
        "write protected",
    ]) {
        return (
            t!("Cannot write to the folder. Choose another one.").into(),
            Remedy::Folder,
        );
    }
    if has(&["os error 2)", "os error 3)", "os error 21)"]) {
        return (
            t!("The folder or drive is not available. Reconnect it or choose another folder.").into(),
            Remedy::Folder,
        );
    }
    if has(&["sha-256"]) {
        return (t!("Checksum mismatch. The file was deleted.").into(), Remedy::Retry);
    }
    if has(&["timed out", "timeout", "connection", "os error 100", "os error 104"]) {
        return (t!("Connection lost{at}."), Remedy::Retry);
    }
    let mut text = error[..error.chars().next().map_or(0, char::len_utf8)].to_uppercase();
    text += &error[text.len().min(error.len())..];
    if !text.ends_with(['.', '!', '?']) {
        text.push('.');
    }
    (text, Remedy::Retry)
}

pub fn is_page(d: &Download) -> bool {
    let html = d
        .content_type
        .as_deref()
        .unwrap_or_default()
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("text/html");
    html && !matches!(
        extension(&name(d)).as_str(),
        "" | "htm" | "html" | "xhtml" | "php" | "asp" | "aspx" | "jsp"
    )
}

/// What a torrent waits for before it starts
pub fn torrent_wait(d: &Download) -> Option<&'static str> {
    Some(match d.torrent.as_ref()?.waits_for? {
        Link::Vpn => t!("Waiting for VPN"),
        Link::Adapter => t!("Waiting for the network adapter"),
    })
}

pub fn torrent_step(d: &Download) -> Option<&'static str> {
    let torrent = d.torrent.as_ref()?;
    match () {
        _ if torrent.checking => Some(t!("checking files")),
        _ if !torrent.known => Some(t!("fetching file list")),
        _ if d.connections == 0 && d.speed == 0 => Some(t!("no peers found")),
        _ => None,
    }
}

pub fn shared(d: &Download, ratio: f64) -> String {
    let Some(torrent) = &d.torrent else {
        return String::new();
    };
    let enough = (d.done as f64 * ratio) as u64;
    match torrent.sharing {
        Some(Sharing::UntilEnough) if enough > 0 => t!("{} uploaded", part_of(torrent.given.min(enough), enough)),
        Some(Sharing::Paused) if torrent.given > 0 => t!("paused, {} uploaded", size(torrent.given)),
        Some(Sharing::Paused) => t!("paused").into(),
        _ => t!("{} uploaded", size(torrent.given)),
    }
}

/// The link of an invitation to a cooperative download.
pub fn invitation(text: &str) -> Option<&str> {
    let link = text.trim();
    let is_one = link.starts_with("qldm://") && link.contains("/help/") && !link.contains(char::is_whitespace);
    is_one.then_some(link)
}

pub fn addresses(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let mut word = word.trim_start_matches(['<', '(', '"', '\'', '[']);
        let closed = |word: &str, open: char, close: char| {
            word.ends_with(close) && word.matches(open).count() >= word.matches(close).count()
        };
        while let Some(shorter) = word.strip_suffix(['>', ')', '"', '\'', ',', ';', ']'])
            && !closed(word, '(', ')')
            && !closed(word, '[', ']')
        {
            word = shorter;
        }
        if is_magnet(word) {
            if magnet_part(word, "xt").is_some() && !found.iter().any(|f| f == word) {
                found.push(word.to_owned());
            }
            continue;
        }
        let scheme = word.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
        let word = match scheme.as_deref() {
            Some("http" | "https" | "ftp") => word.to_owned(),
            None if word.split_once('/').is_some_and(|(h, p)| {
                let ok = |c: char| c.is_alphanumeric() || matches!(c, '-' | '.' | ':' | '_');
                !p.is_empty() && h.contains('.') && !h.starts_with('.') && h.chars().all(ok)
            }) =>
            {
                format!("https://{word}")
            }
            _ => continue,
        };
        if !host(&word).is_empty() && !found.contains(&word) {
            found.push(word);
        }
    }
    found
}

/// The links that a pattern such as `https://example.org/photo[001-120].jpg` or `part-[a-f].zip` stands for.
pub fn numbered(link: &str) -> Option<Vec<String>> {
    const MOST: usize = 5000;
    let mut all = vec![String::new()];
    let (mut rest, mut some) = (link, false);
    while let Some(at) = rest.find('[') {
        let values = rest[at + 1..].split_once(']').and_then(|(inside, after)| {
            let (from, to) = inside.split_once('-')?;
            Some((values(from, to)?, after))
        });
        let (before, more) = match values {
            Some((values, after)) => {
                some = true;
                let before = &rest[..at];
                rest = after;
                (before, values)
            }
            None => {
                let before = &rest[..at + 1];
                rest = &rest[at + 1..];
                (before, vec![String::new()])
            }
        };
        if all.len() * more.len() > MOST {
            return None;
        }
        let join = |start: &String| {
            let start = format!("{start}{before}");
            more.iter().map(move |v| format!("{start}{v}")).collect::<Vec<_>>()
        };
        all = all.iter().flat_map(join).collect();
    }
    all.iter_mut().for_each(|link| link.push_str(rest));
    some.then_some(all)
}

fn values(from: &str, to: &str) -> Option<Vec<String>> {
    let is_number = |t: &str| !t.is_empty() && t.len() < 10 && t.bytes().all(|b| b.is_ascii_digit());
    if is_number(from) && is_number(to) {
        let (first, last): (u32, u32) = (from.parse().ok()?, to.parse().ok()?);
        let width = if from.starts_with('0') { from.len() } else { 0 };
        return (first <= last && last - first < 10_000)
            .then(|| (first..=last).map(|n| format!("{n:0width$}")).collect());
    }
    let (&[a], &[b]) = (from.as_bytes(), to.as_bytes()) else {
        return None;
    };
    let same = (a.is_ascii_lowercase() && b.is_ascii_lowercase()) || (a.is_ascii_uppercase() && b.is_ascii_uppercase());
    (same && a <= b).then(|| (a..=b).map(|c| char::from(c).to_string()).collect())
}

/// Reads a number of bytes. Without a unit, the number is in MB.
pub fn bytes(text: &str) -> Option<f64> {
    let text = text.trim().to_ascii_lowercase().replace(',', ".");
    let split = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let number: f64 = text[..split].parse().ok()?;
    let factor = match text[split..].trim() {
        "" | "m" | "mb" => 1024.0 * 1024.0,
        "k" | "kb" => 1024.0,
        "g" | "gb" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some(number * factor)
}

pub fn rate(text: &str) -> Option<u32> {
    let text = text.trim().to_ascii_lowercase();
    bytes(text.trim_end_matches("/s")).map(|b| b.min(u32::MAX.into()) as u32)
}

pub fn is_in_list(address: &str) -> bool {
    let host = host(address).to_ascii_lowercase();
    let site = ["youtube.com", "youtu.be"]
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")));
    let query = address.split_once('?').map_or("", |(_, q)| q);
    let names_list = query.split(['&', '#']).any(|p| p.starts_with("list="));
    site && names_list && !address.contains("/playlist")
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn download(url: &str) -> Download {
        serde_json::from_value(serde_json::json!({
            "id": 1, "url": url, "dir": "C:\\", "state": "running", "done": 0, "speed": 0, "connections": 1,
            "priority": 0, "rate_limit": 0, "added_at": 0,
        }))
        .unwrap()
    }

    #[test]
    fn a_sign_in_is_written_as_servers_read_it() {
        assert_eq!(basic("Aladdin", "open sesame"), "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ==");
        assert_eq!(basic("test", "123£"), "Basic dGVzdDoxMjPCow==");
        assert_eq!(basic("ab", "c"), "Basic YWI6Yw==");
        assert_eq!(basic("ab", "cde"), "Basic YWI6Y2Rl");
    }

    #[test]
    fn amounts() {
        const MB: u64 = 1 << 20;
        assert_eq!(size(0), "0 B");
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1000), "0.98 KB");
        assert_eq!(size(18 * MB + 400 * 1024), "18.4 MB");
        assert_eq!(size(642 * MB), "642 MB");
        assert_eq!(size(1270 * MB), "1.24 GB");
        assert_eq!(size(9_999 * MB / 100), "100 MB");
        assert_eq!(part_of(157 * MB, 412 * MB), "157 of 412 MB");
        assert_eq!(part_of(400 * MB, 2048 * MB), "400 MB of 2.00 GB");
        assert_eq!(part_of(0, 412 * MB), "0.00 of 412 MB");
        assert_eq!(speed(5 * MB + 800 * 1024), "5.8 MB/s");
        assert_eq!(speed(0), "0.0 KB/s");
        assert_eq!(speed(110 * MB), "110 MB/s");
    }

    #[test]
    fn times() {
        assert_eq!(duration(0.2), "1 s");
        assert_eq!(duration(59.7), "1 min");
        assert_eq!(duration(3599.0), "1 h");
        assert_eq!(duration(3600.0 * 2.0 + 300.0), "2 h 5 min");
        assert_eq!(duration(86400.0 * 3.0), "3 days");
        assert_eq!((clock(187.0), clock(3723.0)), ("3:07".into(), "1:02:03".into()));
        let now = now();
        assert_eq!(day(now, now), "Today");
        assert_eq!(day(now - 86400, now), "Yesterday");
        assert_eq!(days_ago(now - 86400 * 40, now), 40);
    }

    #[test]
    fn names() {
        assert_eq!(name(&download("https://a.org/x/My%20file.zip?token=1")), "My file.zip");
        assert_eq!(name(&download("https://a.org/")), "https://a.org/");
        assert_eq!(name(&download("https://a.org/100%.txt")), "100%.txt");
        assert_eq!(shown("a\u{202e}fdp.exe\n"), "\u{200e}afdp.exe");
        assert_eq!(stem_len("archive.tar.gz"), "archive.tar".len());
        assert_eq!(stem_len("README"), 6);
        assert_eq!(host("https://user@www.example.org:8080/a"), "example.org:8080");
        assert_eq!(Kind::of("A.ISO"), Kind::Disc);
        assert!(Kind::Archive.covers(Kind::Disc));
        assert_eq!(Kind::Archive.one("a.zip"), "ZIP archive");
        assert_eq!(Kind::Other.one("a"), "File");
    }

    #[test]
    fn what_went_wrong() {
        let mut d = download("https://a.org/a.zip");
        (d.done, d.total) = (71, Some(100));
        let mut say = |e: &str| {
            d.error = Some(e.into());
            trouble(&d)
        };
        let (text, remedy) = say("HTTP 410");
        let expected = "The link has expired at 71 %. Get a new one from the source page, then resume.";
        assert_eq!((text.as_str(), remedy), (expected, Remedy::Page));
        assert_eq!(say("write: os error 112)").1, Remedy::Folder);
        assert_eq!(say("the connection was reset (os error 10054)").1, Remedy::Retry);
        assert_eq!(say("éclair").0, "Éclair.");
        d.error = None;
        assert!(!trouble(&d).0.is_empty());
    }

    #[test]
    fn numbered_links() {
        let all = |link: &str| numbered(link).unwrap_or_default();
        assert_eq!(
            all("https://a.org/p[08-11].jpg"),
            ["08", "09", "10", "11"].map(|n| format!("https://a.org/p{n}.jpg"))
        );
        assert_eq!(all("https://a.org/[a-c]/[1-2]").len(), 6);
        assert_eq!(all("https://a.org/[a-c]/[1-2]")[3], "https://a.org/b/2");
        assert_eq!(
            all("https://a.org/x[1]y[9-10]"),
            ["https://a.org/x[1]y9", "https://a.org/x[1]y10"]
        );
        for plain in [
            "https://a.org/x",
            "https://[::1]/x",
            "https://a.org/[9-1]",
            "https://a.org/[1-9999999]",
        ] {
            assert_eq!(numbered(plain), None, "{plain}");
        }
        assert_eq!(addresses("https://a.org/x[1-3]"), ["https://a.org/x[1-3]"]);
        assert_eq!(addresses("[https://a.org/x]"), ["https://a.org/x"]);
    }

    #[test]
    fn addresses_in_text() {
        let text = "see <https://a.org/x.zip>, example.org/y and https://a.org/x.zip; not 3/4 or a/b or ftp:/c or sftp://c.org/z";
        assert_eq!(addresses(text), ["https://a.org/x.zip", "https://example.org/y"]);
        assert_eq!(addresses("ftp://me@c.org/z.iso"), ["ftp://me@c.org/z.iso"]);
        assert_eq!(addresses("https://a.org/a_(b).zip"), ["https://a.org/a_(b).zip"]);
        assert_eq!(addresses("(see https://a.org/a_(b))"), ["https://a.org/a_(b)"]);
        let magnet = "magnet:?xt=urn:btih:0123456789ABCDEF0123456789abcdef01234567&dn=Tide+tables%202026";
        assert_eq!(addresses(&format!("<{magnet}> magnet:?dn=x")), [magnet]);
        let nothing = addresses("javascript:alert(1) file:///c:/x hello e.g. this http://");
        assert!(nothing.is_empty(), "{nothing:?}");
        assert_eq!(rate("2"), Some(2 << 20));
        assert_eq!(rate("800 KB/s"), Some(800 << 10));
        assert_eq!((rate("0"), rate("fast")), (Some(0), None));
    }

    #[test]
    fn magnets_and_torrent_files() {
        let hash = "0123456789ABCDEF0123456789abcdef01234567";
        let magnet = format!("Magnet:?dn=Tide+tables%202026&xt=urn:btih:{hash}&tr=udp%3A%2F%2Fa.org");
        assert_eq!(name_in(&magnet), "Tide tables 2026");
        assert_eq!(magnet_hash(&magnet).unwrap(), hash.to_lowercase());
        assert_eq!(name_in(&format!("magnet:?xt=urn:btih:{hash}")), "Torrent 01234567");
        assert_eq!((host(&magnet), is_video_page(&magnet)), ("torrent".into(), false));
        assert_eq!(
            (magnet_hash("magnet:?xt=urn:btih:é"), magnet_hash("magnet")),
            (None, None)
        );
        if cfg!(windows) {
            assert_eq!(
                torrent_file(" \"D:\\a b\\c.Torrent\" "),
                Some("D:\\a b\\c.Torrent".into())
            );
            assert_eq!((torrent_file("c.torrent"), torrent_file("D:\\c.zip")), (None, None));
        }
    }

    #[test]
    fn what_is_said_about_sharing() {
        let mut d: Download = serde_json::from_value(serde_json::json!({
            "id": 1, "url": "magnet:?xt=urn:btih:00", "dir": "/", "state": "done", "done": 1_000_000_000u64, "speed": 0,
            "connections": 0, "priority": 0, "rate_limit": 0, "added_at": 0, "position": 1,
            "torrent": {"hash": "00", "known": true, "folder": true, "sharing": "until_enough", "given": 250_000_000u64},
        }))
        .unwrap();
        assert_eq!(shared(&d, 2.0), "238 MB of 1.86 GB uploaded");
        assert_eq!(shared(&d, 0.0), "238 MB uploaded");
        assert_eq!(Kind::of_download(&d), Kind::Folder);
        let mut say = |sharing| {
            d.torrent.as_mut().unwrap().sharing = Some(sharing);
            shared(&d, 2.0)
        };
        assert_eq!(say(Sharing::UntilStopped), "238 MB uploaded");
        assert_eq!(say(Sharing::Paused), "paused, 238 MB uploaded");
    }

    #[test]
    fn pages_with_a_video() {
        for yes in [
            "https://www.youtube.com/watch?v=a",
            "https://youtu.be/a",
            "https://m.youtube.com/shorts/a",
            "https://vimeo.com/123",
            "https://vimeo.com/channels/1234",
            "https://x.com/a/status/1",
            "https://a.org/b/live.m3u8?x=1",
            "https://a.org/b.MPD",
            "https://archive.org/details/a",
        ] {
            assert!(is_video_page(yes), "{yes}");
        }
        for no in [
            "https://www.youtube.com/",
            "https://notyoutube.com/watch?v=a",
            "https://youtube.com.evil.org/watch",
            "https://vimeo.com/about",
            "https://vimeo.com/",
            "https://a.org/b.mp4",
            "nonsense",
        ] {
            assert!(!is_video_page(no), "{no}");
        }
    }

    #[test]
    fn links_from_a_file() {
        let idm = "<\r\nhttps://a.example/1.zip\r\nreferer: https://a.example/\r\nUser-Agent: X\r\n>\r\n<\r\nhttp://b.example/2.iso\r\n>\r\n";
        let wanted = ["https://a.example/1.zip", "http://b.example/2.iso"];
        assert_eq!(links_of_file(idm.as_bytes()), wanted);
        let wide: Vec<u8> = idm.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(links_of_file(&[&[0xFF, 0xFE][..], &wide].concat()), wanted);
        assert!(links_of_file(b"nothing\n\xFF\x00").is_empty());
    }
}
