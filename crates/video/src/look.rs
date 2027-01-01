//! Runs yt-dlp and reads its output.

use std::collections::{BTreeMap, HashMap};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use qldm_engine::hls::{PROTECTED, Part};
use qldm_engine::{Source, Unfound};
use qldm_ipc::video::{Chapter, Page};
use serde::Deserialize;
use serde_json::Value;
use url::Url;

use crate::native;
use crate::programs::{NOT_THERE, Programs};
use crate::run::{Broken, run};

#[derive(Clone, Debug, Default)]
pub struct Video {
    pub url: String,
    pub title: String,
    pub seconds: Option<f64>,
    pub formats: Vec<Format>,
    pub subtitles: Vec<Track>,
    pub entries: Vec<Entry>,
    pub partial: bool,
    /// Whether the server accepts the addresses is not known yet.
    pub unchecked: bool,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub artist: Option<String>,
    pub chapters: Vec<Chapter>,
    /// Addresses of pictures that can be the cover, the best one first
    pub covers: Vec<String>,
}

impl Video {
    fn has(&self, formats: &[String]) -> bool {
        let is = |id: &str, f: &Format| f.id == id || f.id.split('-').next() == Some(id);
        formats.first().is_none_or(|id| self.formats.iter().any(|f| is(id, f)))
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub url: String,
    pub title: String,
    pub seconds: Option<f64>,
    pub number: u32,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub part: Option<String>,
    pub untitled: bool,
    /// The entry is a playlist itself, such as a season.
    is_list: bool,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub language: String,
    pub name: String,
    pub automatic: bool,
    pub url: String,
    pub ext: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Format {
    #[serde(rename = "format_id")]
    pub id: String,
    pub url: String,
    pub ext: String,
    pub protocol: String,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub filesize: Option<f64>,
    pub filesize_approx: Option<f64>,
    pub tbr: Option<f64>,
    pub dynamic_range: Option<String>,
    pub format_note: Option<String>,
    pub language: Option<String>,
    pub language_name: Option<String>,
    pub language_preference: Option<f64>,
    pub audio_channels: Option<f64>,
    #[serde(skip)]
    pub(crate) is_counted: bool,
    pub(crate) has_drm: Value,
    pub(crate) http_headers: BTreeMap<String, String>,
    pub(crate) cookies: Option<String>,
    pub(crate) downloader_options: Options,
    pub(crate) fragments: Option<Vec<Fragment>>,
    pub(crate) fragment_base_url: Option<String>,
    pub(crate) available_at: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Options {
    http_chunk_size: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Fragment {
    pub url: Option<String>,
    pub path: Option<String>,
    pub duration: Option<f64>,
}

impl Format {
    pub fn is_file(&self) -> bool {
        matches!(self.protocol.as_str(), "http" | "https")
    }

    fn is_usable(&self) -> bool {
        let known = match self.protocol.as_str() {
            "http" | "https" | "m3u8" | "m3u8_native" => true,
            "http_dash_segments" => self.fragments.as_ref().is_some_and(|f| !f.is_empty()),
            _ => false,
        };
        let is = |c: &Option<String>| c.as_deref() == Some("none");
        let picture = matches!(self.ext.as_str(), "mhtml" | "jpg" | "png" | "webp" | "gif");
        known && !self.is_protected() && !(is(&self.vcodec) && is(&self.acodec)) && !picture
    }

    fn is_protected(&self) -> bool {
        self.has_drm == Value::Bool(true)
    }

    pub fn source(&self) -> Result<Source, Unfound> {
        let bad = |_| no("the site returned an invalid address", false);
        let parts = match &self.fragments {
            Some(all) if !self.is_file() => {
                let base = Url::parse(self.fragment_base_url.as_deref().unwrap_or(&self.url)).map_err(bad)?;
                let part = |f: &Fragment| {
                    let url = match (&f.url, &f.path) {
                        (Some(url), _) => Url::parse(url),
                        (None, path) => base.join(path.as_deref().unwrap_or_default()),
                    };
                    let url = url.map_err(bad)?.to_string();
                    let seconds = f.duration.unwrap_or(0.0);
                    Ok(Part {
                        url,
                        range: None,
                        seconds,
                        key: None,
                    })
                };
                Some(all.iter().map(part).collect::<Result<Vec<_>, Unfound>>()?)
            }
            _ => None,
        };
        let url = parts.as_ref().and_then(|p| p.first()).map_or(&self.url, |p| &p.url);
        let header = |name: &str| {
            let found = self.http_headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name));
            found.map(|(_, v)| v.clone())
        };
        Ok(Source {
            url: url.clone(),
            referer: header("referer"),
            user_agent: header("user-agent"),
            cookie: self.cookies.as_deref().and_then(|c| cookies_for(c, url)),
            headers: self.http_headers.clone().into_iter().collect(),
            most_at_once: self.downloader_options.http_chunk_size.map_or(0, |s| s.max(0.0) as u64),
            parts,
        })
    }

    pub fn wait(&self) -> Duration {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let wait = self.available_at.map_or(0.0, |at| at - now);
        Duration::from_secs_f64(wait.clamp(0.0, 30.0))
    }
}

/// Selects the cookies that apply to `url` from the cookies returned by yt-dlp.
fn cookies_for(all: &str, url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let mut found: Vec<(&str, bool)> = Vec::new();
    for item in all.split("; ") {
        let (name, value) = item.split_once('=').unwrap_or((item, ""));
        let fits = match name.to_ascii_lowercase().as_str() {
            "domain" => {
                let domain = value.to_ascii_lowercase();
                match domain.strip_prefix('.') {
                    Some(d) => host == d || host.ends_with(&domain),
                    None => host == domain,
                }
            }
            "path" => {
                let path = value.trim_end_matches('/');
                url.path()
                    .strip_prefix(path)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            }
            "secure" if value.is_empty() => url.scheme() == "https",
            "expires" | "version" => true,
            _ => {
                found.push((item, true));
                continue;
            }
        };
        if let Some(last) = found.last_mut() {
            last.1 &= fits;
        }
    }
    let all: Vec<&str> = found.into_iter().filter(|(_, fits)| *fits).map(|(c, _)| c).collect();
    (!all.is_empty()).then(|| all.join("; "))
}

pub(crate) fn no(why: impl Into<String>, may_pass: bool) -> Unfound {
    Unfound {
        why: why.into(),
        may_pass,
    }
}

pub struct Looker {
    pub programs: Programs,
    known: Mutex<Vec<(Key, Instant, Arc<Video>)>>,
    asks: Mutex<HashMap<String, (Instant, Page)>>,
    running: Mutex<Vec<Key>>,
    ended: Condvar,
    at_once: usize,
    pub is_careful: fn(&str) -> bool,
}

type Key = (String, bool);

/// How long results are reused.
pub const RECENT: Duration = Duration::from_secs(15 * 60);
const PATIENCE: Duration = Duration::from_secs(120);
const LONGEST: usize = 64 * 1024 * 1024;
const MOST_ENTRIES: usize = 1000;
const MOST_LISTS: usize = 40;
const MOST_DETAILS: usize = 25;
const ITEM: &str = "#qldm-item=";

impl Looker {
    pub fn new(programs: Programs) -> Looker {
        Looker {
            programs,
            known: Mutex::default(),
            asks: Mutex::default(),
            running: Mutex::default(),
            ended: Condvar::new(),
            // Each running yt-dlp needs about 80 MB of memory.
            at_once: std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 8)),
            is_careful,
        }
    }

