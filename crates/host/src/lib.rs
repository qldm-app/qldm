//! Native messaging host for the browser extension.
//!
//! Based on `host.rs` of HyperDownload (MIT, see THIRD-PARTY-NOTICES.md).

#[cfg_attr(windows, path = "links_windows.rs")]
#[cfg_attr(target_os = "macos", path = "links_mac.rs")]
pub mod links;
pub mod look;
#[cfg(windows)]
pub mod parent;
pub mod register;
pub mod stores;

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use qldm_ipc::video::{Chapter, Found, Known, Page, Wish, each_chapter};
use qldm_ipc::{
    Address, Category, Client, Destination, Download, Error, Link, NewDownload, Reply, Request, State, Which,
};
use serde::{Deserialize, Serialize};

pub const HOST_NAME: &str = "qldm.host";
/// The extension in the installation folder, whose ID follows from the key in its manifest.
pub const OWN_ID: &str = "afekmgifefhfmdgnkmflkkccohfiphdm";
/// The second one was used up to version 0.6.1.
pub const FIREFOX_IDS: &[&str] = &["extension@qldm-app.github.io", "extension@qldm.invalid"];

/// Extensions that are allowed to use the host.
pub fn chromium_ids() -> impl Iterator<Item = &'static str> {
    std::iter::once(OWN_ID).chain(stores::STORES.chromium_ids())
}

const PROGRAM: &str = concat!("qldm-host ", env!("CARGO_PKG_VERSION"));
const LONGEST: usize = 1024 * 1024;
/// Browsers reject messages above 1 MB.
const LONGEST_ANSWER: usize = 1024 * 1024;
const MOST_ENTRIES: usize = 200;
const MOST_FOLDERS: usize = 12;
const PATIENCE: Duration = Duration::from_secs(10);

