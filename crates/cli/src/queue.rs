//! Commands for the queue of the daemon.

use std::io::{self, Read};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Subcommand, ValueEnum};
use qldm_ipc::torrent::Wish;
use qldm_ipc::{Address, Client, Destination, Download, Error, NewDownload, Place, Reply, Request, State, Which};

use crate::{parse_rate, parse_sha256, size};

#[derive(Subcommand)]
pub enum Queue {
    /// Add a download to the queue
    Add(Box<New>),
    /// List downloads in queue order
    List {
        /// Print as JSON
        #[arg(long)]
        json: bool,
    },
    /// Pause downloads
    Pause(Selection),
    /// Resume paused downloads, or failed ones by ID
    Resume(Selection),
    /// Remove downloads and delete their unfinished files
    Remove {
        #[arg(required = true)]
        ids: Vec<i64>,
        /// Also delete completed files
        #[arg(long)]
        delete_file: bool,
    },
    /// Remove completed downloads from the list, keeping their files
    Clear,
    /// Move a download within its priority
    Move { id: i64, to: To },
    /// Change the priority, speed limit, address, name or folder
    Set {
        id: i64,
        /// Priority; higher values start first
        #[arg(long, allow_negative_numbers = true, required_unless_present_any = ["limit", "url", "dir", "output"])]
        priority: Option<i32>,
        /// Speed limit in bytes per second, e.g. 500K or 2M (0 = unlimited)
        #[arg(long, value_parser = parse_rate)]
        limit: Option<u32>,
        /// New address, e.g. if the old one has expired
        #[arg(long)]
        url: Option<String>,
        /// Destination folder; completed files are moved
        #[arg(short, long)]
        dir: Option<PathBuf>,
        /// File name, without changing the extension
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Show all settings, or change one: `settings max_active 5`
    Settings {
        #[arg(requires = "value")]
        name: Option<String>,
        /// Value as JSON; quotes are optional for text
        value: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum Daemon {
    /// Start the service
    Start,
    /// Stop the service; downloads resume at the next start
    Stop,
    /// Show the service status
    Status,
}

#[derive(Args)]
pub struct New {
    /// URL, magnet link or .torrent file
    url: String,
    /// Destination folder (default: category or download folder)
    #[arg(short, long)]
    dir: Option<PathBuf>,
    /// File name (default: from the server)
    #[arg(short, long)]
    output: Option<String>,
    #[arg(long, conflicts_with = "dir")]
    category: Option<String>,
    /// Referer header
    #[arg(long)]
    referer: Option<String>,
    #[arg(long)]
    user_agent: Option<String>,
    /// File containing the Cookie header (- = standard input)
    // (not the value itself: other programs can read a command line)
    #[arg(long, value_name = "FILE")]
    cookie_file: Option<PathBuf>,
    /// File containing the Authorization header (- = standard input)
    #[arg(long, value_name = "FILE")]
    authorization_file: Option<PathBuf>,
    /// Expected SHA-256 checksum
    #[arg(long, value_parser = parse_sha256)]
    sha256: Option<String>,
    /// Number of connections (0 = default)
    #[arg(short = 'x', long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=32))]
    connections: u32,
    /// Speed limit in bytes per second, e.g. 500K or 2M
    #[arg(long, value_parser = parse_rate, default_value = "0")]
    limit: u32,
    /// Priority; higher values start first
    #[arg(long, default_value_t = 0, allow_negative_numbers = true)]
    priority: i32,
    /// Add in paused state
    #[arg(long)]
    paused: bool,
    /// File numbers to download from a torrent, see `qldm torrent files`
    #[arg(long, value_delimiter = ',')]
    files: Option<Vec<usize>>,
}

#[derive(Args)]
#[group(required = true, multiple = false)]
pub struct Selection {
    ids: Vec<i64>,
    #[arg(long)]
    all: bool,
}

impl From<Selection> for Which {
    fn from(s: Selection) -> Which {
        if s.all { Which::All } else { Which::Ids(s.ids) }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum To {
    First,
    Last,
    Up,
    Down,
}

type Done<T = ()> = Result<T, Error>;

const PROGRAM: &str = concat!("qldm ", env!("CARGO_PKG_VERSION"));

pub fn started() -> Done<Client> {
    qldm_ipc::started(PROGRAM)
}

pub fn secret(file: Option<PathBuf>) -> io::Result<Option<String>> {
    let Some(file) = file else { return Ok(None) };
    let mut text = String::new();
    if file.as_os_str() == "-" {
        io::stdin().read_to_string(&mut text)?;
    } else {
        text =
            std::fs::read_to_string(&file).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", file.display())))?;
    }
    Ok(Some(text.trim_end_matches(['\r', '\n']).to_string()))
}

fn everything(client: &mut Client) -> Done<Vec<Download>> {
    let mut all: Vec<Download> = Vec::new();
    loop {
        let request = Request::List {
            offset: all.len(),
            limit: qldm_ipc::MOST_LISTED,
        };
        let Reply::Downloads { total, items } = client.call(request)? else {
            return Err(unexpected());
        };
        if items.is_empty() || all.len() + items.len() >= total {
            all.extend(items);
            return Ok(all);
        }
        all.extend(items);
    }
}

pub fn unexpected() -> Error {
    io::Error::new(io::ErrorKind::InvalidData, "unexpected response from the service").into()
}

pub fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

fn line(d: &Download) -> String {
    let state = match d.state {
        _ if d.asks => "asks",
        State::Queued => "queued",
        State::Running => "running",
        State::Paused => "paused",
        State::Done => "done",
        State::Failed => "failed",
    };
    let about = if d.about { "about " } else { "" };
    let progress = match d.total {
        Some(total) if total > 0 && d.state != State::Done => {
            format!("{:.1}% of {about}{}", d.done as f64 * 100.0 / total as f64, size(total))
        }
        _ => size(d.done),
    };
    let speed = if d.state == State::Running {
        format!("{}/s", size(d.speed))
    } else {
        String::new()
    };
    let named = d.title.as_ref().unwrap_or(&d.url);
    let what = d.file.as_ref().map_or(named.clone(), |f| f.display().to_string());
    let error = d
        .error
        .as_ref()
        .or(d.note.as_ref())
        .map(|e| format!("  ({e})"))
        .unwrap_or_default();
    plain(&format!(
        "{:>5}  {state:<7}  {progress:<20}  {speed:<14}  {what}{error}",
        d.id
    ))
}

pub fn queue(command: Queue) -> Done {
    let request = match command {
        Queue::Add(new) => {
            let new = *new;
            let file = !new.url.contains("://") && new.url.to_ascii_lowercase().ends_with(".torrent");
            let url = match file {
                true => crate::torrent::read(&mut started()?, &new.url)?.link,
                false => new.url,
            };
            Request::Add(Box::new(NewDownload {
                url,
                torrent: new.files.map(|files| Wish { files: Some(files) }),
                dir: new.dir.map(std::path::absolute).transpose()?,
                name: new.output,
                category: new.category,
                referer: new.referer,
                user_agent: new.user_agent,
                cookie: secret(new.cookie_file)?,
                authorization: secret(new.authorization_file)?,
                sha256: new.sha256,
                connections: new.connections,
                rate_limit: new.limit,
                priority: new.priority,
                paused: new.paused,
                ..Default::default()
            }))
        }
        Queue::List { json } => {
            let all = everything(&mut started()?)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&all).map_err(io::Error::from)?);
            } else {
                all.iter().for_each(|d| println!("{}", line(d)));
            }
            return Ok(());
        }
        Queue::Pause(which) => Request::Pause(which.into()),
        Queue::Resume(which) => Request::Resume(which.into()),
        Queue::Remove { ids, delete_file } => Request::Remove { ids, delete_file },
        Queue::Clear => Request::ClearFinished,
        Queue::Move { id, to } => Request::Move {
            id,
            to: match to {
                To::First => Place::First,
                To::Last => Place::Last,
                To::Up => Place::Up,
                To::Down => Place::Down,
            },
        },
        Queue::Set {
            id,
            priority,
            limit,
            url,
            dir,
            output,
        } => Request::Change {
            id,
            priority,
            rate_limit: limit,
            address: url.map(|url| {
                Box::new(Address {
                    url,
                    ..Default::default()
                })
            }),
            place: match (dir, output) {
                (None, None) => None,
                (dir, name) => Some(Box::new(Destination {
                    dir: dir.map(std::path::absolute).transpose()?,
                    name,
                })),
            },
        },
        Queue::Settings {
            name: Some(name),
            value: Some(value),
        } => {
            let value = serde_json::from_str(&value).unwrap_or(serde_json::Value::String(value));
            Request::ChangeSettings([(name, value)].into_iter().collect())
        }
        Queue::Settings { .. } => Request::Settings,
    };
    match started()?.call(request)? {
        Reply::Download(d) => println!("{}", d.id),
        Reply::Settings(s) => println!("{}", serde_json::to_string_pretty(&s).map_err(io::Error::from)?),
        _ => {}
    }
    Ok(())
}

pub fn daemon(command: Daemon) -> Done<ExitCode> {
    match command {
        Daemon::Start => drop(started()?),
        Daemon::Stop => {
            let Some(mut client) = qldm_ipc::running(PROGRAM)? else {
                return Ok(ExitCode::SUCCESS);
            };
            client.call(Request::Shutdown)?;
            while client.call(Request::Status).is_ok() {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        Daemon::Status => {
            let Some(mut client) = qldm_ipc::running(PROGRAM)? else {
                println!("not running");
                return Ok(ExitCode::from(crate::EXIT_PAUSED));
            };
            let Reply::Status(s) = client.call(Request::Status)? else {
                return Err(unexpected());
            };
            println!(
                "running: version {}, process {}, data in {}",
                s.daemon,
                s.pid,
                s.data_dir.display()
            );
            println!("{} running, {} queued, {}/s", s.running, s.queued, size(s.speed));
        }
    }
    Ok(ExitCode::SUCCESS)
}