    pub fn remember(&self, page: Page) {
        let mut asks = self.asks.lock().unwrap();
        asks.retain(|_, (at, _)| at.elapsed() < RECENT);
        if asks.len() < 5000 {
            asks.insert(page.url.clone(), (Instant::now(), page));
        }
    }

    pub fn completed(&self, mut page: Page) -> Page {
        let asks = self.asks.lock().unwrap();
        if let Some((_, known)) = asks.get(&page.url).filter(|(at, _)| at.elapsed() < RECENT) {
            page.cookie = page.cookie.or_else(|| known.cookie.clone());
            page.user_agent = page.user_agent.or_else(|| known.user_agent.clone());
            page.referer = page.referer.or_else(|| known.referer.clone());
        }
        page
    }

    /// The links that the browser found on a page.
    pub fn links(&self, page: &str) -> Option<Vec<qldm_ipc::Link>> {
        let asks = self.asks.lock().unwrap();
        let (_, known) = asks.get(page).filter(|(at, _)| at.elapsed() < RECENT)?;
        (!known.links.is_empty()).then(|| known.links.clone())
    }

    pub fn find(&self, page: Page, stopped: &dyn Fn() -> bool) -> Result<Arc<Video>, Unfound> {
        let page = self.completed(page);
        let video = self.look_for(&page, RECENT, &[], false, stopped)?;
        if page.cookie.is_some() {
            let origin = |u: &str| Url::parse(u).map(|u| u.origin()).ok();
            let here = origin(&page.url);
            let found = video.entries.iter().map(|e| &e.url).chain([&video.url]);
            for url in found.filter(|u| **u != page.url && origin(u) == here) {
                self.remember(Page {
                    url: url.clone(),
                    list: false,
                    links: Vec::new(),
                    ..page.clone()
                });
            }
        }
        Ok(video)
    }

    /// Checks whether the server accepts the addresses of a video that `find` returned, and replaces them if not.
    /// The user can choose a quality in the meantime.
    pub fn check(&self, page: Page, stopped: &dyn Fn() -> bool) {
        let page = self.completed(page);
        let key = (page.url.clone(), page.list);
        let known = self.known.lock().unwrap();
        let video = known
            .iter()
            .find(|(k, _, v)| *k == key && v.unchecked)
            .map(|(.., v)| v.clone());
        drop(known);
        if let Some(video) = video
            && refused(&video, stopped)
            && !stopped()
        {
            self.known.lock().unwrap().retain(|(.., v)| !Arc::ptr_eq(v, &video));
            let _ = self.look(&page, Duration::ZERO, &[], stopped);
        }
    }

    pub fn look(
        &self,
        page: &Page,
        age: Duration,
        wanted: &[String],
        stopped: &dyn Fn() -> bool,
    ) -> Result<Arc<Video>, Unfound> {
        self.look_for(page, age, wanted, true, stopped)
    }

