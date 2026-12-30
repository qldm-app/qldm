//! Commands for videos.

use std::path::PathBuf;

use clap::{Args, Subcommand, ValueEnum};
use qldm_ipc::video::{Choice, Entry, Found, InList, Kind, Page, Wish, seconds_of};
use qldm_ipc::{Client, Error, NewDownload, Reply, Request};

use crate::queue::{plain, secret, started, unexpected};
use crate::size;

#[derive(Subcommand)]
pub enum Video {
    /// List the available formats, subtitles or playlist entries
    Look {
        #[command(flatten)]
        page: From,
        /// Print as JSON
        #[arg(long)]
        json: bool,
        /// Show all formats, not only the best of each resolution
        #[arg(long)]
        all: bool,
    },
    /// Add a video or a playlist to the queue
    Add(Box<Add>),
}

#[derive(Args)]
pub struct From {
    url: String,
    /// Use the whole playlist if the address contains one
    #[arg(long)]
    list: bool,
    /// File containing the Cookie header (- = standard input)
    #[arg(long, value_name = "FILE")]
    cookie_file: Option<PathBuf>,
    /// User agent of the browser the cookies come from
    #[arg(long)]
    user_agent: Option<String>,
}

#[derive(Args)]
pub struct Add {
    #[command(flatten)]
    page: From,
    /// Maximum resolution, e.g. 1080 (default: best available)
    #[arg(short, long)]
    quality: Option<u32>,
    /// `mp4` is the most compatible, `any` allows higher resolutions; the others are audio only
    #[arg(short, long, value_enum, default_value_t = Format::Mp4)]
    format: Format,
    /// Subtitle languages to embed, e.g. en,de
    #[arg(long, value_delimiter = ',')]
    subtitles: Vec<String>,
    /// Audio language
    #[arg(long)]
    audio: Option<String>,
    /// Download only a part, e.g. 1:20-3:45, or 1:20- for the rest
    #[arg(long, value_name = "FROM-TO", value_parser = part)]
    part: Option<(f64, f64)>,
    /// Destination folder (default: category or download folder)
    #[arg(short, long)]
    dir: Option<PathBuf>,
    /// Save the videos of a playlist without a folder of their own and without numbers
    #[arg(long)]
    flat: bool,
    /// Add in paused state
    #[arg(long)]
    paused: bool,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Format {
    Mp4,
    Any,
    Mp3,
    M4a,
    Opus,
}

fn part(text: &str) -> Result<(f64, f64), String> {
    let (from, to) = text.split_once('-').ok_or("use FROM-TO, such as 1:20-3:45")?;
    let time = |text: &str, empty: f64| match text.trim() {
        "" => Some(empty),
        text => seconds_of(text),
    };
    match (time(from, 0.0), time(to, qldm_ipc::video::END)) {
        (Some(from), Some(to)) if from < to => Ok((from, to)),
        _ => Err("use FROM-TO, such as 1:20-3:45".into()),
    }
}

type Done<T = ()> = Result<T, Error>;

fn look(client: &mut Client, page: &From) -> Done<(Found, Option<String>)> {
    let cookie = secret(page.cookie_file.clone())?;
    let ask = Page {
        url: page.url.clone(),
        title: None,
        list: page.list,
        referer: None,
        user_agent: page.user_agent.clone(),
        cookie: cookie.clone(),
        ..Default::default()
    };
    match client.call(Request::LookUp(ask))? {
        Reply::Found(found) => Ok((*found, cookie)),
        _ => Err(unexpected()),
    }
}

fn clock(seconds: Option<f64>) -> String {
    let Some(s) = seconds.map(|s| s as u64) else {
        return String::new();
    };
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

fn line(c: &Choice) -> String {
    let what = match (c.kind, c.height) {
        (Kind::Audio, _) => "sound".to_string(),
        (_, Some(h)) => format!(
            "{h}p{}",
            c.fps.filter(|f| *f > 30).map_or(String::new(), |f| f.to_string())
        ),
        (_, None) => "video".to_string(),
    };
    let size = c.bytes.map_or(String::new(), |b| {
        format!("{}{}", if c.about { "about " } else { "" }, size(b))
    });
    let hdr = if c.hdr { " HDR" } else { "" };
    format!("  {what:<8} {:<5} {:<10} {size}", c.ext, format!("{}{hdr}", c.codec))
}

fn show(found: &Found, all: bool) {
    println!(
        "{}  {}",
        plain(&found.title),
        found.seconds.map_or(String::new(), |s| clock(Some(s)))
    );
    let shown = |c: &&Choice| all || !c.more;
    found
        .choices
        .iter()
        .filter(shown)
        .for_each(|c| println!("{}", plain(&line(c))));
    let hidden = found.choices.iter().filter(|c| !shown(c)).count();
    if hidden > 0 {
        println!("  and {hidden} more with --all");
    }
    if !found.audio.is_empty() {
        let name = |a: &qldm_ipc::video::Audio| match a.name.as_str() {
            "" => a.language.clone(),
            name => format!("{} ({name})", a.language),
        };
        let all: Vec<_> = found.audio.iter().map(name).collect();
        println!("  audio: {}", plain(&all.join(", ")));
    }
    for c in &found.chapters {
        let (start, end) = (clock(Some(c.start)), clock(Some(c.end)));
        println!("  chapter: {:<17} {}", format!("{start}-{end}"), plain(&c.title));
    }
    for e in &found.entries {
        let episode = match (e.season, e.episode) {
            (Some(s), Some(e)) => format!("S{s:02}E{e:02}  "),
            _ => String::new(),
        };
        println!("{:>5}  {:>8}  {episode}{}", e.number, clock(e.seconds), plain(&e.title));
    }
    if !found.subtitles.is_empty() {
        let name = |s: &qldm_ipc::video::Subtitles| {
            format!(
                "{} ({}{})",
                s.language,
                s.name,
                if s.automatic { ", auto-generated" } else { "" }
            )
        };
        let all: Vec<_> = found.subtitles.iter().map(name).collect();
        println!("  subtitles: {}", plain(&all.join(", ")));
    }
}

fn add(client: &mut Client, add: Add) -> Done {
    let (found, cookie) = look(client, &add.page)?;
    let kind = if matches!(add.format, Format::Mp4 | Format::Any) {
        Kind::Video
    } else {
        Kind::Audio
    };
    let ext = match add.format {
        Format::Mp4 => "mp4",
        Format::Any => "",
        Format::Mp3 => "mp3",
        Format::M4a => "m4a",
        Format::Opus => "opus",
    };
    let dir = add.dir.map(std::path::absolute).transpose()?;
    let all = if found.entries.is_empty() {
        vec![(found.url, Some(found.title), None)]
    } else {
        let count = found.entries.len() as u32;
        let member = |e: Entry| {
            let list = InList {
                url: found.url.clone(),
                title: found.title.clone(),
                number: e.number,
                count,
                season: e.season,
                episode: e.episode,
                folder: !add.flat,
                numbered: !add.flat,
            };
            (e.url, (!e.untitled).then_some(e.title), Some(list))
        };
        found.entries.into_iter().map(member).collect()
    };
    for (url, title, list) in all {
        let wish = Wish {
            kind,
            title,
            height: add.quality,
            ext: ext.into(),
            formats: Vec::new(),
            subtitles: add.subtitles.clone(),
            audio: add.audio.clone(),
            part: add.part,
            member: None,
        };
        let new = NewDownload {
            url,
            dir: dir.clone(),
            cookie: cookie.clone(),
            user_agent: add.page.user_agent.clone(),
            paused: add.paused,
            video: Some(wish),
            list,
            ..Default::default()
        };
        let Reply::Download(d) = client.call(Request::Add(Box::new(new)))? else {
            return Err(unexpected());
        };
        println!("{}", d.id);
    }
    Ok(())
}

pub fn video(command: Video) -> Done {
    let mut client = started()?;
    match command {
        Video::Look { page, json, all } => {
            let (found, _) = look(&mut client, &page)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&found).map_err(std::io::Error::from)?
                );
            } else {
                show(&found, all);
            }
        }
        Video::Add(new) => add(&mut client, *new)?,
    }
    Ok(())
}
