//! Commands for torrents.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Subcommand;
use qldm_host::links;
use qldm_ipc::torrent::Contents;
use qldm_ipc::{Client, Error, Reply, Request};

use crate::queue::{plain, started, unexpected};

#[derive(Subcommand)]
pub enum Torrent {
    /// List the files of a .torrent file or of a torrent in the queue
    Files { which: String },
    /// Start seeding a completed torrent
    Share { id: i64 },
    /// Stop seeding
    Stop { id: i64 },
    /// Register QLDM as an app for magnet links and .torrent files
    Offer,
    /// Remove that registration
    Withdraw,
}

pub fn read(client: &mut Client, file: &str) -> Result<Contents, Error> {
    let file = std::path::absolute(file)?;
    match client.call(Request::ReadTorrent(file))? {
        Reply::Contents(c) => Ok(*c),
        _ => Err(unexpected()),
    }
}

pub fn torrent(command: Torrent) -> Result<ExitCode, Error> {
    let program = || -> Result<PathBuf, Error> {
        #[cfg(target_os = "linux")]
        if let Some(image) = qldm_ipc::app_image() {
            return Ok(image);
        }
        Ok(qldm_ipc::beside("qldm-desktop")?)
    };
    let request = match command {
        Torrent::Files { which } => {
            let mut client = started()?;
            let contents = match which.parse() {
                Ok(id) => match client.call(Request::Contents { id })? {
                    Reply::Contents(c) => *c,
                    _ => return Err(unexpected()),
                },
                Err(_) => read(&mut client, &which)?,
            };
            println!("{} ({})", plain(&contents.name), crate::size(contents.size));
            for f in &contents.files {
                let wanted = if f.wanted { "" } else { "  (skipped)" };
                let path = plain(&f.path.to_string_lossy());
                println!("{:>5}  {:>10}  {path}{wanted}", f.number, crate::size(f.size));
            }
            return Ok(ExitCode::SUCCESS);
        }
        Torrent::Share { id } => Request::Share { id, on: true },
        Torrent::Stop { id } => Request::Share { id, on: false },
        Torrent::Offer => {
            links::offer(&links::usual()?, &program()?)?;
            return Ok(ExitCode::SUCCESS);
        }
        Torrent::Withdraw => {
            links::withdraw(&links::usual()?, &program()?)?;
            return Ok(ExitCode::SUCCESS);
        }
    };
    started()?.call(request)?;
    Ok(ExitCode::SUCCESS)
}