    fn look_for(
        &self,
        page: &Page,
        age: Duration,
        wanted: &[String],
        check: bool,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Arc<Video>, Unfound> {
        let key = (page.url.clone(), page.list);
        let began = Instant::now();
        let known = || {
            let mut known = self.known.lock().unwrap();
            known.retain(|(_, at, _)| at.elapsed() < RECENT);
            let found = known
                .iter()
                .find(|(k, at, v)| *k == key && (at.elapsed() < age || *at > began) && (!v.partial || v.has(wanted)));
            found.map(|(.., v)| v.clone())
        };
        if let Some(video) = known() {
            return Ok(video);
        }
        let _turn = self.turn(&key, stopped)?;
        if let Some(video) = known() {
            return Ok(video);
        }
        let quick = !age.is_zero();
        let video = Arc::new(self.look_with(page, wanted, quick, check, stopped)?);
        let mut known = self.known.lock().unwrap();
        known.retain(|(k, ..)| *k != key);
        known.push((key, Instant::now(), video.clone()));
        let extra = known.len().saturating_sub(16);
        known.drain(..extra);
        Ok(video)
    }

    fn turn(&self, key: &Key, stopped: &dyn Fn() -> bool) -> Result<Turn<'_>, Unfound> {
        let mut running = self.running.lock().unwrap();
        while running.len() >= self.at_once || running.contains(key) {
            if stopped() {
                return Err(no("stopped", true));
            }
            running = self.ended.wait_timeout(running, Duration::from_millis(100)).unwrap().0;
        }
        running.push(key.clone());
        Ok(Turn(self, key.clone()))
    }

    fn look_with(
        &self,
        asked: &Page,
        wanted: &[String],
        quick: bool,
        check: bool,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Video, Unfound> {
        let are_there = self.programs.are_there();
        let mut seen = None;
        if !asked.list && !asked.url.contains(ITEM) && !(self.is_careful)(&asked.url) {
            match native::read(&asked.url, asked) {
                Ok(native::Seen::Video(video)) => return Ok(video),
                Ok(native::Seen::Page(page)) => seen = Some(page),
                Err(e) if !are_there || e.why == PROTECTED => return Err(e),
                Err(_) => {}
            }
        }
        if !are_there {
            let found = seen.map(|page| native::on_page(&page, asked, stopped)).transpose()?;
            return found.flatten().ok_or_else(|| no(NOT_THERE, false));
        }
        // YouTube may restrict accounts, so cookies are used only if required.
        let without = Page {
            cookie: None,
            ..asked.clone()
        };
        let is_careful = (self.is_careful)(&asked.url);
        let mut page = if is_careful { &without } else { asked };
        let has_quick = is_careful && !asked.list && !asked.url.contains(ITEM);
        if has_quick && quick {
            match ask(&self.programs, page, true, stopped) {
                Ok(video) if video.formats.is_empty() || !video.has(wanted) => {}
                Ok(video) if check && refused(&video, stopped) => {}
                Ok(video) => {
                    return Ok(Video {
                        partial: true,
                        unchecked: !check,
                        ..video
                    });
                }
                Err(e) if stopped() => return Err(e),
                Err(e) if e.why == TOO_MANY && asked.cookie.is_some() => page = asked,
                Err(_) => {}
            }
        }
        let mut result = ask(&self.programs, page, false, stopped);
        if page.cookie.is_none() && asked.cookie.is_some() && result.as_ref().is_err_and(|e| !e.may_pass) {
            page = asked;
            result = ask(&self.programs, page, false, stopped);
        }
        if has_quick && !quick && result.as_ref().is_err_and(|e| !e.may_pass) && !stopped() {
            result = ask(&self.programs, page, true, stopped)
                .map(|video| Video { partial: true, ..video })
                .or(result);
        }
        let mut video = result?;
        if let [only] = video.entries.as_slice()
            && !page.list
            && only.url != page.url
        {
            let page = Page {
                url: only.url.clone(),
                ..page.clone()
            };
            video = ask(&self.programs, &page, false, stopped)?;
        }
        if video.entries.iter().any(|e| e.is_list) {
            self.open_lists(&mut video, page, stopped)?;
        }
        Ok(video)
    }

    /// Replaces entries that are playlists, such as the seasons of a series, with their videos.
    fn open_lists(&self, video: &mut Video, page: &Page, stopped: &dyn Fn() -> bool) -> Result<(), Unfound> {
        let lists = video.entries.iter().filter(|e| e.is_list).map(|e| e.url.as_str());
        let lists: Vec<&str> = lists.take(MOST_LISTS).collect();
        let how = How {
            flat: true,
            quick: false,
            items: format!("1:{MOST_ENTRIES}"),
            some_may_fail: true,
        };
        let answers = match output(&self.programs, page, &lists, &how, stopped) {
            Err(e) if stopped() => return Err(e),
            answers => answers.unwrap_or_default(),
        };
        let mut opened: Vec<(String, Video)> = Vec::new();
        for raw in answers {
            let Some(url) = text(&raw, "original_url").or_else(|| text(&raw, "webpage_url")) else {
                continue;
            };
            let page = Page {
                url: url.clone(),
                ..page.clone()
            };
            if let Ok(list) = understand(raw, &page) {
                opened.push((url, list));
            }
        }
        let mut all = Vec::new();
        for entry in std::mem::take(&mut video.entries) {
            let found = opened.iter().find(|(url, _)| *url == entry.url);
            let Some((_, list)) = found.filter(|(_, l)| !l.entries.is_empty()) else {
                all.push(entry);
                continue;
            };
            let name = if entry.untitled { &list.title } else { &entry.title };
            let season = entry.season.or(list.season).or_else(|| season_in(name));
            all.extend(list.entries.iter().filter(|e| !e.is_list).cloned().map(|e| Entry {
                season: e.season.or(season),
                part: Some(name.clone()),
                ..e
            }));
        }
        all.truncate(MOST_ENTRIES);
        for (i, entry) in all.iter_mut().enumerate() {
            entry.number = i as u32 + 1;
        }
        video.entries = all;
        Ok(())
    }

    /// The titles, seasons and episodes of entries that the site does not name in its playlist.
    pub fn details(&self, page: Page, stopped: &dyn Fn() -> bool) -> Result<Vec<Entry>, Unfound> {
        if !self.programs.are_there() {
            return Err(no(NOT_THERE, false));
        }
        let page = self.completed(page);
        let _turn = self.turn(&(page.url.clone(), true), stopped)?;
        let wanted = page.entries.iter().take(MOST_DETAILS);
        let (items, own): (Vec<_>, Vec<_>) = wanted.partition(|url| url.contains(ITEM));
        let mut found = Vec::new();
        let how = |items: String| How {
            flat: false,
            quick: false,
            items,
            some_may_fail: true,
        };
        let named = |url: &str, e: &Value| {
            Some(Entry {
                url: url.into(),
                title: text(e, "title")?,
                seconds: e["duration"].as_f64(),
                number: 0,
                season: number_of(e, "season_number"),
                episode: number_of(e, "episode_number"),
                part: None,
                untitled: false,
                is_list: false,
            })
        };
        if !own.is_empty() {
            let own: Vec<&str> = own.into_iter().map(String::as_str).collect();
            for raw in output(&self.programs, &page, &own, &how("1".into()), stopped)? {
                let url = text(&raw, "original_url").or_else(|| text(&raw, "webpage_url"));
                found.extend(url.and_then(|url| named(&url, &raw)));
            }
        }
        let mut lists: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (list, item) in items.iter().filter_map(|url| url.split_once(ITEM)) {
            if item.parse::<u32>().is_ok() {
                lists.entry(list).or_default().push(item);
            }
        }
        for (list, items) in lists {
            for raw in output(&self.programs, &page, &[list], &how(items.join(",")), stopped)? {
                let entries = raw["entries"].as_array().into_iter().flatten();
                found.extend(entries.filter_map(|e| named(&format!("{list}{ITEM}{}", e["playlist_index"]), e)));
            }
        }
        Ok(found)
    }
}

fn is_careful(url: &str) -> bool {
    let host = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default();
    ["youtube.com", "youtu.be"]
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

struct Turn<'a>(&'a Looker, Key);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.0.running.lock().unwrap().retain(|k| *k != self.1);
        self.0.ended.notify_all();
    }
}

