//! Reads RSS and Atom feeds, and downloads their new items.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use qldm_engine::Source;
use qldm_ipc::feed::{Contents, Feed, Item, fits};
use qldm_ipc::video::{Kind, Wish};
use qldm_ipc::{Code, NewDownload, Problem};
use roxmltree::{Document, Node};
use url::Url;

use crate::queue::Queue;

const EVERY: Duration = Duration::from_secs(30 * 60);
const LARGEST: usize = 16 << 20;
const MOST: usize = 500;

/// An item, and what identifies it when its address changes
type Entry = (String, Item);

#[derive(Default)]
struct Known {
    url: String,
    title: String,
    entries: Vec<Entry>,
    read_at: Option<i64>,
    error: Option<String>,
    looked: Option<Instant>,
}

#[derive(Default)]
pub struct Feeds {
    all: Mutex<HashMap<u32, Known>>,
    /// Only one thread at a time reads feeds, so that no item is added twice.
    reading: Mutex<()>,
}

fn failed(why: impl std::fmt::Display) -> Problem {
    Problem::new(Code::Failed, why.to_string())
}

impl Queue {
    pub fn watch_feeds(self: &Arc<Queue>) {
        let queue = self.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(5));
                for feed in queue.settings().feeds {
                    if !queue.is_held() && queue.feeds.is_due(&feed) {
                        queue.read_feed(&feed);
                    }
                }
            }
        });
    }

    fn feed_of(&self, id: u32) -> Result<Feed, Problem> {
        let feed = self.settings().feeds.into_iter().find(|f| f.id == id);
        feed.ok_or_else(|| Problem::new(Code::NotFound, format!("there is no feed {id}")))
    }

    pub fn feed(&self, id: u32, again: bool) -> Result<Contents, Problem> {
        let feed = self.feed_of(id)?;
        if again || self.feeds.is_new(&feed) {
            self.read_feed(&feed);
        }
        let added = self.store().items_of(id).map_err(failed)?;
        let all = self.feeds.all.lock().unwrap();
        let Some(known) = all.get(&id) else {
            return Ok(Contents::default());
        };
        let items = known.entries.iter().map(|(key, item)| Item {
            added: added.get(key).copied().unwrap_or(false),
            ..item.clone()
        });
        Ok(Contents {
            title: known.title.clone(),
            items: items.collect(),
            read_at: known.read_at,
            error: known.error.clone(),
        })
    }

    pub fn take_items(&self, id: u32, urls: &[String]) -> Result<(), Problem> {
        let feed = self.feed_of(id)?;
        let entries: Vec<Entry> = {
            let all = self.feeds.all.lock().unwrap();
            let entries = all.get(&id).map(|k| k.entries.as_slice()).unwrap_or_default();
            entries.iter().filter(|(_, i)| urls.contains(&i.url)).cloned().collect()
        };
        for (key, item) in entries {
            self.take_item(&feed, &item)?;
            self.store().note_items(id, &[(key, true)]).map_err(failed)?;
        }
        Ok(())
    }

    fn read_feed(&self, feed: &Feed) {
        let _reading = self.feeds.reading.lock().unwrap();
        let found = fetch(feed);
        let new = match &found {
            Ok((_, entries)) => self.new_items(feed, entries).unwrap_or_default(),
            Err(e) => {
                self.log().write(format!("feed {}: {}", feed.id, e.message));
                Vec::new()
            }
        };
        {
            let mut all = self.feeds.all.lock().unwrap();
            let known = all.entry(feed.id).or_default();
            if known.url != feed.url {
                *known = Known {
                    url: feed.url.clone(),
                    ..Default::default()
                };
            }
            known.looked = Some(Instant::now());
            known.error = found.as_ref().err().map(|e| e.message.clone());
            if let Ok((title, entries)) = found {
                (known.title, known.entries) = (title, entries);
                known.read_at = Some(Timestamp::now().as_second());
            }
        }
        for (key, item) in new {
            let taken = self.take_item(feed, &item);
            let done = match &taken {
                Ok(()) => true,
                // Another try would not help.
                Err(e) => e.code == Code::Invalid,
            };
            if let Err(e) = &taken {
                self.log()
                    .write(format!("feed {}: an item was not added: {}", feed.id, e.message));
            }
            if done {
                let _ = self.store().note_items(feed.id, &[(key, taken.is_ok())]);
            }
        }
    }

    /// The items to download now. The first time, all items are old.
    fn new_items(&self, feed: &Feed, entries: &[Entry]) -> std::io::Result<Vec<Entry>> {
        let known = self.store().items_of(feed.id)?;
        let unknown = entries.iter().filter(|(key, _)| !known.contains_key(key));
        let is_wanted = |item: &Item| !known.is_empty() && feed.automatic && fits(&feed.words, &item.title);
        let (new, old): (Vec<_>, Vec<_>) = unknown.partition(|(_, item)| is_wanted(item));
        let old: Vec<_> = old.into_iter().map(|(key, _)| (key.clone(), false)).collect();
        self.store().note_items(feed.id, &old)?;
        // The oldest first, as they were published.
        Ok(new.into_iter().rev().cloned().collect())
    }

    fn take_item(&self, feed: &Feed, item: &Item) -> Result<(), Problem> {
        let mut new = NewDownload {
            url: item.url.clone(),
            dir: feed.dir.clone(),
            queue: Some(feed.queue),
            ..Default::default()
        };
        if item.is_page {
            new.video = Some(Wish {
                kind: if feed.sound { Kind::Audio } else { Kind::Video },
                title: Some(item.title.clone()).filter(|t| !t.is_empty()),
                height: feed.height.filter(|_| !feed.sound),
                ext: match (feed.sound, feed.height) {
                    (true, _) => "m4a".into(),
                    (_, Some(_)) => "mp4".into(),
                    _ => String::new(),
                },
                ..Default::default()
            });
        } else if item.is_torrent {
            let source = Source {
                url: item.url.clone(),
                ..Default::default()
            };
            let (_, bytes) = qldm_engine::fetch_small(source, qldm_torrent::LARGEST).map_err(|e| failed(e.why))?;
            new.url = self.learn_torrent(&bytes)?.link;
        } else {
            new.name = name_of(item);
        }
        self.add(new).map(drop)
    }
}