pub fn called_by_our_extension(args: &[String]) -> bool {
    let chromium = |a: &String| {
        a.strip_prefix("chrome-extension://")
            .is_some_and(|id| chromium_ids().any(|ours| ours == id.trim_end_matches('/')))
    };
    args.first().is_some_and(chromium) || args.get(1).is_some_and(|id| FIREFOX_IDS.contains(&id.as_str()))
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Message {
    Hello,
    Add(Box<Offer>),
    Video(Box<Offer>),
    /// The links on a page
    Links {
        page: Box<Offer>,
        links: Vec<Link>,
        /// They are the images on the page.
        #[serde(default)]
        images: bool,
    },
    Look(Box<Offer>),
    Take {
        page: Box<Offer>,
        wish: Box<Wish>,
        #[serde(default)]
        place: Destination,
        /// Each of them becomes a file, in a folder with the name of the video.
        #[serde(default)]
        chapters: Vec<Chapter>,
    },
    Folder {
        start: Option<PathBuf>,
    },
    Drop {
        id: i64,
    },
    List,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Offer {
    url: String,
    title: Option<String>,
    final_url: Option<String>,
    name: Option<String>,
    referrer: Option<String>,
    cookie: Option<String>,
    user_agent: Option<String>,
    size: Option<u64>,
    #[serde(default)]
    held: bool,
    known: Option<Box<Known>>,
    #[serde(default)]
    prepare: bool,
}

impl Offer {
    fn page(self) -> Page {
        Page {
            url: self.url,
            title: text(self.title),
            list: false,
            referer: text(self.referrer),
            user_agent: text(self.user_agent),
            cookie: text(self.cookie),
            known: self.known,
            entries: Vec::new(),
            links: Vec::new(),
        }
    }
}

#[derive(Serialize, Default)]
struct Answer {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    running: Option<bool>,
    /// The IDs of the extension in the stores.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stores: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    continued: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    downloads: Option<Vec<Shown>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    found: Option<Box<Found>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    folders: Vec<Folder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    look: Option<look::Look>,
}

#[derive(Serialize)]
struct Folder {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    dir: PathBuf,
}

#[derive(Serialize)]
struct Shown {
    id: i64,
    name: String,
    state: State,
    done: u64,
    total: Option<u64>,
    speed: u64,
}

pub fn serve(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    while let Some(message) = qldm_ipc::read::<serde_json::Value>(input, LONGEST)? {
        let mut answer = match serde_json::from_value::<Message>(message) {
            Ok(m) => handle(m).unwrap_or_else(|e| Answer {
                error: Some(e.to_string()),
                ..Default::default()
            }),
            Err(e) => Answer {
                error: Some(format!("invalid message: {e}")),
                ..Default::default()
            },
        };
        answer.look = look::look();
        qldm_ipc::write(output, &answer, LONGEST_ANSWER)?;
    }
    Ok(())
}

fn handle(message: Message) -> Result<Answer, Error> {
    let yes = Answer {
        ok: true,
        ..Default::default()
    };
    match message {
        Message::Hello => Ok(Answer {
            version: Some(env!("CARGO_PKG_VERSION")),
            running: Some(qldm_ipc::running(PROGRAM)?.is_some()),
            stores: stores::STORES.chromium_ids().collect(),
            ..yes
        }),
        Message::List => {
            let Some(mut client) = qldm_ipc::running(PROGRAM)? else {
                return Ok(Answer {
                    downloads: Some(Vec::new()),
                    ..yes
                });
            };
            let Reply::Downloads { items, .. } = client.call(Request::List { offset: 0, limit: 20 })? else {
                return Err(unexpected());
            };
            let unfinished = items.iter().filter(|d| d.state != State::Done);
            Ok(Answer {
                downloads: Some(unfinished.map(shown).collect()),
                ..yes
            })
        }
        Message::Drop { id } => {
            let mut client = qldm_ipc::started(PROGRAM)?;
            let Reply::Download(d) = client.call(Request::Get { id })? else {
                return Err(unexpected());
            };
            if now() - d.added_at > 60 {
                return Err(refuse("this download was already sent"));
            }
            forget(&mut client, id)?;
            Ok(yes)
        }
        Message::Video(offer) => {
            let url = offer.url.clone();
            qldm_ipc::started(PROGRAM)?.call(Request::Remember(offer.page()))?;
            let folder = qldm_ipc::data_dir()?;
            qldm_ipc::start_beside("qldm-desktop", &["--video", &url], &folder)?;
            Ok(yes)
        }
        Message::Links {
            page,
            mut links,
            images,
        } => {
            links.iter_mut().for_each(|l| l.picture |= images);
            let url = page.url.clone();
            let page = Page { links, ..page.page() };
            qldm_ipc::started(PROGRAM)?.call(Request::Remember(page))?;
            let folder = qldm_ipc::data_dir()?;
            qldm_ipc::start_beside(
                "qldm-desktop",
                &[if images { "--images" } else { "--links" }, &url],
                &folder,
            )?;
            Ok(yes)
        }
        Message::Look(offer) if offer.prepare && qldm_ipc::running(PROGRAM)?.is_none() => Ok(Answer::default()),
        Message::Look(offer) => {
            let mut client = qldm_ipc::started(PROGRAM)?;
            match client.call(Request::LookUp(offer.page())) {
                Ok(Reply::Found(mut found)) => {
                    found.entries.truncate(MOST_ENTRIES);
                    let folders = folders(&mut client)?;
                    Ok(Answer {
                        found: Some(found),
                        folders,
                        ..yes
                    })
                }
                Ok(_) => Err(unexpected()),
                Err(e) => Err(e),
            }
        }
        Message::Take {
            page,
            wish,
            place,
            chapters,
        } => {
            let mut client = qldm_ipc::started(PROGRAM)?;
            let page = page.page();
            let new = NewDownload {
                url: page.url,
                referer: page.referer,
                cookie: page.cookie,
                user_agent: page.user_agent,
                dir: place.dir,
                ..Default::default()
            };
            let name = text(place.name);
            let all = if chapters.is_empty() {
                vec![NewDownload {
                    video: Some(*wish),
                    name,
                    ..new
                }]
            } else {
                let folder = name.or_else(|| wish.title.clone()).unwrap_or_default();
                let one = |(wish, list)| NewDownload {
                    video: Some(wish),
                    list: Some(list),
                    ..new.clone()
                };
                each_chapter(&new.url, &folder, &chapters, &wish)
                    .into_iter()
                    .map(one)
                    .collect()
            };
            let mut first = None;
            for new in all {
                let Reply::Download(d) = client.call(Request::Add(Box::new(new)))? else {
                    return Err(unexpected());
                };
                first.get_or_insert(d.id);
            }
            show_that_it_runs();
            Ok(Answer { id: first, ..yes })
        }
        Message::Folder { start } => Ok(Answer {
            folders: pick(start).map(|dir| Folder { name: None, dir }).into_iter().collect(),
            ..yes
        }),
        Message::Add(offer) => {
            let mut client = qldm_ipc::started(PROGRAM)?;
            let known = continued(&mut client, &offer)?;
            let id = match known {
                Some(id) => id,
                None => take(&mut client, *offer)?,
            };
            let Reply::Download(now) = client.call(Request::Get { id })? else {
                return Err(unexpected());
            };
            if now.asks {
                show(&["--place", &id.to_string()]);
            } else {
                show_that_it_runs();
            }
            Ok(Answer {
                id: Some(id),
                continued: known.map(|_| true),
                ..yes
            })
        }
    }
}

fn shown(d: &Download) -> Shown {
    let name = d.file.as_ref().and_then(|f| f.file_name());
    let name = name.map(|n| n.to_string_lossy().into_owned());
    Shown {
        id: d.id,
        name: name.or_else(|| d.title.clone()).unwrap_or_else(|| "…".into()),
        state: d.state,
        done: d.done,
        total: d.total,
        speed: d.speed,
    }
}

fn unexpected() -> Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "unexpected response from the download service",
    )
    .into()
}