fn refused(video: &Video, stopped: &dyn Fn() -> bool) -> bool {
    let files = video.formats.iter().filter(|f| f.is_file() && f.filesize.is_some());
    let Some(one) = files.max_by(|a, b| a.filesize.unwrap_or(0.0).total_cmp(&b.filesize.unwrap_or(0.0))) else {
        return false;
    };
    let until = Instant::now() + one.wait();
    while Instant::now() < until && !stopped() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let Ok(source) = one.source() else { return false };
    let most = one.filesize.unwrap_or(0.0) as u64;
    let len = if source.most_at_once > 0 {
        most.min(source.most_at_once)
    } else {
        most
    };
    qldm_engine::refuses(source, len)
}

struct How {
    /// Only lists the entries of a playlist.
    flat: bool,
    /// Without the scripts of YouTube, which take most of the time
    quick: bool,
    items: String,
    some_may_fail: bool,
}

fn ask(programs: &Programs, page: &Page, quick: bool, stopped: &dyn Fn() -> bool) -> Result<Video, Unfound> {
    let (address, item) = match page.url.split_once(ITEM) {
        Some((address, item)) => (address, item.parse::<u32>().ok()),
        None => (page.url.as_str(), None),
    };
    let how = How {
        flat: true,
        quick,
        items: item.map_or(format!("1:{MOST_ENTRIES}"), |i| i.to_string()),
        some_may_fail: false,
    };
    let answers = output(programs, page, &[address], &how, stopped)?;
    let raw = answers
        .into_iter()
        .next()
        .ok_or_else(|| no("yt-dlp: no answer", false))?;
    understand(raw, page)
}

/// Runs yt-dlp. Returns one answer for each address.
fn output(
    programs: &Programs,
    page: &Page,
    addresses: &[&str],
    how: &How,
    stopped: &dyn Fn() -> bool,
) -> Result<Vec<Value>, Unfound> {
    let mut command = Command::new(&programs.yt_dlp);
    command
        .current_dir(&programs.home)
        .args([
            "--ignore-config",
            "--no-plugin-dirs",
            "--color",
            "never",
            "--encoding",
            "utf-8",
        ])
        .args(["--socket-timeout", "20", "--retries", "2", "--extractor-retries", "1"])
        .arg("--dump-single-json")
        .arg(if page.list { "--yes-playlist" } else { "--no-playlist" })
        .args(["--playlist-items", &how.items])
        .args(["--no-js-runtimes", "--js-runtimes"])
        .arg(format!("quickjs:{}", programs.quickjs.display()));
    if how.flat {
        command.arg("--flat-playlist");
    }
    if how.some_may_fail {
        command.arg("--ignore-errors");
    }
    if how.quick {
        // Other clients give no addresses without scripts.
        command.args(["--extractor-args", "youtube:player_skip=js;player_client=visionos"]);
    } else if let Some(folder) = programs.plugins() {
        command.arg("--plugin-dirs").arg(folder);
    }
    command
        .arg("--cache-dir")
        .arg(&programs.cache)
        .args(["--config-locations", "-", "--"])
        .args(addresses);
    let mut options = match qldm_engine::proxy_address().as_deref() {
        None => String::new(),
        Some(address) => format!("--proxy \"{address}\"\n"),
    };
    let mut option = |name: &str, value: &Option<String>| {
        if let Some(v) = value
            .as_ref()
            .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
        {
            options += &format!("{name} '{}'\n", v.replace('\'', "'\"'\"'"));
        }
    };
    option("--referer", &page.referer);
    if let Some(cookie) = &page.cookie {
        option("--user-agent", &page.user_agent);
        option("--add-headers", &Some(format!("Cookie:{cookie}")));
    }
    let output = run(&mut command, options.as_bytes(), PATIENCE, LONGEST, stopped);
    if !how.quick {
        programs.remove_old_scripts();
    }
    let output = match output {
        Ok(o) => o,
        Err(Broken::Stopped) => return Err(no("stopped", true)),
        Err(Broken::TooLong) => return Err(no("the site did not respond in time", true)),
        Err(Broken::TooMuch) => return Err(no("the page is too large", false)),
        Err(Broken::Io(e)) => return Err(no(format!("yt-dlp could not be started: {e}"), false)),
    };
    if !output.ok && !(how.some_may_fail && !output.out.is_empty()) {
        return Err(reason(&output.err));
    }
    let answers = serde_json::Deserializer::from_slice(&output.out).into_iter::<Value>();
    answers
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| no(format!("yt-dlp: {e}"), false))
}