impl Feeds {
    fn is_new(&self, feed: &Feed) -> bool {
        self.all.lock().unwrap().get(&feed.id).is_none_or(|k| k.url != feed.url)
    }

    fn is_due(&self, feed: &Feed) -> bool {
        let looked = self.all.lock().unwrap().get(&feed.id).and_then(|k| k.looked);
        self.is_new(feed) || looked.is_none_or(|at| at.elapsed() > EVERY)
    }
}

/// A name from the title, because the addresses of many podcasts have none that says something.
fn name_of(item: &Item) -> Option<String> {
    let url = Url::parse(&item.url).ok().filter(|u| u.scheme() != "magnet")?;
    let (_, extension) = url.path_segments()?.next_back()?.rsplit_once('.')?;
    let is_usual = (2..=5).contains(&extension.len()) && extension.bytes().all(|b| b.is_ascii_alphanumeric());
    let title = match item.title.rsplit_once('.') {
        Some((title, end)) if end.eq_ignore_ascii_case(extension) => title,
        _ => &item.title,
    };
    (is_usual && !title.trim().is_empty()).then(|| format!("{}.{extension}", title.trim()))
}

fn is_torrent(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| u.scheme() != "magnet" && u.path().to_ascii_lowercase().ends_with(".torrent"))
}

fn fetch(feed: &Feed) -> Result<(String, Vec<Entry>), Problem> {
    let source = Source {
        url: feed.url.clone(),
        ..Default::default()
    };
    let (address, bytes) = qldm_engine::fetch_small(source, LARGEST).map_err(|e| failed(e.why))?;
    let address = Url::parse(&address).map_err(failed)?;
    read(&text_of(&bytes), &address).ok_or_else(|| failed("this address is not a feed"))
}

