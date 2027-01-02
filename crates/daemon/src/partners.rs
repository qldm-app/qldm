//! Devices that have worked together before. After the first cooperative download, both remember a common secret. While
//! QLDM runs on both, the helping device keeps an encrypted connection to the other one, on which both send invitations.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicI64, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use qldm_ipc::{Invited, Partner};
use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::crew::{DATA, Hello, PATIENCE, Place, TEXT, tell};
use crate::search;
use crate::store::{Store, now};

/// Most of the devices that are remembered
const MOST: usize = 50;
/// How often a device that waits also looks for its own invitations
const LOOK: Duration = Duration::from_millis(300);
/// Most of the open invitations of each device
const MOST_CALLS: usize = 5;
/// An idle connection is used this often, so that both sides notice its end.
const BEAT: Duration = Duration::from_secs(4);
const SILENCE: Duration = Duration::from_secs(12);
/// A device that is shown to the user is asked this often whether it is there, and has this long to answer.
const ASKED_EVERY: Duration = Duration::from_secs(2);
const ANSWERS_IN: Duration = Duration::from_secs(3);
/// The time between two attempts to reach a device: at first, and after a while
const PAUSE: Duration = Duration::from_secs(4);
const LONG_PAUSE: Duration = Duration::from_secs(30);
const PATIENT_FOR: Duration = Duration::from_secs(120);
/// How often a device looks whether it is in another network
const LOOK_AROUND: Duration = Duration::from_secs(2);
/// The time for a connection to an address that is known from before
const REACHED_IN: Duration = Duration::from_millis(2500);
/// Most of the addresses that are remembered for a device
const MOST_PLACES: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Bond {
    pub id: i64,
    pub name: String,
    /// Where this device connects to the other one: its addresses in different networks, the last one first. Empty if
    /// the other one connects to this one.
    pub places: Vec<String>,
    pub tie: Tie,
    pub seen_at: i64,
    /// The number of the same device among those that can control this one
    pub device: Option<i64>,
}