fn number_of(v: &Value, name: &str) -> Option<u32> {
    v[name]
        .as_f64()
        .filter(|n| (0.0..10_000.0).contains(n))
        .map(|n| n as u32)
}

/// Extractors for playlists have names such as `BBCCoUkIPlayerEpisodes`.
fn is_for_lists(extractor: &str) -> bool {
    [
        "Playlist",
        "Season",
        "Seasons",
        "Series",
        "Show",
        "Shows",
        "Collection",
        "Channel",
        "Album",
        "Program",
        "Programme",
        "Episodes",
        "Group",
        "Tab",
    ]
    .iter()
    .any(|end| extractor.ends_with(end))
}

/// The number after a word, such as 2 in `Season 2` or `season-02`.
fn number_after(text: &str, words: &[&str]) -> Option<u32> {
    after_number(text, words).map(|(number, _)| number)
}

/// The number that follows one of the words, and the text behind it.
fn after_number(text: &str, words: &[&str]) -> Option<(u32, String)> {
    let text = text.to_lowercase();
    words.iter().find_map(|word| {
        let mut parts = text.match_indices(word);
        parts.find_map(|(at, _)| {
            let starts = !text[..at].ends_with(char::is_alphanumeric);
            let rest = text[at + word.len()..].trim_start_matches([' ', '-', '_', '.', ':', '#']);
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let number = digits.parse().ok().filter(|n| starts && *n < 1000)?;
            Some((number, rest[digits.len()..].to_string()))
        })
    })
}

const SEASON: [&str; 9] = [
    "season",
    "series",
    "staffel",
    "saison",
    "temporada",
    "stagione",
    "sesong",
    "säsong",
    "sæson",
];

fn season_in(text: &str) -> Option<u32> {
    number_after(text, &SEASON)
}

/// Season and episode in a title, such as `S01E02`, `1x02`, `Season 1 Episode 2` or `Series 1: 2. Name`.
fn season_and_episode(title: &str) -> Option<(u32, u32)> {
    let words = title.split(|c: char| !c.is_ascii_alphanumeric());
    let short = |word: &str| {
        let word = word.to_ascii_lowercase();
        let (season, episode) = match word.strip_prefix('s') {
            Some(rest) => rest.split_once('e')?,
            None => word.split_once('x')?,
        };
        let is_number = |t: &str| (1..=3).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
        let small = word.starts_with('s') || season.len() < 3 && episode.len() == 2;
        (is_number(season) && is_number(episode) && small).then_some(())?;
        Some((season.parse().ok()?, episode.parse().ok()?))
    };
    let long = || {
        Some((
            season_in(title)?,
            number_after(title, &["episode", "folge", "episodio", "épisode"])?,
        ))
    };
    let listed = || {
        let (season, rest) = after_number(title, &SEASON)?;
        let (episode, _) = rest.strip_prefix(": ")?.split_once(". ")?;
        Some((season, episode.parse().ok()?))
    };
    words.into_iter().find_map(short).or_else(long).or_else(listed)
}

fn text(v: &Value, name: &str) -> Option<String> {
    v[name].as_str().filter(|t| !t.trim().is_empty()).map(str::to_string)
}