/// Decodes a document with the encoding that its first line names.
fn text_of(bytes: &[u8]) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).into_owned();
    let named = head.split_once("encoding=").and_then(|(_, rest)| {
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        rest[1..].split(quote).next()
    });
    let encoding = named.and_then(|n| encoding_rs::Encoding::for_label(n.as_bytes()));
    encoding.unwrap_or(encoding_rs::UTF_8).decode(bytes).0.into_owned()
}

fn read(text: &str, address: &Url) -> Option<(String, Vec<Entry>)> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let document = Document::parse_with_options(text.trim_start(), options).ok()?;
    let root = document.root_element();
    let is = |n: &Node, names: &[&str]| n.is_element() && names.contains(&n.tag_name().name());
    if !is(&root, &["rss", "RDF", "feed"]) {
        return None;
    }
    let head = root.children().find(|n| is(n, &["channel"])).unwrap_or(root);
    let items = root.descendants().filter(|n| is(n, &["item", "entry"]));
    let mut found: Vec<Entry> = Vec::new();
    for entry in items.filter_map(|n| entry(n, address)).take(MOST) {
        if !found.iter().any(|(key, _)| *key == entry.0) {
            found.push(entry);
        }
    }
    Some((inside(head, "title").unwrap_or_default(), found))
}

fn inside(node: Node, name: &str) -> Option<String> {
    let child = node
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == name)?;
    let text: String = child
        .descendants()
        .filter_map(|n| n.text().filter(|_| n.is_text()))
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(text).filter(|t| !t.is_empty())
}

