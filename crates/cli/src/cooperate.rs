//! Commands for cooperative downloads.

use clap::Subcommand;
use qldm_ipc::{Error, HelpState, Invited, Reply, Request, reachable};

use crate::queue::{plain, started, unexpected};
use crate::size;

#[derive(Subcommand)]
pub enum Cooperate {
    /// Let other devices help with a download, and show the links for them
    Start { id: i64 },
    /// End the help of other devices with a download
    End { id: i64 },
    /// Invite known devices to a download, see `devices`
    Invite {
        id: i64,
        #[arg(required = true)]
        devices: Vec<i64>,
    },
    /// Help another device with its download
    Join {
        /// Link from the other device (default: the invitation of a known device)
        link: Option<String>,
    },
    /// Decline the invitation of a known device
    Decline,
    /// Stop helping with a download, see `status`
    Stop { id: i64 },
    /// Show invitations and the downloads that this device helps with
    Status,
    /// List known devices
    Devices,
    /// Remove a known device
    Forget { id: i64 },
}

type Done<T = ()> = Result<T, Error>;

fn invited() -> Done<Option<Invited>> {
    match started()?.call(Request::Status)? {
        Reply::Status(status) => Ok(status.invited.map(|i| *i)),
        _ => Err(unexpected()),
    }
}

fn open() -> Done<Invited> {
    Ok(invited()?.ok_or_else(|| std::io::Error::other("there is no invitation"))?)
}

fn start(id: i64) -> Done {
    let mut client = started()?;
    let Reply::Cooperation(found) = client.call(Request::Cooperate { id, on: Some(true) })? else {
        return Err(unexpected());
    };
    let Reply::Settings(settings) = client.call(Request::Settings)? else {
        return Err(unexpected());
    };
    let Reply::Adapters(adapters) = client.call(Request::Adapters)? else {
        return Err(unexpected());
    };
    for (_, address) in reachable(&adapters) {
        let invitation = found.invitation.as_deref().unwrap_or_default();
        println!("qldm://{address}:{}{invitation}", settings.remote_port);
    }
    Ok(())
}

fn status() -> Done {
    if let Some(i) = invited()? {
        println!("{}", plain(&format!("{} asks for help with {}", i.host, i.name)));
    }
    let Reply::Helps(all) = started()?.call(Request::Helps)? else {
        return Err(unexpected());
    };
    for h in all {
        let state = match h.state {
            HelpState::Connecting => "connecting".into(),
            HelpState::Active => "active".into(),
            HelpState::Over => "completed".into(),
            HelpState::Failed(why) => format!("failed ({why})"),
        };
        let line = format!(
            "{:>5}  {state:<10}  {:<10}  {} for {}",
            h.id,
            size(h.done),
            h.name,
            h.address
        );
        println!("{}", plain(&line));
    }
    Ok(())
}

fn devices() -> Done {
    let Reply::Partners(all) = started()?.call(Request::Partners)? else {
        return Err(unexpected());
    };
    for p in all {
        let state = if p.online { "connected" } else { "not connected" };
        println!("{}", plain(&format!("{:>5}  {state:<13}  {}", p.id, p.name)));
    }
    Ok(())
}

pub fn cooperate(command: Cooperate) -> Done {
    let request = match command {
        Cooperate::Start { id } => return start(id),
        Cooperate::Status => return status(),
        Cooperate::Devices => return devices(),
        Cooperate::End { id } => Request::Cooperate { id, on: Some(false) },
        Cooperate::Invite { id, devices } => Request::Invite { id, partners: devices },
        Cooperate::Join { link } => Request::Help {
            link: match link {
                Some(link) => link,
                None => open()?.link,
            },
            mobile: false,
        },
        Cooperate::Decline => Request::Decline { id: open()?.id },
        Cooperate::Stop { id } => Request::StopHelping { id },
        Cooperate::Forget { id } => Request::ForgetPartner { id },
    };
    started()?.call(request).map(drop)
}