fn understand(mut raw: Value, page: &Page) -> Result<Video, Unfound> {
    let is_list = |v: &Value| matches!(v["_type"].as_str(), Some("playlist" | "multi_video"));
    if is_list(&raw) {
        let entries: Vec<Value> = raw["entries"].as_array_mut().map(std::mem::take).unwrap_or_default();
        if page.url.contains(ITEM)
            && let Some(one) = entries.first().filter(|e| e["formats"].is_array())
        {
            let mut video = understand(one.clone(), page)?;
            video.url = page.url.clone();
            return Ok(video);
        }
        let title = text(&raw, "title").unwrap_or_default();
        let entry = |(i, e): (usize, &Value)| {
            let own_title = text(e, "title");
            let untitled = own_title.is_none();
            let title = own_title.unwrap_or_else(|| format!("{title} {}", i + 1).trim().to_string());
            let own = if e["formats"].is_array() || e["_type"] == "video" {
                None
            } else {
                text(e, "url").filter(|u| u.starts_with("https://") || u.starts_with("http://"))
            };
            let is_list = own.is_some() && (is_list(e) || text(e, "ie_key").is_some_and(|k| is_for_lists(&k)));
            Entry {
                url: own.unwrap_or_else(|| format!("{}{ITEM}{}", page.url, i + 1)),
                title,
                seconds: e["duration"].as_f64(),
                number: i as u32 + 1,
                season: number_of(e, "season_number"),
                episode: number_of(e, "episode_number"),
                part: None,
                untitled,
                is_list,
            }
        };
        let mut entries: Vec<_> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.is_object())
            .map(entry)
            .collect();
        if entries.iter().all(|e| e.episode.is_none()) {
            // A few may be specials without a number.
            let found: Vec<_> = entries.iter().map(|e| season_and_episode(&e.title)).collect();
            if found.iter().flatten().count() * 4 >= entries.len() * 3 {
                for (entry, found) in entries.iter_mut().zip(found) {
                    (entry.season, entry.episode) = found.unzip();
                }
            }
        }
        if entries.is_empty() {
            return Err(no("no video found on this page", false));
        }
        return Ok(Video {
            url: page.url.clone(),
            title,
            entries,
            season: number_of(&raw, "season_number"),
            ..Default::default()
        });
    }
    if !raw.is_object() {
        return Err(no("no video found on this page", false));
    }
    match raw["live_status"].as_str() {
        Some("is_live") => return Err(no("live streams can be downloaded only after they end", false)),
        Some("is_upcoming") => return Err(no("this video has not started yet", false)),
        _ => {}
    }
    let all: Vec<Value> = raw["formats"].as_array_mut().map(std::mem::take).unwrap_or_default();
    let all: Vec<Format> = all.into_iter().filter_map(|f| serde_json::from_value(f).ok()).collect();
    let protected = raw["_has_drm"] == Value::Bool(true) || all.iter().any(Format::is_protected);
    let formats: Vec<Format> = all.into_iter().filter(Format::is_usable).collect();
    if formats.is_empty() {
        let why = if protected {
            PROTECTED
        } else {
            "unsupported video protocol"
        };
        return Err(no(why, false));
    }
    let own = text(&raw, "webpage_url").filter(|u| u.starts_with("http"));
    Ok(Video {
        url: own
            .filter(|_| !page.url.contains(ITEM))
            .unwrap_or_else(|| page.url.clone()),
        title: text(&raw, "title").unwrap_or_else(|| "Video".into()),
        seconds: raw["duration"].as_f64().filter(|s| *s > 0.0),
        formats,
        subtitles: subtitles(&raw),
        season: number_of(&raw, "season_number"),
        episode: number_of(&raw, "episode_number"),
        artist: ["artist", "creator", "uploader", "channel"]
            .iter()
            .find_map(|key| text(&raw, key)),
        chapters: chapters(&raw),
        covers: covers(&raw),
        ..Default::default()
    })
}

