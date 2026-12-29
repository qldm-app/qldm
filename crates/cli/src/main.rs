//! Command-line client.

#[cfg(windows)]
mod browser;
#[cfg(windows)]
mod queue;
#[cfg(windows)]
mod torrent;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod video;

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use qldm_engine::{Download, PART_EXT, Phase, Request, Saved, Status};

const EXIT_PAUSED: u8 = 3;

#[derive(Parser)]
#[command(name = "qldm", version, about = "Download manager for HTTP, videos and torrents")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Download a file, or resume an interrupted download
    Get {
        url: String,
        /// Destination folder
        #[arg(short, long, default_value = ".")]
        dir: PathBuf,
        /// File name (default: from the server)
        #[arg(short, long)]
        output: Option<String>,
        /// Referer header
        #[arg(long)]
        referer: Option<String>,
        /// Start a new download instead of resuming an existing one
        #[arg(long)]
        no_resume: bool,
        #[command(flatten)]
        transfer: Transfer,
    },
    /// Resume a download from its .qlpart.json file
    Resume {
        journal: PathBuf,
        #[command(flatten)]
        transfer: Transfer,
    },
    /// Manage the download queue
    #[cfg(windows)]
    #[command(subcommand)]
    Queue(queue::Queue),
    /// Download videos from web pages
    #[cfg(windows)]
    #[command(subcommand)]
    Video(video::Video),
    /// Manage the background service
    #[cfg(windows)]
    #[command(subcommand)]
    Daemon(queue::Daemon),
    /// Manage browser integration
    #[cfg(windows)]
    #[command(subcommand)]
    Browser(browser::Browser),
    /// Manage torrents
    #[cfg(windows)]
    #[command(subcommand)]
    Torrent(torrent::Torrent),
    /// Check for updates
    #[cfg(windows)]
    Update {
        /// Download and install the update, then restart QLDM
        #[arg(long)]
        install: bool,
    },
}

#[derive(Args)]
struct Transfer {
    /// Number of connections (0 = automatic)
    #[arg(short = 'x', long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=32))]
    connections: u8,
    /// Speed limit in bytes per second, e.g. 500K or 2M
    #[arg(long, value_parser = parse_rate, default_value = "0")]
    limit: u32,
    /// Expected SHA-256 checksum
    #[arg(long, value_parser = parse_sha256)]
    sha256: Option<String>,
    /// Print only errors and the path of the completed file
    #[arg(short, long)]
    quiet: bool,
}

fn parse_rate(s: &str) -> Result<u32, String> {
    let (digits, unit) = match s.trim().to_ascii_uppercase() {
        s if s.ends_with('K') => (s[..s.len() - 1].to_string(), 1024.0),
        s if s.ends_with('M') => (s[..s.len() - 1].to_string(), 1024.0 * 1024.0),
        s => (s, 1.0),
    };
    let rate = digits
        .parse::<f64>()
        .map_err(|_| "enter a number, optionally followed by K or M")?
        * unit;
    if (0.0..=f64::from(u32::MAX)).contains(&rate) {
        Ok(rate as u32)
    } else {
        Err("out of range".into())
    }
}

fn parse_sha256(s: &str) -> Result<String, String> {
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(s.to_ascii_lowercase())
    } else {
        Err("a SHA-256 checksum must have 64 hexadecimal characters".into())
    }
}

fn unfinished(dir: &Path, url: &str) -> Option<PathBuf> {
    let suffix = format!(".{PART_EXT}.json");
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(&suffix)))
        .find(|p| Saved::read(p).is_ok_and(|s| s.url == url))
}

fn start(command: Command) -> std::io::Result<(Download, Transfer)> {
    let request = |t: &Transfer| Request {
        connections: t.connections.into(),
        sha256: t.sha256.clone(),
        ..Default::default()
    };
    let (download, transfer) = match command {
        Command::Get {
            url,
            dir,
            output,
            referer,
            no_resume,
            transfer,
        } => {
            std::fs::create_dir_all(&dir)?;
            let req = Request {
                url: url.clone(),
                dir: dir.clone(),
                name: output,
                referer,
                ..request(&transfer)
            };
            let journal = if no_resume { None } else { unfinished(&dir, &url) };
            let d = match journal {
                Some(j) => Download::paused_from(&j, req)?,
                None => Download::paused(req),
            };
            (d, transfer)
        }
        Command::Resume { journal, transfer } => (Download::paused_from(&journal, request(&transfer))?, transfer),
        #[cfg(windows)]
        Command::Queue(_)
        | Command::Video(_)
        | Command::Daemon(_)
        | Command::Browser(_)
        | Command::Torrent(_)
        | Command::Update { .. } => {
            unreachable!("handled in main")
        }
    };
    download.set_limit(transfer.limit);
    download.resume();
    Ok((download, transfer))
}

