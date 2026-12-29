//! Command for updates.

use std::time::Duration;

use qldm_ipc::{Client, Error, Release, Reply, Request};

use crate::queue::{plain, started, unexpected};
use crate::size;

fn now(client: &mut Client) -> Result<Release, Error> {
    match client.call(Request::Status)? {
        Reply::Status(s) => Ok(*s.release),
        _ => Err(unexpected()),
    }
}

fn wait(client: &mut Client) -> Result<Release, Error> {
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let release = now(client)?;
        if release.step.is_none() {
            return match release.error {
                Some(e) => Err(std::io::Error::other(e).into()),
                None => Ok(release),
            };
        }
    }
}

pub fn update(install: bool) -> Result<(), Error> {
    let mut client = started()?;
    client.call(Request::LookForRelease)?;
    let release = wait(&mut client)?;
    let Some(newer) = release.newer else {
        println!("QLDM {} is up to date.", env!("CARGO_PKG_VERSION"));
        return Ok(());
    };
    println!("QLDM {} is available ({}).", plain(&newer.version), size(newer.size));
    newer.notes.lines().for_each(|l| println!("{}", plain(l)));
    if !install || !release.can_install {
        println!("{}", plain(&newer.page));
        return Ok(());
    }
    client.call(Request::InstallRelease)?;
    match wait(&mut client) {
        Err(Error::Io(e)) if e.kind() != std::io::ErrorKind::Other => {
            println!("Installing the update.");
            Ok(())
        }
        other => other.map(drop),
    }
}