fn entry(node: Node, address: &Url) -> Option<Entry> {
    let named = |name: &'static str| {
        node.descendants()
            .filter(move |n| n.is_element() && n.tag_name().name() == name)
    };
    let address_of = |text: &str| {
        let url = address.join(text.trim()).ok()?;
        matches!(url.scheme(), "http" | "https" | "magnet").then(|| url.to_string())
    };
    let enclosed = |n: Node, url: &'static str| {
        let url = address_of(n.attribute(url)?)?;
        let is_torrent = n.attribute("type").is_some_and(|t| t.contains("bittorrent")) || is_torrent(&url);
        let size = n.attribute("length").and_then(|l| l.trim().parse::<u64>().ok());
        // Some feeds give the size of the torrent file.
        let least = if is_torrent { qldm_torrent::LARGEST as u64 } else { 1 };
        Some((url, size.filter(|s| *s > least), is_torrent))
    };
    // RSS has the attribute `url`, Atom a link with `rel="enclosure"`.
    let atom = |rel: &'static str| {
        named("link")
            .filter(move |n: &Node| n.attribute("rel").unwrap_or("alternate") == rel)
            .find_map(|n| enclosed(n, "href"))
    };
    let magnet = named("magnetURI").find_map(|n| address_of(n.text()?));
    let file = magnet
        .map(|m| (m, None, false))
        .or_else(|| named("enclosure").find_map(|n| enclosed(n, "url")))
        .or_else(|| atom("enclosure"));
    let length = named("contentLength").find_map(|n| n.text()?.trim().parse().ok());
    let (url, size, is_torrent, is_page) = match file {
        Some((url, size, is_torrent)) => (url, length.or(size), is_torrent, false),
        None => {
            let of_rss = inside(node, "link").and_then(|l| address_of(&l));
            let url = of_rss.or_else(|| Some(atom("alternate")?.0))?;
            let is_torrent = is_torrent(&url);
            let is_page = !is_torrent && !url.starts_with("magnet:");
            (url, length, is_torrent, is_page)
        }
    };
    let time = |text: String| {
        let of_rss = || jiff::fmt::rfc2822::parse(&text).ok().map(|t| t.timestamp());
        text.parse::<Timestamp>().ok().or_else(of_rss).map(|t| t.as_second())
    };
    let at = ["pubDate", "published", "updated", "date"]
        .into_iter()
        .find_map(|name| inside(node, name))
        .and_then(time);
    let key = inside(node, "guid")
        .or_else(|| inside(node, "id"))
        .unwrap_or_else(|| url.clone());
    let title: String = inside(node, "title").unwrap_or_default().chars().take(300).collect();
    let item = Item {
        title,
        url,
        at,
        size,
        is_page,
        is_torrent,
        added: false,
    };
    Some((key, item))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(text: &str) -> (String, Vec<Item>) {
        let (title, all) = read(text, &Url::parse("https://example.org/feeds/all.xml").unwrap()).unwrap();
        (title, all.into_iter().map(|(_, item)| item).collect())
    }

    #[test]
    fn torrents_and_podcasts() {
        let text = r#"<?xml version="1.0"?>
<rss version="2.0" xmlns:torrent="http://xmlns.ezrss.it/0.1/">
<channel><title>Harbour
  news</title><link>https://example.org/</link>
<item><title>One &amp; two</title><guid isPermaLink="false">1</guid><link>https://example.org/1</link>
  <pubDate>Wed, 30 Dec 2026 10:00:00 +0000</pubDate>
  <enclosure url="https://example.org/1.mp3" length="5000000" type="audio/mpeg"/></item>
<item><title><![CDATA[Three]]></title><link>https://example.org/3</link>
  <torrent:contentLength>700000000</torrent:contentLength>
  <torrent:magnetURI>magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567</torrent:magnetURI>
  <enclosure url="https://example.org/3.torrent" length="20000" type="application/x-bittorrent"/></item>
<item><title>Four</title><enclosure url="/4.torrent" length="20000"/></item>
<item><title>Four again</title><guid isPermaLink="false">1</guid><link>https://example.org/5</link></item>
<item><title>Six</title><enclosure url="/six/torrent/" length="1333084160" type="application/x-bittorrent"/></item>
<item><title>Nothing</title></item>
<item><title>Bad</title><link>file:///C:/secret</link></item>
</channel></rss>"#;
        let (title, all) = items(text);
        assert_eq!((title.as_str(), all.len()), ("Harbour news", 4));
        assert_eq!(
            (all[0].title.as_str(), all[0].size, all[0].at),
            ("One & two", Some(5_000_000), Some(1_798_624_800))
        );
        assert!(all[1].url.starts_with("magnet:") && all[1].size == Some(700_000_000));
        assert_eq!(
            (all[2].url.as_str(), all[2].size),
            ("https://example.org/4.torrent", None)
        );
        assert!(all.iter().all(|i| !i.is_page));
        assert_eq!(
            all.iter().map(|i| i.is_torrent).collect::<Vec<_>>(),
            [false, false, true, true]
        );
        assert_eq!(name_of(&all[0]).as_deref(), Some("One & two.mp3"));
        assert_eq!((all[3].size, name_of(&all[3])), (Some(1_333_084_160), None));
    }

    #[test]
    fn pages_of_an_atom_feed() {
        let text = r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/">
<title>Films</title><link rel="alternate" href="https://example.org/"/>
<entry><id>a:1</id><title>Tide</title><link rel="alternate" href="https://example.org/watch?v=1"/>
  <published>2026-12-30T10:00:00+00:00</published>
  <media:group><media:title>Other</media:title></media:group></entry>
<entry><id>a:2</id><title>Song</title><link href="/2"/><link rel="enclosure" href="/2.mp3" length="900"/></entry>
</feed>"#;
        let (title, all) = items(text);
        assert_eq!(title, "Films");
        assert_eq!(
            (all[0].url.as_str(), all[0].is_page),
            ("https://example.org/watch?v=1", true)
        );
        assert_eq!(all[0].at, Some(1_798_624_800));
        assert_eq!(
            (all[1].url.as_str(), all[1].is_page),
            ("https://example.org/2.mp3", false)
        );
    }

    #[test]
    fn other_encodings_and_other_documents() {
        let text = b"<?xml version=\"1.0\" encoding=\"windows-1251\"?><rss><channel><title>\xCD\xEE\xE2\xEE\xF1\xF2\xE8</title></channel></rss>";
        assert_eq!(
            items(&text_of(text)).0,
            "\u{41d}\u{43e}\u{432}\u{43e}\u{441}\u{442}\u{438}"
        );
        let address = Url::parse("https://example.org/").unwrap();
        for no in ["", "<html><head/></html>", "{}", "<rss><channel>"] {
            assert!(read(no, &address).is_none(), "{no}");
        }
    }
}