fn chapters(raw: &Value) -> Vec<Chapter> {
    let chapter = |c: &Value| {
        let (start, end) = (c["start_time"].as_f64()?, c["end_time"].as_f64()?);
        let title = text(c, "title").unwrap_or_default();
        (start >= 0.0 && end > start).then_some(Chapter { start, end, title })
    };
    let all: Vec<Chapter> = raw["chapters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(chapter)
        .take(1000)
        .collect();
    // A single one is the whole video.
    if all.len() > 1 { all } else { Vec::new() }
}

/// Players do not read covers in the WebP format.
fn covers(raw: &Value) -> Vec<String> {
    const LARGEST: f64 = 1280.0;
    let mut all: Vec<(bool, String)> = Vec::new();
    let one = |v: &Value| {
        let url = text(v, "url").filter(|u| u.starts_with("http"))?;
        let path = url.split(['?', '#']).next().unwrap_or_default().to_ascii_lowercase();
        let is_large = v["width"].as_f64().is_some_and(|w| w > LARGEST);
        (!path.ends_with(".webp") && !path.ends_with(".avif")).then_some((is_large, url))
    };
    all.extend(raw["thumbnails"].as_array().into_iter().flatten().rev().filter_map(one));
    if let Some(url) = text(raw, "thumbnail").filter(|u| u.starts_with("http"))
        && !all.iter().any(|(_, u)| *u == url)
    {
        all.push((false, url));
    }
    all.sort_by_key(|(is_large, _)| *is_large);
    all.into_iter().map(|(_, url)| url).take(4).collect()
}

fn subtitles(raw: &Value) -> Vec<Track> {
    let mut all = Vec::new();
    let spoken = text(raw, "language").unwrap_or_default();
    for (group, automatic) in [("subtitles", false), ("automatic_captions", true)] {
        for (language, files) in raw[group].as_object().into_iter().flatten() {
            let original = language.ends_with("-orig") || (!spoken.is_empty() && *language == spoken);
            if language == "live_chat" || (automatic && !original) {
                continue;
            }
            let language = language.trim_end_matches("-orig").to_string();
            if all.iter().any(|t: &Track| t.language == language) {
                continue;
            }
            let usable = |ext: &str| {
                files.as_array().into_iter().flatten().find(|f| {
                    let direct = matches!(f["protocol"].as_str(), None | Some("http" | "https"));
                    f["ext"] == ext && direct && text(f, "url").is_some_and(|u| u.starts_with("http"))
                })
            };
            if let Some((file, ext)) = ["vtt", "srt"].iter().find_map(|e| usable(e).map(|f| (f, *e))) {
                let name = text(file, "name").unwrap_or_else(|| language.clone());
                let name = name.trim_end_matches(" (Original)").to_string();
                let url = text(file, "url").unwrap_or_default();
                all.push(Track {
                    language,
                    name,
                    automatic,
                    url,
                    ext: ext.into(),
                });
            }
        }
    }
    all
}

const SIGN_IN: &str = "this video requires a sign-in; open it in your browser and download it with the extension";

const TOO_MANY: &str = "the site is blocking automated requests; try again later, or \
                        download the video from your browser with the extension";

/// Converts error messages of yt-dlp for the user.
fn reason(err: &str) -> Unfound {
    let line = err.lines().rev().find_map(|l| l.trim().strip_prefix("ERROR:"));
    let Some(line) = line else {
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no details");
        return no(format!("yt-dlp failed: {}", last.trim()), false);
    };
    let has = |words: &[&str]| words.iter().any(|w| line.contains(w));
    if has(&[
        "Unsupported URL",
        "No video formats found",
        "no video in this",
        "There's no video",
    ]) {
        return no("no video found on this page", false);
    }
    if has(&["DRM"]) {
        return no(PROTECTED, false);
    }
    if has(&["not a bot"]) {
        return no(TOO_MANY, false);
    }
    if has(&[
        "--cookies",
        "Sign in",
        "sign in",
        "log in",
        "logged-in",
        "login required",
        "registered users",
    ]) {
        return no(SIGN_IN, false);
    }
    let mut text = line.trim();
    if text.starts_with('[')
        && let Some((_, rest)) = text.split_once("] ")
    {
        text = rest.split_once(": ").map_or(rest, |(_, t)| t);
    }
    for end in [
        "; please report",
        " (caused by",
        " Use --",
        " See  http",
        "; see  http",
        "Confirm you are on the latest",
    ] {
        text = text.split(end).next().unwrap_or(text);
    }
    let network = [
        "Unable to download",
        "timed out",
        "Failed to resolve",
        "HTTP Error 5",
        "HTTP Error 429",
    ];
    no(
        text.trim(),
        has(&network) && !has(&["HTTP Error 404", "HTTP Error 403", "HTTP Error 410"]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn page(url: &str) -> Page {
        Page {
            url: url.into(),
            ..Default::default()
        }
    }

    #[test]
    fn several_pages_are_read_at_once() {
        let mut looker = Looker::new(Programs::new(Path::new("none"), Path::new("none")));
        assert!((2..=8).contains(&looker.at_once));
        looker.at_once = 3;
        let key = |n: u32| (format!("https://media.example/{n}"), false);
        let mut turns: Vec<_> = (0..3).map(|n| looker.turn(&key(n), &|| true).ok().unwrap()).collect();
        assert!(looker.turn(&key(3), &|| true).is_err());
        turns.pop();
        assert!(looker.turn(&key(0), &|| true).is_err(), "the same page only once");
        assert!(looker.turn(&key(3), &|| true).is_ok());
    }

    #[test]
    fn cookies_go_only_where_they_belong() {
        let all = "a=1; Domain=.media.example; Path=/; Secure; Expires=1; b=2; Domain=page.example; Path=/; c=x=y; Domain=.media.example; Path=/v";
        assert_eq!(
            cookies_for(all, "https://cdn.media.example/v/1").as_deref(),
            Some("a=1; c=x=y")
        );
        assert_eq!(
            cookies_for(all, "http://media.example/v").as_deref(),
            Some("c=x=y"),
            "not in the clear"
        );
        assert_eq!(cookies_for(all, "https://media.example/video").as_deref(), Some("a=1"));
        assert_eq!(cookies_for(all, "https://notmedia.example/v"), None);
        assert_eq!(cookies_for(all, "https://page.example/").as_deref(), Some("b=2"));
        assert_eq!(cookies_for(all, "https://sub.page.example/"), None);
    }

    #[test]
    fn where_an_account_is_used_only_if_needed() {
        assert!(is_careful("https://www.youtube.com/watch?v=1") && is_careful("https://youtu.be/1"));
        assert!(!is_careful("https://notyoutube.com/") && !is_careful("https://video.example/youtube.com"));
    }

    #[test]
    fn a_video() {
        let raw = json!({
            "_type": "video", "title": "T", "duration": 5, "webpage_url": "https://s.example/watch?v=1", "language": "en",
            "formats": [
                {"format_id": "pics", "url": "https://a/", "ext": "mhtml", "protocol": "mhtml", "vcodec": "none", "acodec": "none"},
                {"format_id": "bad", "url": 5},
                {"format_id": "drm", "url": "https://a/", "ext": "mp4", "protocol": "https", "has_drm": true},
                {"format_id": "rtmp", "url": "rtmp://a/", "ext": "flv", "protocol": "rtmp"},
                {"format_id": "9", "url": "https://a/9", "ext": "mp4", "protocol": "https", "height": 720, "has_drm": false,
                 "http_headers": {"User-Agent": "U", "X-A": "b"}, "downloader_options": {"http_chunk_size": 1000}},
                {"format_id": "d", "url": "https://a/m.mpd", "ext": "mp4", "protocol": "http_dash_segments",
                 "fragment_base_url": "https://b/x/", "fragments": [{"path": "0.m4v"}, {"url": "https://c/1", "duration": 4.0}]},
            ],
            "subtitles": {"de": [{"ext": "ttml", "url": "https://a/1"}, {"ext": "vtt", "url": "https://a/2", "name": "Deutsch"}],
                          "fr": [{"ext": "vtt", "url": "https://a/x.m3u8", "protocol": "m3u8_native"}],
                          "live_chat": [{"ext": "json", "url": "https://a/3"}]},
            "automatic_captions": {"en-orig": [{"ext": "vtt", "url": "https://a/4", "name": "English (Original)"}],
                                   "en": [{"ext": "vtt", "url": "https://a/5"}], "nl": [{"ext": "vtt", "url": "https://a/6"}]},
        });
        let v = understand(raw, &page("https://s.example/w/1")).unwrap();
        assert_eq!(
            (v.url.as_str(), v.title.as_str(), v.seconds),
            ("https://s.example/watch?v=1", "T", Some(5.0))
        );
        assert_eq!(v.formats.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["9", "d"]);
        let s = v.formats[0].source().unwrap();
        assert_eq!((s.user_agent.as_deref(), s.most_at_once), (Some("U"), 1000));
        let parts = v.formats[1].source().unwrap().parts.unwrap();
        assert_eq!(
            (parts[0].url.as_str(), parts[1].url.as_str()),
            ("https://b/x/0.m4v", "https://c/1")
        );
        let subs: Vec<_> = v
            .subtitles
            .iter()
            .map(|t| (t.language.as_str(), t.automatic, t.name.as_str()))
            .collect();
        assert_eq!(subs.len(), 2);
        assert!(subs.contains(&("de", false, "Deutsch")));
        assert!(subs.iter().any(|s| s.0 == "en" && s.1), "{subs:?}");
    }

    #[test]
    fn lists() {
        let raw = json!({"_type": "playlist", "title": "L", "entries": [
            {"_type": "url", "url": "https://s/1", "title": "One", "duration": 3.5}, null,
            {"_type": "video", "formats": [], "url": "https://cdn/x.mp4"}]});
        let v = understand(raw, &page("https://s/list")).unwrap();
        let entries: Vec<_> = v.entries.iter().map(|e| (e.url.as_str(), e.title.as_str())).collect();
        assert_eq!(entries, [("https://s/1", "One"), ("https://s/list#qldm-item=3", "L 3")]);
        assert_eq!(
            v.entries.iter().map(|e| (e.number, e.untitled)).collect::<Vec<_>>(),
            [(1, false), (3, true)]
        );
        let empty = json!({"_type": "playlist", "entries": []});
        assert!(
            understand(empty, &page("https://s/list"))
                .unwrap_err()
                .why
                .contains("no video")
        );
    }

    #[test]
    fn seasons_and_episodes() {
        let two = season_and_episode;
        assert_eq!(two("Show S01E02: Name"), Some((1, 2)));
        assert_eq!(two("Series 13: 6. The Vanquishers"), Some((13, 6)));
        assert_eq!(
            (two("Series 13: The Vanquishers"), two("World Series 2. Final")),
            (None, None)
        );
        assert_eq!(
            (two("Show 1x02"), two("Show - Season 3, Episode 14")),
            (Some((1, 2)), Some((3, 14)))
        );
        assert_eq!(
            (two("Staffel 2 Folge 5"), two("Video 1920x1080"), two("Seen 5 times")),
            (Some((2, 5)), None, None)
        );
        assert_eq!((two("Se7en"), two("1080p s2"), two("The 4x4 test")), (None, None, None));
        assert_eq!(
            (
                season_in("Season 02"),
                season_in("https://s/x/season-4/"),
                season_in("Seasons of love")
            ),
            (Some(2), Some(4), None)
        );
        let list = |titles: [&str; 2]| {
            let entry = |t: &str| json!({"_type": "url", "url": "https://s/1", "title": t});
            let raw = json!({"_type": "playlist", "title": "L", "entries": titles.map(entry)});
            let v = understand(raw, &page("https://s/list")).unwrap();
            v.entries.iter().map(|e| (e.season, e.episode)).collect::<Vec<_>>()
        };
        assert_eq!(list(["A S01E01", "A S02E01"]), [(Some(1), Some(1)), (Some(2), Some(1))]);
        assert_eq!(list(["A S01E01", "Trailer"]), [(None, None), (None, None)]);
        assert!(is_for_lists("NRKTVSeries") && is_for_lists("YoutubeTab") && !is_for_lists("NRKTVEpisode"));
    }

    #[test]
    fn what_cannot_be_downloaded() {
        let e = |raw| understand(raw, &page("https://s/")).unwrap_err().why;
        assert!(e(json!({"live_status": "is_live"})).contains("live stream"));
        assert!(e(json!({"formats": [{"format_id": "1", "protocol": "https", "has_drm": true}]})).contains("DRM"));
        assert!(e(json!({"formats": [{"format_id": "1", "protocol": "rtmp"}]})).contains("unsupported video protocol"));
        assert!(e(json!(null)).contains("no video"));
    }

    #[test]
    fn complaints_for_people() {
        let r = |t: &str| {
            let u = reason(&format!("WARNING: x\nERROR: {t}\n"));
            (u.why, u.may_pass)
        };
        assert_eq!(
            r("[youtube] aaaaaaaaaaa: This video is unavailable"),
            ("This video is unavailable".into(), false)
        );
        assert_eq!(
            r("Unsupported URL: https://example.com/").0,
            "no video found on this page"
        );
        assert_eq!(
            r("[vimeo] 1: The web client only works when logged-in. Use --cookies, …").0,
            SIGN_IN
        );
        assert_eq!(
            r("[youtube] aaaaaaaaaaa: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for …").0,
            TOO_MANY
        );
        let (why, may_pass) = r(
            "[generic] x: Unable to download webpage: HTTPSConnection(host='nothing.invalid', port=443): Failed to resolve 'nothing.invalid' (caused by TransportError(\"x\"))",
        );
        assert!(
            may_pass && why.contains("Failed to resolve") && !why.contains("caused"),
            "{why}"
        );
        assert!(!r("[generic] x: Unable to download webpage: HTTP Error 404: Not Found (caused by <x>)").1);
        assert!(reason("Traceback\nboom").why.contains("boom"));
    }
}