fn refuse(why: impl Into<String>) -> Error {
    io::Error::other(why.into()).into()
}

fn show_that_it_runs() {
    show(&["--tray"]);
}

fn show(args: &[&str]) {
    if let Ok(folder) = qldm_ipc::data_dir() {
        let _ = qldm_ipc::start_beside("qldm-desktop", args, &folder);
    }
}

fn folders(client: &mut Client) -> Result<Vec<Folder>, Error> {
    let Reply::Settings(settings) = client.call(Request::Settings)? else {
        return Err(unexpected());
    };
    let Reply::Downloads { items, .. } = client.call(Request::List { offset: 0, limit: 500 })? else {
        return Err(unexpected());
    };
    let usual = settings
        .download_dir
        .clone()
        .or_else(|| qldm_ipc::downloads_folder().ok());
    let category = |c: &Category| Folder {
        name: Some(c.name.clone()),
        dir: c.dir.clone(),
    };
    let mut all: Vec<Folder> = settings.video_category().map(category).into_iter().collect();
    all.extend(usual.map(|dir| Folder { name: None, dir }));
    all.extend(settings.categories.iter().map(category));
    let own = |d: &&Download| !d.list.as_ref().is_some_and(|l| l.folder);
    let mut last: Vec<&Download> = items.iter().filter(own).collect();
    last.sort_by_key(|d| -d.added_at);
    all.extend(last.iter().map(|d| Folder {
        name: None,
        dir: d.dir.clone(),
    }));
    let mut seen = std::collections::HashSet::new();
    all.retain(|f| seen.insert(f.dir.to_string_lossy().to_lowercase()));
    all.truncate(MOST_FOLDERS);
    Ok(all)
}

fn pick(start: Option<PathBuf>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title("Select a download folder");
    if let Some(start) = start.filter(|s| s.is_dir()) {
        dialog = dialog.set_directory(start);
    }
    #[cfg(windows)]
    {
        // SAFETY: asks for a number. Whoever clicked in the browser has it in front, and the dialog must not come up behind it.
        let browser = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        dialog = dialog.set_parent(&parent::Parent(browser as isize));
    }
    dialog.pick_folder()
}

fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs() as i64)
}

fn forget(client: &mut Client, id: i64) -> Result<(), Error> {
    let ids = vec![id];
    client.call(Request::Remove { ids, delete_file: true }).map(drop)
}

fn text(t: Option<String>) -> Option<String> {
    t.filter(|t| !t.trim().is_empty())
}

