//! IPC server: reads requests from the pipe and answers them.

use std::fs::File;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use qldm_ipc::pipe::Listener;
use qldm_ipc::{
    Answer, Code, Greeting, Hello, MAX_ANSWER, MAX_CALL, Outcome, Problem, Reply, Request, VERSION, Welcome,
};
use serde::Deserialize;

use crate::queue::Queue;

pub fn serve(mut listener: Listener, queue: Arc<Queue>) {
    loop {
        match listener.accept() {
            Ok(client) => {
                let queue = queue.clone();
                std::thread::spawn(move || {
                    if let Err(e) = talk(client, &queue) {
                        queue.note(format!("client disconnected: {e}"));
                    }
                });
            }
            Err(e) => {
                queue.note(format!("named pipe error: {e}"));
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
}

/// A request whose method is not known yet, so that unknown methods get a proper error.
#[derive(Deserialize)]
struct Loose {
    id: u64,
    method: String,
    #[serde(default)]
    params: Option<serde_json::Value>,
}

fn talk(mut client: File, queue: &Arc<Queue>) -> io::Result<()> {
    let Some(hello) = qldm_ipc::read::<Hello>(&mut client, MAX_CALL)? else {
        return Ok(());
    };
    if hello.protocol.major != VERSION.major {
        let why = format!(
            "this daemon speaks protocol {}, the client {}",
            VERSION.major, hello.protocol.major
        );
        return qldm_ipc::write(
            &mut client,
            &Greeting::Error(Problem::new(Code::Version, why)),
            MAX_ANSWER,
        );
    }
    let welcome = Welcome {
        protocol: VERSION,
        daemon: env!("CARGO_PKG_VERSION").into(),
        pid: std::process::id(),
    };
    qldm_ipc::write(&mut client, &Greeting::Welcome(welcome), MAX_ANSWER)?;

    while let Some(call) = qldm_ipc::read::<Loose>(&mut client, MAX_CALL)? {
        let (answer, stop) = respond(call, queue);
        if stop {
            queue.note_end();
        }
        qldm_ipc::write(&mut client, &answer, MAX_ANSWER)?;
        if stop {
            queue.stop();
        }
    }
    Ok(())
}

/// The answer, and whether the daemon has to stop after it was sent
fn respond(call: Loose, queue: &Arc<Queue>) -> (Answer, bool) {
    let request = understand(&call);
    let stop = matches!(request, Ok(Request::Shutdown));
    let outcome = match request.and_then(|r| answer(r, queue)) {
        Ok(reply) => Outcome::Ok(reply),
        Err(p) => Outcome::Error(p),
    };
    (Answer { id: call.id, outcome }, stop)
}

/// Answers a request of the same process.
pub(crate) fn call(text: &str, queue: &Arc<Queue>) -> String {
    let answer = match serde_json::from_str(text) {
        Ok(call) => {
            let (answer, stop) = respond(call, queue);
            if stop {
                queue.note_end();
                queue.stop();
            }
            answer
        }
        Err(e) => Answer {
            id: 0,
            outcome: Outcome::Error(Problem::new(Code::Invalid, e.to_string())),
        },
    };
    serde_json::to_string(&answer).unwrap_or_default()
}

fn understand(call: &Loose) -> Result<Request, Problem> {
    let mut value = serde_json::json!({ "method": call.method });
    if let Some(p) = &call.params {
        value["params"] = p.clone();
    }
    serde_json::from_value(value).map_err(|e| {
        let e = e.to_string();
        let code = if e.starts_with("unknown variant") && e.contains("`change_settings`") {
            Code::UnknownMethod
        } else {
            Code::Invalid
        };
        Problem::new(code, e)
    })
}

fn answer(request: Request, queue: &Arc<Queue>) -> Result<Reply, Problem> {
    match request {
        Request::Status => return Ok(Reply::Status(queue.status())),
        Request::Shutdown => {}
        Request::Add(new) => return Ok(Reply::Download(Box::new(queue.add(*new)?))),
        Request::List { offset, limit } => {
            let (total, items) = queue.list(offset, limit);
            return Ok(Reply::Downloads { total, items });
        }
        Request::Get { id } => return Ok(Reply::Download(Box::new(queue.get(id)?))),
        Request::Changes {
            since,
            wait_ms,
            progress,
        } => {
            let wait = Duration::from_millis(wait_ms.min(60_000).into());
            return Ok(Reply::Changes(queue.changes(since, wait, progress)));
        }
        Request::Assign { ids, queue: line, then } => queue.assign(&ids, line, then)?,
        Request::Speeds { id } => return Ok(Reply::Speeds(Box::new(queue.speeds(id)?))),
        Request::Traffic { since } => return Ok(Reply::Traffic(queue.traffic(since)?)),
        Request::Stay => queue.stay()?,
        Request::Links(page) => return Ok(Reply::Links(queue.links(page)?)),
        Request::Feed { id, again } => return Ok(Reply::Feed(Box::new(queue.feed(id, again)?))),
        Request::TakeItems { id, urls } => queue.take_items(id, &urls)?,
        Request::Export { path, prefs } => return Ok(Reply::Count(queue.export(&path, prefs)?)),
        Request::Import(path) => return Ok(Reply::Imported(Box::new(queue.import(&path)?))),
        Request::Archive { id } => return Ok(Reply::Archive(queue.archive(id)?)),
        Request::Mirrors { id, urls } => return Ok(Reply::Mirrors(queue.mirrors(id, urls)?)),
        Request::Cooperate { id, on } => return Ok(Reply::Cooperation(queue.cooperate(id, on)?)),
        Request::Help { link, mobile } => queue.help(&link, mobile)?,
        Request::Partners => return Ok(Reply::Partners(queue.known_devices())),
        Request::Meet { address, key } => return Ok(Reply::Partners(queue.meet(&address, &key)?)),
        Request::RenamePartner { id, name } => queue.rename_partner(id, &name)?,
        Request::ForgetPartner { id } => queue.forget_partner(id)?,
        Request::Invite { id, partners } => queue.invite(id, &partners)?,
        Request::Decline { id } => queue.partners().answer(|call| call.id == id),
        Request::Helps => return Ok(Reply::Helps(queue.helps())),
        Request::StopHelping { id } => queue.stop_helping(id)?,
        Request::Play { id, file } => return Ok(Reply::Play(queue.play(id, file)?)),
        Request::Pieces { id } => return Ok(Reply::Pieces(queue.pieces(id)?)),
        Request::Pause(which) => queue.pause(&which)?,
        Request::Resume(which) => queue.resume(&which)?,
        Request::Remove { ids, delete_file } => queue.remove(&ids, delete_file)?,
        Request::ClearFinished => queue.clear_finished()?,
        Request::Move { id, to } => queue.move_to(id, to)?,
        Request::Change {
            id,
            priority,
            rate_limit,
            address,
            place,
        } => {
            if let Some(address) = address {
                queue.readdress(id, *address)?;
            }
            queue.change(id, priority, rate_limit)?;
            if let Some(place) = place {
                queue.destine(id, *place)?;
            }
        }
        Request::LookForRelease => queue.begin_to_look(),
        Request::InstallRelease => queue.begin_to_install(),
        Request::Components => {
            let folder = qldm_video::programs::folder();
            return Ok(Reply::Components(qldm_video::programs::list(&folder)));
        }
        Request::LookUp(page) => return Ok(Reply::Found(Box::new(queue.look_up(page)?))),
        Request::Remember(page) => queue.remember(page)?,
        Request::Decide {
            id,
            answer,
            place,
            always,
            files,
        } => queue.decide(id, answer, place, always, files)?,
        Request::Undo { id } => queue.undo(id)?,
        Request::Suggest { id } => return Ok(Reply::Suggestions(queue.suggest(id)?)),
        Request::History { id } => return Ok(Reply::History(queue.history(id)?)),
        Request::Leftovers => return Ok(Reply::Leftovers(queue.leftovers())),
        Request::RemoveLeftovers(all) => return Ok(Reply::Leftovers(queue.remove_leftovers(&all))),
        Request::Adopt(folder) => return Ok(Reply::Download(Box::new(queue.adopt(&folder)?))),
        Request::ReadTorrent(file) => return Ok(Reply::Contents(Box::new(queue.read_torrent(&file)?))),
        Request::Contents { id } => return Ok(Reply::Contents(Box::new(queue.contents(id)?))),
        Request::Swarm { id } => return Ok(Reply::Swarm(Box::new(queue.swarm(id)?))),
        Request::Share { id, on } => queue.share(id, on)?,
        Request::Adapters => return Ok(Reply::Adapters(crate::queue::adapters())),
        Request::Devices => return Ok(Reply::Devices(queue.web().devices())),
        Request::Reject { id } => queue.reject(id),
        Request::RenameDevice { id, name } => queue.rename_device(id, &name)?,
        Request::Disconnect { id } => queue.disconnect(id)?,
        Request::Settings => return Ok(Reply::Settings(Box::new(queue.settings()))),
        Request::ChangeSettings(changes) => {
            let settings = queue.change_settings(changes)?;
            queue.open_to_others();
            return Ok(Reply::Settings(Box::new(settings)));
        }
    }
    Ok(Reply::Done)
}