fn size(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB"] {
        if n < 1024.0 {
            return if unit == "B" {
                format!("{n} {unit}")
            } else {
                format!("{n:.1} {unit}")
            };
        }
        n /= 1024.0;
    }
    format!("{n:.2} TiB")
}

fn progress(s: &Status) -> String {
    let speed = size(s.speed);
    match s.total {
        Some(total) if total > 0 => {
            let left = total
                .saturating_sub(s.done)
                .checked_div(s.speed)
                .map(|secs| format!(", {secs} s left"))
                .unwrap_or_default();
            format!(
                "{:5.1}%  {} of {}  {speed}/s  {} connections{left}",
                s.done as f64 * 100.0 / total as f64,
                size(s.done),
                size(total),
                s.connections
            )
        }
        _ => format!("{}  {speed}/s", size(s.done)),
    }
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        #[cfg(windows)]
        Command::Queue(command) => queue::queue(command).map(|()| ExitCode::SUCCESS),
        #[cfg(windows)]
        Command::Video(command) => video::video(command).map(|()| ExitCode::SUCCESS),
        #[cfg(windows)]
        Command::Daemon(command) => queue::daemon(command),
        #[cfg(windows)]
        Command::Browser(command) => browser::browser(command).map_err(Into::into),
        #[cfg(windows)]
        Command::Torrent(command) => torrent::torrent(command),
        #[cfg(windows)]
        Command::Update { install } => update::update(install).map(|()| ExitCode::SUCCESS),
        here => return download_here(here),
    };
    #[cfg(windows)]
    return result.unwrap_or_else(|e| {
        eprintln!("qldm: {e}");
        ExitCode::FAILURE
    });
}

fn download_here(command: Command) -> ExitCode {
    let (download, transfer) = match start(command) {
        Ok(started) => started,
        Err(e) => {
            eprintln!("qldm: {e}");
            return ExitCode::FAILURE;
        }
    };
    let interrupted = Arc::new(AtomicBool::new(false));
    let flag = interrupted.clone();
    if let Err(e) = ctrlc::set_handler(move || flag.store(true, Ordering::SeqCst)) {
        eprintln!("qldm: cannot handle Ctrl+C: {e}");
    }

    let live = !transfer.quiet && std::io::stderr().is_terminal();
    let mut shown = Instant::now();
    let status = loop {
        let s = download.status();
        if !matches!(s.phase, Phase::Starting | Phase::Running) {
            break s;
        }
        if interrupted.load(Ordering::SeqCst) {
            download.pause();
        }
        if live && shown.elapsed() >= Duration::from_millis(250) {
            eprint!("\r{:<78}", progress(&s));
            let _ = std::io::stderr().flush();
            shown = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if live {
        eprintln!("\r{:<78}", progress(&status));
    }
    match status.phase {
        Phase::Done(path) => {
            println!("{}", path.display());
            ExitCode::SUCCESS
        }
        Phase::Paused => {
            eprintln!("qldm: paused; run the same command to resume");
            ExitCode::from(EXIT_PAUSED)
        }
        Phase::Failed(e) => {
            eprintln!("qldm: {e}");
            ExitCode::FAILURE
        }
        Phase::Starting | Phase::Running | Phase::Cancelled => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_and_checksums() {
        assert_eq!(parse_rate("0"), Ok(0));
        assert_eq!(parse_rate("500k"), Ok(512_000));
        assert_eq!(parse_rate("1.5M"), Ok(1_572_864));
        assert!(
            parse_rate("-1").is_err()
                && parse_rate("fast").is_err()
                && parse_rate("5000M").is_err()
                && parse_rate("").is_err()
        );
        assert!(parse_sha256(&"aB".repeat(32)).is_ok());
        assert!(parse_sha256("ab").is_err() && parse_sha256(&"zz".repeat(32)).is_err());
    }

    #[test]
    fn the_command_line_is_well_formed() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