fn continued(client: &mut Client, offer: &Offer) -> Result<Option<i64>, Error> {
    let (true, Some(name), Some(size)) = (offer.held, &offer.name, offer.size.filter(|s| *s > 0)) else {
        return Ok(None);
    };
    let Reply::Downloads { items, .. } = client.call(Request::List { offset: 0, limit: 500 })? else {
        return Err(unexpected());
    };
    let is_it = |d: &&Download| {
        let file = d.file.as_ref().and_then(|f| f.file_name());
        d.state == State::Failed
            && d.video.is_none()
            && d.done > 0
            && d.total == Some(size)
            && file.is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(name))
    };
    let Some(old) = items.iter().find(is_it) else {
        return Ok(None);
    };
    client.call(Request::Change {
        id: old.id,
        priority: None,
        rate_limit: None,
        place: None,
        address: Some(Box::new(Address {
            url: offer.url.clone(),
            referer: text(offer.referrer.clone()),
            user_agent: text(offer.user_agent.clone()),
            cookie: text(offer.cookie.clone()),
            authorization: None,
        })),
    })?;
    let began = Instant::now();
    while began.elapsed() < PATIENCE {
        let Reply::Download(d) = client.call(Request::Get { id: old.id })? else {
            return Err(unexpected());
        };
        match d.state {
            State::Running if d.done > old.done => return Ok(Some(old.id)),
            State::Done => return Ok(Some(old.id)),
            State::Paused | State::Failed => return Ok(None),
            _ if d.error.is_some() => break,
            State::Running | State::Queued => std::thread::sleep(Duration::from_millis(30)),
        }
    }
    client.call(Request::Pause(Which::Ids(vec![old.id])))?;
    Ok(None)
}

fn take(client: &mut Client, offer: Offer) -> Result<i64, Error> {
    let new = NewDownload {
        fallback_url: text(offer.final_url).filter(|u| *u != offer.url),
        url: offer.url,
        name: text(offer.name),
        referer: text(offer.referrer),
        cookie: text(offer.cookie),
        user_agent: text(offer.user_agent),
        at_once: offer.held,
        ask: true,
        size: offer.size,
        ..Default::default()
    };
    let Reply::Download(d) = client.call(Request::Add(Box::new(new)))? else {
        return Err(unexpected());
    };
    if offer.held
        && let Err(e) = watch(client, d.id, offer.size)
    {
        let _ = forget(client, d.id);
        return Err(e);
    }
    Ok(d.id)
}

fn watch(client: &mut Client, id: i64, size: Option<u64>) -> Result<(), Error> {
    let began = Instant::now();
    while began.elapsed() < PATIENCE {
        let Reply::Download(d) = client.call(Request::Get { id })? else {
            return Err(unexpected());
        };
        if let Some(why) = &d.error {
            return Err(refuse(why.clone()));
        }
        match d.state {
            State::Running if d.file.is_some() => return compare(&d, size),
            State::Done => return compare(&d, size),
            State::Paused if d.asks && d.file.is_some() => return compare(&d, size),
            State::Paused | State::Failed => return Err(refuse("the download was stopped")),
            State::Running | State::Queued => std::thread::sleep(Duration::from_millis(30)),
        }
    }
    Err(refuse("the server did not respond in time"))
}

fn compare(d: &Download, size: Option<u64>) -> Result<(), Error> {
    if let (Some(browser), Some(ours)) = (size.filter(|&s| s > 0), d.total)
        && browser != ours
    {
        return Err(refuse(format!(
            "the server sent another file ({ours} bytes instead of {browser})"
        )));
    }
    let page = |t: &String| t.trim_start().to_ascii_lowercase().starts_with("text/html");
    if d.content_type.as_ref().is_some_and(page) {
        return Err(refuse("the server sent a web page instead of the file"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_extension_calls_the_host() {
        let called = |args: &[&str]| called_by_our_extension(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        let ours = format!("chrome-extension://{}/", OWN_ID);
        assert!(called(&[&ours]) && called(&[&ours, "--parent-window=0"]));
        assert!(called(&[r"C:\x\firefox.json", FIREFOX_IDS[0]]));
        assert!(!called(&[]));
        assert!(!called(&["chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/"]));
        assert!(!called(&[r"C:\x\firefox.json", "other@example.com"]));
    }

    #[test]
    fn the_extension_agrees() {
        let file = |name: &str| {
            std::fs::read_to_string(format!("{}/../../extension/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
        };
        assert!(file("background.js").contains(&format!("const HOST = \"{HOST_NAME}\";")));
        let manifest: serde_json::Value = serde_json::from_str(&file("manifest.json")).unwrap();
        assert_eq!(manifest["browser_specific_settings"]["gecko"]["id"], FIREFOX_IDS[0]);
        assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    }
}