/// What both devices know
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tie {
    /// The name of the device that invites
    pub name: String,
    /// The permanent ID of the other device, see `Partners::own`
    pub peer: String,
    /// A public name for the connection
    pub key: String,
    pub secret: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Word {
    Come {
        /// The end of the link
        invitation: String,
        file: String,
        /// Where the device that invites can be reached
        port: u16,
    },
    /// This invitation is over.
    Gone(String),
    /// The user has accepted or declined this invitation.
    Answered(String),
    /// The other device was removed from the list.
    Forget,
    /// The other device answers this at once.
    AreYouThere,
    Here,
}

/// An open connection to a known device
struct Line {
    number: i64,
    words: Sender<Word>,
    heard: Instant,
    /// Since when it owes an answer
    asked: Option<Instant>,
}

impl Line {
    fn is_alive(&self) -> bool {
        self.asked.is_none_or(|at| at.elapsed() < ANSWERS_IN)
    }
}

#[derive(Default)]
pub struct Partners {
    store: Option<Arc<Store>>,
    /// The name of this device
    pub name: String,
    /// The permanent ID of this device. Only devices with which it shares a secret learn it.
    pub own: String,
    all: Mutex<Vec<Bond>>,
    /// The connections to the devices that are online
    lines: Mutex<HashMap<String, Line>>,
    /// The invitations of this device that were not answered yet, also for devices that are not online
    sent: Mutex<Vec<(String, String, Word)>>,
    /// The invitations for this device, with the key of the other one
    calls: Mutex<Vec<(String, Invited)>>,
    awake: Mutex<bool>,
    woken: Condvar,
    last_id: AtomicI64,
    /// Devices whose access ends, because they have removed this one
    gone: Mutex<Vec<i64>>,
    /// Called when there is another invitation
    news: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

/// The next message. `None` if it only shows that the other device is there.
fn received(channel: &mut Channel) -> io::Result<Option<Word>> {
    match channel.receive()? {
        (TEXT, word) => Ok(Some(serde_json::from_slice(word)?)),
        _ => Ok(None),
    }
}

/// Connects to several addresses at once, as a device is only at one of them. The fastest connection comes first.
fn reached(places: &[String]) -> Vec<(String, TcpStream)> {
    let (found, all) = std::sync::mpsc::channel();
    for place in places.iter().cloned() {
        let found = found.clone();
        thread::spawn(move || {
            let stream = place
                .parse()
                .ok()
                .and_then(|a| TcpStream::connect_timeout(&a, REACHED_IN).ok());
            let _ = found.send(stream.map(|s| (place, s)));
        });
    }
    drop(found);
    // Another device can have an old address by now, so the others are kept for a moment.
    let Some(first) = all.iter().flatten().next() else {
        return Vec::new();
    };
    let others = all.try_iter().flatten();
    std::iter::once(first).chain(others).collect()
}

fn limited(text: &str) -> String {
    text.chars().take(200).collect()
}

impl Partners {
    pub fn open(store: Arc<Store>) -> io::Result<Partners> {
        Ok(Partners {
            all: Mutex::new(store.bonds()?),
            own: store.own_id()?,
            store: Some(store),
            ..Partners::named(&crate::web::own_name().unwrap_or_default())
        })
    }

    pub fn named(name: &str) -> Partners {
        Partners {
            name: name.into(),
            own: crate::web::new_key().unwrap_or_default(),
            awake: Mutex::new(true),
            ..Partners::default()
        }
    }

    /// Waits for invitations from now on.
    pub fn watch(self: &Arc<Partners>, news: impl Fn() + Send + Sync + 'static) {
        let _ = self.news.set(Box::new(news));
        let all = self.all.lock().unwrap();
        for bond in all.iter().filter(|b| !b.places.is_empty()) {
            self.stay(bond.tie.key.clone());
        }
    }

    /// Whether this device waits for invitations. A phone only does so while the app is visible.
    pub fn listen(&self, on: bool) {
        *self.awake.lock().unwrap() = on;
        self.woken.notify_all();
    }

    fn tell_about_calls(&self) {
        if let Some(news) = self.news.get() {
            news();
        }
    }

    fn new_id(&self) -> i64 {
        let next = |last: i64| Some(now().max(last + 1));
        let last = self.last_id.try_update(SeqCst, SeqCst, next).unwrap_or_default();
        now().max(last + 1)
    }

    fn find(&self, key: &str) -> Option<Bond> {
        self.all.lock().unwrap().iter().find(|b| b.tie.key == key).cloned()
    }

    /// Notes a device, in place of its earlier entry. Returns its number and the key of the earlier entry.
    fn add(&self, name: &str, places: Vec<String>, tie: Tie) -> io::Result<i64> {
        let mut all = self.all.lock().unwrap();
        // It has lost what both knew, for example because it was installed again.
        if let Some(bond) = all.iter_mut().find(|b| !tie.peer.is_empty() && b.tie.peer == tie.peer) {
            let old = std::mem::replace(&mut bond.tie, tie);
            (bond.places, bond.seen_at) = (places, now());
            self.save(bond)?;
            let id = bond.id;
            drop(all);
            self.end(&old.key);
            return Ok(id);
        }
        let mut bond = Bond {
            id: 0,
            name: limited(name),
            places,
            tie,
            seen_at: now(),
            device: None,
        };
        bond.id = match &self.store {
            Some(store) => store.add_bond(&bond)?,
            None => self.new_id(),
        };
        let id = bond.id;
        all.push(bond);
        let oldest = all.iter().min_by_key(|b| b.seen_at).map(|b| b.id);
        let (is_full, oldest) = (all.len() > MOST, oldest.unwrap_or_default());
        drop(all);
        if is_full {
            self.forget(oldest)?;
        }
        Ok(id)
    }

    fn save(&self, bond: &Bond) -> io::Result<()> {
        self.store.as_ref().map_or(Ok(()), |store| store.change_bond(bond))
    }

    /// Notes that a device was there. With `place`, this device reached it at this address.
    fn saw(&self, key: &str, place: Option<&str>) {
        let mut all = self.all.lock().unwrap();
        if let Some(bond) = all.iter_mut().find(|b| b.tie.key == key) {
            bond.seen_at = now();
            if let Some(place) = place {
                bond.places.retain(|p| p != place);
                bond.places.insert(0, place.into());
                bond.places.truncate(MOST_PLACES);
            }
            let _ = self.save(bond);
        }
    }

    /// Ends the connection to a device, and what was to be sent on it.
    fn end(&self, key: &str) {
        self.lines.lock().unwrap().remove(key);
        self.sent.lock().unwrap().retain(|(k, ..)| k != key);
        self.end_calls(|k, _| k == key);
        self.woken.notify_all();
    }

    /// Removes a device here and, if it is online, this one there.
    pub fn forget(&self, id: i64) -> io::Result<()> {
        if let Some(key) = self.all.lock().unwrap().iter().find(|b| b.id == id).map(|b| &b.tie.key) {
            self.send(key, Word::Forget);
        }
        self.drop_bond(id)
    }

    fn drop_bond(&self, id: i64) -> io::Result<()> {
        let mut all = self.all.lock().unwrap();
        let Some(at) = all.iter().position(|b| b.id == id) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        if let Some(store) = &self.store {
            store.forget_bond(id)?;
        }
        let key = all.remove(at).tie.key;
        drop(all);
        self.end(&key);
        Ok(())
    }

    /// Changes the name of a device, or notes that it is also one that can control this one.
    pub fn change(&self, id: i64, name: &str, device: Option<i64>) -> io::Result<()> {
        let mut all = self.all.lock().unwrap();
        let bond = all.iter_mut().find(|b| b.id == id).ok_or(io::ErrorKind::NotFound)?;
        bond.name = limited(name);
        let old = bond.device;
        bond.device = device.or(old);
        self.save(bond)?;
        if let Some(old) = old.filter(|old| device.is_some_and(|new| new != *old)) {
            // It has connected again. Its earlier access ends.
            self.gone.lock().unwrap().push(old);
            drop(all);
            self.tell_about_calls();
        }
        Ok(())
    }

    /// The devices whose access ends, because they have removed this one
    pub fn take_gone(&self) -> Vec<i64> {
        std::mem::take(&mut self.gone.lock().unwrap())
    }

    /// The known devices. Those with a connection are asked whether they are still there, so that the next answer is exact.
    pub fn show(&self) -> Vec<Partner> {
        let all = self.all.lock().unwrap();
        let mut lines = self.lines.lock().unwrap();
        for line in lines.values_mut() {
            if line.asked.is_none() && line.heard.elapsed() >= ASKED_EVERY {
                line.asked = Some(Instant::now());
                let _ = line.words.send(Word::AreYouThere);
            }
        }
        let shown = all.iter().map(|b| Partner {
            id: b.id,
            name: b.name.clone(),
            address: b.places.first().cloned(),
            online: lines.get(&b.tie.key).is_some_and(Line::is_alive),
            seen_at: b.seen_at,
            device: b.device,
            helps: Vec::new(),
        });
        shown.collect()
    }

    pub fn id(&self, key: &str) -> Option<i64> {
        self.find(key).map(|b| b.id)
    }

    /// The device with this permanent ID
    pub fn with_peer(&self, peer: &str) -> Option<i64> {
        let all = self.all.lock().unwrap();
        all.iter().find(|b| b.tie.peer == peer).map(|b| b.id)
    }

    /// Where this device is connected to the one with this permanent ID at the moment
    pub fn address_of(&self, peer: &str) -> Option<String> {
        let all = self.all.lock().unwrap();
        let bond = all.iter().find(|b| b.tie.peer == peer)?;
        let is_connected = self.lines.lock().unwrap().contains_key(&bond.tie.key);
        bond.places.first().filter(|_| is_connected).cloned()
    }

    /// The permanent ID of a known device
    pub fn peer(&self, id: i64) -> Option<String> {
        let all = self.all.lock().unwrap();
        all.iter().find(|b| b.id == id).map(|b| b.tie.peer.clone())
    }

    /// The secrets of the devices that connect to this one
    pub fn secrets(&self) -> Vec<String> {
        let all = self.all.lock().unwrap();
        let callers = all.iter().filter(|b| b.places.is_empty());
        callers.map(|b| b.tie.secret.clone()).collect()
    }

    // The device that invites

    /// Whether this is the public name of a connection for invitations
    pub fn knows(&self, key: &str) -> bool {
        self.find(key).is_some_and(|b| b.places.is_empty())
    }

    pub fn secret(&self, key: &str) -> Option<String> {
        self.find(key).filter(|b| b.places.is_empty()).map(|b| b.tie.secret)
    }

    /// The tie with a device that helps. It sends its permanent ID and the keys of all devices that it knows.
    pub fn tie_with(&self, name: &str, known: &[String], peer: &str) -> io::Result<Tie> {
        let own = |tie: Tie| Tie {
            name: self.name.clone(),
            peer: self.own.clone(),
            ..tie
        };
        let found = known.iter().find_map(|k| self.find(k));
        if let Some(bond) = found.filter(|b| b.tie.peer == peer) {
            self.saw(&bond.tie.key, None);
            // A known device has the secret. Another one could only have seen the key in the network.
            let secret = String::new();
            return Ok(own(Tie { secret, ..bond.tie }));
        }
        let tie = Tie {
            name: String::new(),
            peer: peer.into(),
            key: crate::web::new_key()?,
            secret: crate::web::new_key()?,
        };
        self.add(name, Vec::new(), tie.clone())?;
        Ok(own(tie))
    }

    /// Notes a connection, and returns its number and what is to be sent on it.
    fn open_line(&self, key: &str) -> (i64, Receiver<Word>) {
        let (words, to_send) = std::sync::mpsc::channel();
        let number = self.new_id();
        for (_, _, word) in self.sent.lock().unwrap().iter().filter(|(k, ..)| k == key) {
            let _ = words.send(word.clone());
        }
        let line = Line {
            number,
            words,
            heard: Instant::now(),
            asked: None,
        };
        self.lines.lock().unwrap().insert(key.into(), line);
        (number, to_send)
    }

    fn close_line(&self, key: &str, number: i64) {
        let mut lines = self.lines.lock().unwrap();
        if lines.get(key).is_some_and(|l| l.number == number) {
            lines.remove(key);
            drop(lines);
            self.end_calls(|k, _| k == key);
        }
    }

    /// Notes that something came from a device.
    fn heard(&self, key: &str) {
        if let Some(line) = self.lines.lock().unwrap().get_mut(key) {
            (line.heard, line.asked) = (Instant::now(), None);
        }
    }

    /// Takes over the connection of a known device.
    pub fn take_line(self: &Arc<Partners>, key: String, channel: Channel) {
        self.saw(&key, None);
        let (number, to_send) = self.open_line(&key);
        let own = self.clone();
        thread::spawn(move || {
            let _ = own.serve(&key, channel, None, &to_send);
            own.close_line(&key, number);
        });
    }

    /// Sends and receives messages until the other device is gone, or this one is in another network.
    fn serve(
        &self,
        key: &str,
        mut channel: Channel,
        mut first: Option<Word>,
        to_send: &Receiver<Word>,
    ) -> io::Result<()> {
        let (host, own) = (channel.stream().peer_addr()?.ip(), channel.stream().local_addr()?.ip());
        let (mut sent, mut heard, mut looked) = (Instant::now(), Instant::now(), Instant::now());
        while heard.elapsed() < SILENCE && *self.awake.lock().unwrap() {
            if let Some(word) = first.take()
                && let Some(answer) = self.hear(key, host, word)?
            {
                tell(&mut channel, &answer)?;
            }
            match to_send.try_recv() {
                Ok(word) => {
                    tell(&mut channel, &word)?;
                    sent = Instant::now();
                }
                // The device is forgotten, or has another connection.
                Err(TryRecvError::Disconnected) => return Ok(()),
                Err(TryRecvError::Empty) => {}
            }
            if sent.elapsed() >= BEAT {
                channel.send(DATA, &[])?;
                sent = Instant::now();
            }
            if looked.elapsed() >= LOOK_AROUND {
                if !search::is_own(own, &search::own_addresses()) {
                    return Ok(());
                }
                looked = Instant::now();
            }
            channel.stream().set_read_timeout(Some(LOOK))?;
            match channel.stream().peek(&mut [0]) {
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => continue,
                Ok(0) => return Ok(()),
                other => other?,
            };
            channel.stream().set_read_timeout(Some(PATIENCE))?;
            first = received(&mut channel)?;
            heard = Instant::now();
            self.heard(key);
        }
        Ok(())
    }

    /// Takes one message of a known device, and returns the answer.
    fn hear(&self, key: &str, host: IpAddr, word: Word) -> io::Result<Option<Word>> {
        match word {
            Word::Come { invitation, file, port } => {
                let address = SocketAddr::new(host, port);
                self.add_call(key, format!("qldm://{address}{invitation}"), &file);
            }
            Word::AreYouThere => return Ok(Some(Word::Here)),
            Word::Here => {}
            Word::Gone(invitation) => self.end_calls(|k, c| k == key && c.link.ends_with(&invitation)),
            Word::Answered(invitation) => {
                let mut sent = self.sent.lock().unwrap();
                sent.retain(|(k, i, _)| k != key || *i != invitation);
            }
            Word::Forget => {
                if let Some(bond) = self.find(key) {
                    self.gone.lock().unwrap().extend(bond.device);
                    self.drop_bond(bond.id)?;
                    self.tell_about_calls();
                }
            }
        }
        Ok(None)
    }

    /// Invites devices, and returns whether all of them are known. Those that are not online receive it later.
    pub fn invite(&self, ids: &[i64], invitation: &str, file: &str, port: u16) -> bool {
        let all = self.all.lock().unwrap();
        let keys: Vec<String> = all
            .iter()
            .filter(|b| ids.contains(&b.id))
            .map(|b| b.tie.key.clone())
            .collect();
        drop(all);
        for key in &keys {
            let word = Word::Come {
                invitation: invitation.into(),
                file: file.into(),
                port,
            };
            let mut sent = self.sent.lock().unwrap();
            sent.retain(|(k, i, _)| k != key || i != invitation);
            sent.push((key.clone(), invitation.into(), word.clone()));
            drop(sent);
            self.send(key, word);
        }
        keys.len() == ids.len()
    }

    fn send(&self, key: &str, word: Word) {
        if let Some(line) = self.lines.lock().unwrap().get(key) {
            let _ = line.words.send(word);
        }
    }

    /// Withdraws an invitation.
    pub fn withdraw(&self, invitation: &str) {
        self.sent.lock().unwrap().retain(|(_, i, _)| i != invitation);
        for line in self.lines.lock().unwrap().values() {
            let _ = line.words.send(Word::Gone(invitation.into()));
        }
    }

    // The device that helps

    /// The public names of the connections to all known devices
    pub fn keys(&self) -> Vec<String> {
        let all = self.all.lock().unwrap();
        all.iter().map(|b| b.tie.key.clone()).collect()
    }

    /// Remembers a device that this one helps.
    pub fn remember(self: &Arc<Partners>, address: &str, tie: Tie) -> io::Result<i64> {
        if let Some(bond) = self.find(&tie.key) {
            // If the other device connects to this one, that is enough.
            let place = (!bond.places.is_empty()).then_some(address);
            self.saw(&tie.key, place);
            return Ok(bond.id);
        }
        if tie.secret.is_empty() {
            return Err(io::ErrorKind::NotFound.into());
        }
        let key = tie.key.clone();
        let id = self.add(&tie.name.clone(), vec![address.into()], tie)?;
        self.stay(key);
        Ok(id)
    }

    /// Keeps a connection to a device until it is forgotten.
    fn stay(self: &Arc<Partners>, key: String) {
        let own = self.clone();
        thread::spawn(move || {
            let mut lost = Instant::now();
            loop {
                let awake = own.awake.lock().unwrap();
                if !*awake {
                    drop(own.woken.wait_while(awake, |on| !*on).unwrap());
                    lost = Instant::now();
                } else {
                    drop(awake);
                }
                let Some(bond) = own.find(&key) else { return };
                let began = Instant::now();
                if own.hear_from(&bond).is_ok() && began.elapsed() > SILENCE {
                    lost = Instant::now();
                }
                let pause = if lost.elapsed() < PATIENT_FOR {
                    PAUSE
                } else {
                    LONG_PAUSE
                };
                if own.rest(pause) {
                    lost = Instant::now();
                }
            }
        });
    }

    /// Waits before the next attempt. Ends early and returns true if something has changed, such as the network.
    fn rest(&self, pause: Duration) -> bool {
        let (until, before) = (Instant::now() + pause, search::own_addresses());
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            let awake = self.awake.lock().unwrap();
            let (awake, time) = self.woken.wait_timeout(awake, left.min(LOOK_AROUND)).unwrap();
            drop(awake);
            if !time.timed_out() || search::own_addresses() != before {
                return true;
            }
        }
        false
    }

    /// Connects to a device where it was before, or looks for it in the network, and stays connected.
    fn hear_from(&self, bond: &Bond) -> io::Result<()> {
        let place = |address: String| Place {
            address,
            id: bond.tie.key.clone(),
            secret: bond.tie.secret.clone(),
        };
        let hello = Hello {
            name: self.name.clone(),
            from: self.own.clone(),
            ..Hello::default()
        };
        let enter = |address: String, stream| {
            let mut channel = place(address.clone()).enter(stream, &hello)?;
            // Only the device with the secret can answer.
            tell(&mut channel, &Word::AreYouThere)?;
            let first = received(&mut channel)?;
            Ok::<_, io::Error>((address, channel, first))
        };
        let known = reached(&bond.places).into_iter().find_map(|(a, s)| enter(a, s).ok());
        let found = known.or_else(|| {
            let port = |place: &String| place.rsplit_once(':')?.1.parse::<u16>().ok();
            let mut ports: Vec<u16> = bond.places.iter().filter_map(port).collect();
            ports.sort_unstable();
            ports.dedup();
            let there = search::find(&bond.tie.secret, &ports, &search::own_addresses())?;
            let stream = TcpStream::connect_timeout(&there, REACHED_IN).ok()?;
            enter(there.to_string(), stream).ok()
        });
        let (address, channel, first) = found.ok_or(io::ErrorKind::NotFound)?;
        let key = &bond.tie.key;
        // It may have been forgotten in the meantime.
        if self.find(key).is_none() || !*self.awake.lock().unwrap() {
            return Ok(());
        }
        self.saw(key, Some(&address));
        let (number, to_send) = self.open_line(key);
        self.tell_about_calls();
        let result = self.serve(key, channel, first, &to_send);
        self.close_line(key, number);
        result
    }

    fn add_call(&self, key: &str, link: String, file: &str) {
        let Some(bond) = self.find(key) else { return };
        let mut calls = self.calls.lock().unwrap();
        let is_known = calls.iter().any(|(_, c)| c.link == link);
        let is_too_much = calls.iter().filter(|(k, _)| *k == bond.tie.key).count() >= MOST_CALLS;
        if is_known || is_too_much || Place::read(&link).is_none() {
            return;
        }
        let call = Invited {
            id: self.new_id(),
            host: bond.name.clone(),
            name: limited(file),
            link,
        };
        calls.push((bond.tie.key.clone(), call));
        drop(calls);
        self.tell_about_calls();
    }

    /// The latest invitation that was not answered yet
    pub fn call(&self) -> Option<Invited> {
        self.calls.lock().unwrap().last().map(|(_, c)| c.clone())
    }

    /// Ends the invitations that the user has answered, and tells the devices that sent them.
    pub fn answer(&self, is_answered: impl Fn(&Invited) -> bool) {
        let calls = self.calls.lock().unwrap().clone();
        for (key, call) in calls.iter().filter(|(_, c)| is_answered(c)) {
            if let Some(at) = call.link.find(crate::crew::PATH) {
                self.send(key, Word::Answered(call.link[at..].into()));
            }
        }
        self.end_calls(|_, call| is_answered(call));
    }

    /// Ends the invitations to which this applies.
    fn end_calls(&self, ends: impl Fn(&String, &Invited) -> bool) {
        let mut calls = self.calls.lock().unwrap();
        let before = calls.len();
        calls.retain(|(key, call)| !ends(key, call));
        let has_changed = calls.len() != before;
        drop(calls);
        if has_changed {
            self.tell_about_calls();
        }
    }
}
