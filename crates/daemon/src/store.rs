//! SQLite database of the downloads and settings.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use qldm_ipc::plan::{Then, Traffic};
use qldm_ipc::torrent;
use qldm_ipc::video::{InList, Wish};
use qldm_ipc::{Address, Destination, Device, Event, Happened, NewDownload, Place, Server, Settings};
use rusqlite::{Connection, OptionalExtension, Row as SqlRow, params};

use crate::partners::{Bond, Tie};
use crate::secrets::{self, Secrets, open_text, seal_text};

const FIRST: i32 = 6;

/// Migrations. Released entries must not be changed.
const STEPS: &[&str] = &[
    "
    CREATE TABLE downloads (
        id            INTEGER PRIMARY KEY AUTOINCREMENT,
        url           TEXT NOT NULL,
        dir           TEXT NOT NULL,
        name          TEXT,
        category      TEXT,
        referer       TEXT,
        user_agent    TEXT,
        fallback_url  TEXT,
        sha256        TEXT,
        connections   INTEGER NOT NULL,
        rate_limit    INTEGER NOT NULL,
        priority      INTEGER NOT NULL,
        position      INTEGER NOT NULL,
        state         TEXT NOT NULL CHECK (state IN ('queued', 'paused', 'done', 'failed', 'removing')),
        error         TEXT,
        file          TEXT,
        size          INTEGER,
        untidy        TEXT,
        added_at      INTEGER NOT NULL,
        finished_at   INTEGER,
        secrets       BLOB,
        -- what the server called a finished file: a sign-in page may have come in its place
        content_type  TEXT,
        -- what is wanted of a video or a torrent, as JSON, and what there is to say about the finished file
        video         TEXT,
        torrent       TEXT,
        note          TEXT,
        -- where the finished file is to be moved, and while that happens, the exact path it gets
        to_dir        TEXT,
        to_name       TEXT,
        moving_to     TEXT,
        -- the folder of an unfinished one's files
        work          TEXT,
        -- the user still has to say something about it; since when it is only kept in case the user wants it back
        asks          INTEGER NOT NULL DEFAULT 0,
        dropped_at    INTEGER,
        -- whether others get a torrent (see `Sharing`), and the bytes they got
        sharing       INTEGER NOT NULL DEFAULT 0,
        given         INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE INDEX downloads_in_order ON downloads (priority DESC, position);
    CREATE TABLE events (
        download  INTEGER NOT NULL REFERENCES downloads (id) ON DELETE CASCADE,
        at        INTEGER NOT NULL,
        what      TEXT NOT NULL,
        detail    TEXT
    ) STRICT;
    CREATE INDEX events_of ON events (download);
    -- where files of a kind from a site went last
    CREATE TABLE places (
        site       TEXT NOT NULL,
        extension  TEXT NOT NULL,
        dir        TEXT NOT NULL,
        at         INTEGER NOT NULL,
        PRIMARY KEY (site, extension)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE settings (
        name   TEXT PRIMARY KEY,
        value  TEXT NOT NULL
    ) STRICT, WITHOUT ROWID;
",
    "
    -- the playlist or series a video belongs to, as JSON
    ALTER TABLE downloads ADD COLUMN list TEXT;
",
    "
    -- the server that sent the file, as JSON
    ALTER TABLE downloads ADD COLUMN server TEXT;
    ALTER TABLE downloads ADD COLUMN queue INTEGER NOT NULL DEFAULT 0;
    -- what happens when it is completed, as JSON
    ALTER TABLE downloads ADD COLUMN after TEXT;
    -- other addresses of the file, as JSON
    ALTER TABLE downloads ADD COLUMN mirrors TEXT;
    -- the bytes downloaded per day, site and extension, and the completed files
    CREATE TABLE traffic (
        day        INTEGER NOT NULL,
        site       TEXT NOT NULL,
        extension  TEXT NOT NULL,
        bytes      INTEGER NOT NULL,
        files      INTEGER NOT NULL,
        PRIMARY KEY (day, site, extension)
    ) STRICT, WITHOUT ROWID;
",
    "
    -- the items of feeds that are not new anymore
    CREATE TABLE feed_items (
        feed   INTEGER NOT NULL,
        item   TEXT NOT NULL,
        added  INTEGER NOT NULL,
        at     INTEGER NOT NULL,
        PRIMARY KEY (feed, item)
    ) STRICT, WITHOUT ROWID;
",
    "
    -- devices that can use the control page, with the SHA-256 of their key
    CREATE TABLE devices (
        id        INTEGER PRIMARY KEY AUTOINCREMENT,
        name      TEXT NOT NULL,
        key       TEXT NOT NULL,
        added_at  INTEGER NOT NULL,
        seen_at   INTEGER NOT NULL
    ) STRICT;
    DELETE FROM settings WHERE name = 'remote_key';
",
    "
    -- devices for cooperative downloads: this one waits for invitations at `address`, or the other one for those of this one
    CREATE TABLE partners (
        id        INTEGER PRIMARY KEY AUTOINCREMENT,
        name      TEXT NOT NULL,
        address   TEXT,
        key       TEXT NOT NULL,
        secret    TEXT NOT NULL,
        seen_at   INTEGER NOT NULL
    ) STRICT;
",
    "
    -- the same device in the table `devices`, if it can also control this one
    ALTER TABLE partners ADD COLUMN device INTEGER;
",
    "
    -- the permanent ID of each device, and its addresses in different networks, the last one first
    DELETE FROM partners;
    ALTER TABLE partners ADD COLUMN peer TEXT NOT NULL DEFAULT '';
    ALTER TABLE partners ADD COLUMN places TEXT NOT NULL DEFAULT '[]';
",
];

const APPLICATION_ID: i32 = 0x514C_444D;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Queued,
    Paused,
    Done,
    Failed,
    Removing,
}

impl Want {
    const ALL: [(Want, &str); 5] = [
        (Want::Queued, "queued"),
        (Want::Paused, "paused"),
        (Want::Done, "done"),
        (Want::Failed, "failed"),
        (Want::Removing, "removing"),
    ];

    fn text(self) -> &'static str {
        Want::ALL.iter().find(|(w, _)| *w == self).unwrap().1
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sharing {
    pub on: bool,
    pub always: bool,
    pub paused: bool,
}

impl Sharing {
    fn number(self) -> i64 {
        match self {
            Sharing { on: false, .. } => 0,
            Sharing { always, paused, .. } => (1 + i64::from(always)) * if paused { -1 } else { 1 },
        }
    }

    fn of(number: i64) -> Sharing {
        Sharing {
            on: number != 0,
            always: number.abs() > 1,
            paused: number < 0,
        }
    }

    pub fn is_active(self) -> bool {
        self.on && !self.paused
    }
}

#[derive(Clone)]
pub struct Row {
    pub id: i64,
    pub url: String,
    pub dir: PathBuf,
    pub name: Option<String>,
    pub category: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub fallback_url: Option<String>,
    pub mirrors: Vec<String>,
    pub sha256: Option<String>,
    pub connections: u32,
    pub rate_limit: u32,
    pub priority: i32,
    pub position: i64,
    pub want: Want,
    pub error: Option<String>,
    pub file: Option<PathBuf>,
    pub size: Option<u64>,
    /// Name of a journal that still has to be deleted.
    pub untidy: Option<PathBuf>,
    pub added_at: i64,
    pub finished_at: Option<i64>,
    pub content_type: Option<String>,
    pub video: Option<Wish>,
    pub list: Option<InList>,
    pub note: Option<String>,
    pub to: Option<Destination>,
    /// Set before the file is renamed or copied.
    pub moving_to: Option<PathBuf>,
    /// Temporary folder of the download.
    pub work: Option<PathBuf>,
    pub asks: bool,
    /// Canceled by the user; can be restored for a limited time.
    pub dropped_at: Option<i64>,
    pub torrent: Option<torrent::Wish>,
    pub sharing: Sharing,
    pub given: u64,
    pub server: Option<Server>,
    pub queue: u32,
    pub then: Then,
}

impl Row {
    pub fn goal(&self) -> &Path {
        self.to.as_ref().and_then(|t| t.dir.as_deref()).unwrap_or(&self.dir)
    }

    pub fn site(&self) -> String {
        crate::queue::site_of(self.referer.as_deref(), &self.url)
    }
}

pub struct Store {
    db: Mutex<Connection>,
}

fn failed(e: rusqlite::Error) -> io::Error {
    io::Error::other(format!("database error: {e}"))
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn text(p: &Path) -> io::Result<&str> {
    p.to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a path that is not valid Unicode"))
}

impl Store {
    pub fn open(path: &Path) -> io::Result<Store> {
        let mut db = Connection::open(path).map_err(failed)?;
        prepare(&mut db, path, STEPS)?;
        Ok(Store { db: Mutex::new(db) })
    }

    fn with<T>(&self, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> io::Result<T> {
        f(&mut self.db.lock().unwrap()).map_err(failed)
    }

    /// The entry is on disk when this function returns.
    pub fn add(&self, new: &NewDownload, dir: &Path, asks: bool) -> io::Result<Row> {
        let secrets = Secrets {
            cookie: new.cookie.clone(),
            authorization: new.authorization.clone(),
        };
        let sealed = if secrets.is_empty() {
            None
        } else {
            Some(secrets.seal()?)
        };
        let dir = text(dir)?;
        let video = new.video.as_ref().map(serde_json::to_string).transpose()?;
        let torrent = new.torrent.as_ref().map(serde_json::to_string).transpose()?;
        let list = new.list.as_ref().map(serde_json::to_string).transpose()?;
        let after = Some(new.then).filter(|t| *t != Then::Nothing);
        let after = after.as_ref().map(serde_json::to_string).transpose()?;
        let mirrors = Some(&new.mirrors).filter(|m| !m.is_empty());
        let mirrors = mirrors.map(serde_json::to_string).transpose()?;
        let want = if new.paused { Want::Paused } else { Want::Queued };
        self.with(|db| {
            db.query_row(
                "INSERT INTO downloads (url, dir, name, category, referer, user_agent, fallback_url, sha256, connections,
                     rate_limit, priority, state, secrets, added_at, video, asks, torrent, list, queue, after, mirrors, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21,
                     (SELECT coalesce(max(position), 0) + 1 FROM downloads))
                 RETURNING *",
                params![
                    new.url,
                    dir,
                    new.name,
                    new.category,
                    new.referer,
                    new.user_agent,
                    new.fallback_url,
                    new.sha256,
                    new.connections,
                    new.rate_limit,
                    new.priority,
                    want.text(),
                    sealed,
                    now(),
                    video,
                    asks,
                    torrent,
                    list,
                    new.queue.unwrap_or_default(),
                    after,
                    mirrors
                ],
                read,
            )
        })
    }

    /// Adds a download that was completed before.
    pub fn add_done(&self, new: &NewDownload, dir: &Path, done: &crate::backup::Done) -> io::Result<Option<Row>> {
        let row = self.add(new, dir, false)?;
        let file = text(&done.file)?;
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET state = 'done', file = ?2, size = ?3, added_at = ?4, finished_at = ?5 WHERE id = ?1",
                params![row.id, file, done.size as i64, done.added_at, done.finished_at],
            )
        })?;
        self.get(row.id)
    }

    pub fn all(&self) -> io::Result<Vec<Row>> {
        self.with(|db| {
            db.prepare("SELECT * FROM downloads ORDER BY id")?
                .query_map([], read)?
                .collect()
        })
    }

    pub fn get(&self, id: i64) -> io::Result<Option<Row>> {
        self.with(|db| {
            db.query_row("SELECT * FROM downloads WHERE id = ?1", [id], read)
                .optional()
        })
    }

    pub fn secrets(&self, id: i64) -> io::Result<Secrets> {
        let sealed: Option<Vec<u8>> =
            self.with(|db| db.query_row("SELECT secrets FROM downloads WHERE id = ?1", [id], |r| r.get(0)))?;
        sealed.map_or(Ok(Secrets::default()), |s| Secrets::open(&s))
    }

    pub fn want(&self, id: i64, want: Want, error: Option<&str>) -> io::Result<()> {
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET state = ?2, error = ?3 WHERE id = ?1 AND state NOT IN ('removing', 'done')",
                params![id, want.text(), error],
            )
        })
        .map(drop)
    }

    pub fn placed(&self, id: i64, file: &Path) -> io::Result<()> {
        let file = text(file)?;
        self.with(|db| db.execute("UPDATE downloads SET file = ?2 WHERE id = ?1", params![id, file]))
            .map(drop)
    }

    /// Selects a folder below the destination. Has no effect if it was already selected.
    pub fn sorted(&self, id: i64, folder: &str) -> io::Result<()> {
        let Some(row) = self.get(id)?.filter(|r| !r.dir.ends_with(folder)) else {
            return Ok(());
        };
        let dir = row.dir.join(folder);
        self.with(|db| db.execute("UPDATE downloads SET dir = ?2 WHERE id = ?1", params![id, text(&dir)?]))
            .map(drop)
    }

    pub fn finished(&self, id: i64, file: &Path, size: u64) -> io::Result<()> {
        let file = text(file)?;
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET state = 'done', error = NULL, untidy = coalesce(file, ?2), file = ?2, size = ?3,
                     finished_at = ?4, secrets = NULL,
                     to_dir = CASE WHEN work IS NULL THEN to_dir ELSE coalesce(to_dir, dir) END
                 WHERE id = ?1 AND state NOT IN ('removing', 'done')",
                params![id, file, size as i64, now()],
            )
        })
        .map(drop)
    }

    pub fn assign(&self, id: i64, queue: u32, then: Then) -> io::Result<()> {
        let then = serde_json::to_string(&then)?;
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET queue = ?2, after = ?3 WHERE id = ?1",
                params![id, queue, then],
            )
        })
        .map(drop)
    }

    pub fn count_traffic(&self, all: &[Traffic]) -> io::Result<()> {
        self.with(|db| {
            let tx = db.transaction()?;
            for t in all {
                tx.execute(
                    "INSERT INTO traffic VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT DO UPDATE
                         SET bytes = bytes + excluded.bytes, files = files + excluded.files",
                    params![t.day, t.site, t.extension, t.bytes as i64, t.files],
                )?;
            }
            tx.commit()
        })
    }

    pub fn traffic(&self, since: i32) -> io::Result<Vec<Traffic>> {
        self.with(|db| {
            db.prepare("SELECT day, site, extension, bytes, files FROM traffic WHERE day >= ?1 ORDER BY day")?
                .query_map([since], |r| {
                    Ok(Traffic {
                        day: r.get(0)?,
                        site: r.get(1)?,
                        extension: r.get(2)?,
                        bytes: r.get::<_, i64>(3)? as u64,
                        files: r.get(4)?,
                    })
                })?
                .collect()
        })
    }

    pub fn served(&self, id: i64, by: &Server) -> io::Result<()> {
        let by = serde_json::to_string(by)?;
        self.with(|db| db.execute("UPDATE downloads SET server = ?2 WHERE id = ?1", params![id, by]))
            .map(drop)
    }

    pub fn describe(&self, id: i64, content_type: Option<&str>, note: Option<&str>) -> io::Result<()> {
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET content_type = ?2, note = ?3 WHERE id = ?1",
                params![id, content_type, note],
            )
        })
        .map(drop)
    }

    pub fn tidied(&self, id: i64) -> io::Result<()> {
        self.with(|db| db.execute("UPDATE downloads SET untidy = NULL WHERE id = ?1", [id]))
            .map(drop)
    }

    /// Marks downloads for removal. The entries are deleted after their files.
    pub fn remove(&self, ids: &[i64], delete_file: bool) -> io::Result<Vec<Row>> {
        self.with(|db| {
            let tx = db.transaction()?;
            let mut left = Vec::new();
            {
                let mut get = tx.prepare("SELECT * FROM downloads WHERE id = ?1")?;
                let mut delete = tx.prepare("DELETE FROM downloads WHERE id = ?1")?;
                let mut mark = tx.prepare("UPDATE downloads SET state = 'removing', secrets = NULL WHERE id = ?1")?;
                for id in ids {
                    let Some(row) = get.query_row([id], read).optional()? else {
                        continue;
                    };
                    let whole = row.want == Want::Done && row.work.is_none();
                    if whole && !delete_file {
                        delete.execute([id])?;
                        continue;
                    }
                    if !whole {
                        mark.execute([id])?;
                    }
                    left.push(row);
                }
            }
            tx.commit()?;
            Ok(left)
        })
    }

    pub fn delete(&self, ids: &[i64]) -> io::Result<()> {
        self.with(|db| {
            let tx = db.transaction()?;
            {
                let mut delete = tx.prepare("DELETE FROM downloads WHERE id = ?1")?;
                for id in ids {
                    delete.execute([id])?;
                }
            }
            tx.commit()
        })
    }

    pub fn clear_finished(&self) -> io::Result<()> {
        let sql = "DELETE FROM downloads WHERE state = 'done' AND work IS NULL AND sharing = 0";
        self.with(|db| db.execute(sql, [])).map(drop)
    }

    pub fn choose(&self, id: i64, wish: &torrent::Wish) -> io::Result<()> {
        let wish = serde_json::to_string(wish)?;
        self.with(|db| db.execute("UPDATE downloads SET torrent = ?2 WHERE id = ?1", params![id, wish]))
            .map(drop)
    }

    /// Applies the requested folder and name to a download that has no file yet.
    pub fn settle(&self, id: i64) -> io::Result<()> {
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET dir = coalesce(to_dir, dir), name = coalesce(to_name, name), to_dir = NULL, to_name = NULL
                 WHERE id = ?1 AND file IS NULL",
                [id],
            )
        })
        .map(drop)
    }

    pub fn share(&self, id: i64, sharing: Sharing) -> io::Result<()> {
        let sharing = sharing.number();
        self.with(|db| db.execute("UPDATE downloads SET sharing = ?2 WHERE id = ?1", [id, sharing]))
            .map(drop)
    }

    pub fn gave(&self, id: i64, given: u64) -> io::Result<()> {
        self.with(|db| db.execute("UPDATE downloads SET given = ?2 WHERE id = ?1", [id, given as i64]))
            .map(drop)
    }

    pub fn change(&self, id: i64, priority: Option<i32>, rate_limit: Option<u32>) -> io::Result<()> {
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET priority = coalesce(?2, priority), rate_limit = coalesce(?3, rate_limit) WHERE id = ?1",
                params![id, priority, rate_limit],
            )
        })
        .map(drop)
    }

    pub fn mirror(&self, id: i64, urls: &[String]) -> io::Result<()> {
        let urls = serde_json::to_string(urls)?;
        self.with(|db| db.execute("UPDATE downloads SET mirrors = ?2 WHERE id = ?1", params![id, urls]))
            .map(drop)
    }

    pub fn works_in(&self, id: i64, work: &Path, file: Option<&Path>) -> io::Result<()> {
        let (work, file) = (text(work)?, file.map(text).transpose()?);
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET work = ?2, file = coalesce(?3, file) WHERE id = ?1",
                params![id, work, file],
            )
        })
        .map(drop)
    }

    pub fn answered(&self, id: i64, to: &Destination, want: Want) -> io::Result<()> {
        self.destine(id, to)?;
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET asks = 0, state = CASE state WHEN 'done' THEN 'done' ELSE ?2 END, error = NULL
                 WHERE id = ?1 AND state != 'removing'",
                params![id, want.text()],
            )
        })
        .map(drop)
    }

    pub fn drop_or_not(&self, id: i64, dropped_at: Option<i64>) -> io::Result<()> {
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET dropped_at = ?2 WHERE id = ?1",
                params![id, dropped_at],
            )
        })
        .map(drop)
    }

    pub fn stuck(&self, id: i64, why: Option<&str>) -> io::Result<()> {
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET error = ?2, moving_to = NULL WHERE id = ?1",
                params![id, why],
            )
        })
        .map(drop)
    }

    pub fn happened(&self, id: i64, what: Happened, detail: Option<&str>) -> io::Result<()> {
        let what = serde_json::to_value(what)?;
        self.with(|db| {
            db.execute(
                "DELETE FROM events WHERE download = ?1 AND rowid NOT IN
                     (SELECT rowid FROM events WHERE download = ?1 ORDER BY rowid DESC LIMIT 199)",
                [id],
            )?;
            db.execute(
                "INSERT INTO events SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM downloads WHERE id = ?1)",
                params![id, now(), what.as_str(), detail],
            )
        })
        .map(drop)
    }

    pub fn history(&self, id: i64) -> io::Result<Vec<Event>> {
        self.with(|db| {
            db.prepare("SELECT at, what, detail FROM events WHERE download = ?1 ORDER BY rowid")?
                .query_map([id], |r| {
                    let what: String = r.get(1)?;
                    Ok(Event {
                        at: r.get(0)?,
                        what: serde_json::from_value(what.into()).unwrap_or(Happened::Other),
                        detail: r.get(2)?,
                    })
                })?
                .collect()
        })
    }

    pub fn went_to(&self, site: &str, extension: &str, dir: &Path) -> io::Result<()> {
        let dir = text(dir)?;
        self.with(|db| {
            db.execute(
                "INSERT OR REPLACE INTO places VALUES (?1, ?2, ?3, ?4)",
                params![site, extension, dir, now()],
            )?;
            db.execute(
                "DELETE FROM places WHERE (site, extension) NOT IN
                     (SELECT site, extension FROM places ORDER BY at DESC LIMIT 500)",
                [],
            )
        })
        .map(drop)
    }

    /// The known items of a feed, and whether they were added to the list.
    pub fn items_of(&self, feed: u32) -> io::Result<std::collections::HashMap<String, bool>> {
        self.with(|db| {
            db.prepare("SELECT item, added FROM feed_items WHERE feed = ?1")?
                .query_map([feed], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
    }

    pub fn note_items(&self, feed: u32, items: &[(String, bool)]) -> io::Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        self.with(|db| {
            let all = db.unchecked_transaction()?;
            for (item, added) in items {
                all.execute(
                    "INSERT INTO feed_items VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT DO UPDATE SET added = max(added, excluded.added)",
                    params![feed, item, added, now()],
                )?;
            }
            all.commit()
        })
    }

    pub fn forget_feed(&self, feed: u32) -> io::Result<()> {
        self.with(|db| db.execute("DELETE FROM feed_items WHERE feed = ?1", [feed]))
            .map(drop)
    }

    /// The devices that can use the control page, with the hashes of their keys.
    pub fn devices(&self) -> io::Result<Vec<(Device, String)>> {
        self.with(|db| {
            db.prepare("SELECT id, name, added_at, seen_at, key FROM devices ORDER BY id")?
                .query_map([], |r| {
                    let device = Device {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        added_at: r.get(2)?,
                        seen_at: r.get(3)?,
                    };
                    Ok((device, r.get(4)?))
                })?
                .collect()
        })
    }

    pub fn add_device(&self, name: &str, key: &str) -> io::Result<Device> {
        let at = now();
        let id = self.with(|db| {
            db.execute(
                "INSERT INTO devices (name, key, added_at, seen_at) VALUES (?1, ?2, ?3, ?3)",
                params![name, key, at],
            )?;
            Ok(db.last_insert_rowid())
        })?;
        Ok(Device {
            id,
            name: name.into(),
            added_at: at,
            seen_at: at,
        })
    }

    pub fn saw_device(&self, id: i64, at: i64) -> io::Result<()> {
        self.with(|db| db.execute("UPDATE devices SET seen_at = ?2 WHERE id = ?1", [id, at]))
            .map(drop)
    }

    pub fn rename_device(&self, id: i64, name: &str) -> io::Result<()> {
        self.with(|db| db.execute("UPDATE devices SET name = ?2 WHERE id = ?1", params![id, name]))
            .map(drop)
    }

    /// Forgets a device, or all of them.
    pub fn forget_devices(&self, id: Option<i64>) -> io::Result<()> {
        self.with(|db| db.execute("DELETE FROM devices WHERE id = ?1 OR ?1 IS NULL", [id]))
            .map(drop)
    }

    /// The devices for cooperative downloads. Their secrets are encrypted like passwords.
    pub fn bonds(&self) -> io::Result<Vec<Bond>> {
        let all: Vec<(Bond, String)> = self.with(|db| {
            db.prepare("SELECT id, name, places, key, seen_at, secret, device, peer FROM partners ORDER BY id")?
                .query_map([], |r| {
                    let tie = Tie {
                        key: r.get(3)?,
                        peer: r.get(7)?,
                        ..Tie::default()
                    };
                    let bond = Bond {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        places: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                        tie,
                        seen_at: r.get(4)?,
                        device: r.get(6)?,
                    };
                    Ok((bond, r.get(5)?))
                })?
                .collect()
        })?;
        // A secret of another user or computer cannot be opened. Such a device has to be added again.
        let open = |(mut bond, sealed): (Bond, String)| {
            bond.tie.secret = open_text(&sealed).ok()?;
            Some(bond)
        };
        Ok(all.into_iter().filter_map(open).collect())
    }

    pub fn add_bond(&self, bond: &Bond) -> io::Result<i64> {
        let id = self.with(|db| {
            db.execute(
                "INSERT INTO partners (name, key, secret, seen_at) VALUES ('', '', '', 0)",
                [],
            )?;
            Ok(db.last_insert_rowid())
        })?;
        self.change_bond(&Bond { id, ..bond.clone() })?;
        Ok(id)
    }

    /// Saves a changed device.
    pub fn change_bond(&self, bond: &Bond) -> io::Result<()> {
        let sealed = seal_text(&bond.tie.secret)?;
        let places = serde_json::to_string(&bond.places)?;
        let change =
            "UPDATE partners SET name = ?2, key = ?3, secret = ?4, seen_at = ?5, device = ?6, peer = ?7, places = ?8
            WHERE id = ?1";
        let Bond {
            id,
            name,
            tie,
            seen_at,
            device,
            ..
        } = bond;
        self.with(|db| {
            db.execute(
                change,
                params![id, name, tie.key, sealed, seen_at, device, tie.peer, places],
            )
        })
        .map(drop)
    }

    /// The permanent ID of this device. The devices for cooperative downloads recognize it by this.
    pub fn own_id(&self) -> io::Result<String> {
        let new = serde_json::to_string(&crate::web::new_key()?)?;
        let saved: String = self.with(|db| {
            db.execute(
                "INSERT INTO settings VALUES ('own_id', ?1) ON CONFLICT DO NOTHING",
                [new],
            )?;
            db.query_row("SELECT value FROM settings WHERE name = 'own_id'", [], |r| r.get(0))
        })?;
        Ok(serde_json::from_str(&saved)?)
    }

    pub fn forget_bond(&self, id: i64) -> io::Result<()> {
        self.with(|db| db.execute("DELETE FROM partners WHERE id = ?1", [id]))
            .map(drop)
    }

    pub fn places(&self) -> io::Result<Vec<(String, String, PathBuf)>> {
        self.with(|db| {
            db.prepare("SELECT site, extension, dir FROM places ORDER BY at DESC, site")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?.into())))?
                .collect()
        })
    }

    pub fn destine(&self, id: i64, to: &Destination) -> io::Result<()> {
        let dir = to.dir.as_deref().map(text).transpose()?;
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET to_dir = coalesce(?2, to_dir), to_name = coalesce(?3, to_name) WHERE id = ?1",
                params![id, dir, to.name],
            )
        })
        .map(drop)
    }

    pub fn moving(&self, id: i64, file: &Path) -> io::Result<()> {
        let file = text(file)?;
        self.with(|db| db.execute("UPDATE downloads SET moving_to = ?2 WHERE id = ?1", params![id, file]))
            .map(drop)
    }

    pub fn moved(&self, was: &Row, file: &Path, note: Option<&str>) -> io::Result<()> {
        let to = was.to.clone().unwrap_or_default();
        let to_dir = to.dir.as_deref().map(text).transpose()?;
        let dir = text(file.parent().unwrap_or(Path::new("")))?;
        let file = text(file)?;
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET file = ?2, dir = ?3, note = coalesce(?4, note), to_dir = nullif(to_dir, ?5),
                     to_name = nullif(to_name, ?6), moving_to = NULL, work = NULL, error = NULL
                 WHERE id = ?1",
                params![was.id, file, dir, note, to_dir, to.name],
            )
        })
        .map(drop)
    }

    pub fn readdress(&self, id: i64, to: &Address, secrets: &Secrets) -> io::Result<()> {
        let sealed = if secrets.is_empty() {
            None
        } else {
            Some(secrets.seal()?)
        };
        self.with(|db| {
            db.execute(
                "UPDATE downloads SET url = ?2, referer = ?3, user_agent = ?4, secrets = ?5, fallback_url = NULL,
                     state = 'queued', error = NULL
                 WHERE id = ?1 AND state NOT IN ('removing', 'done')",
                params![id, to.url, to.referer, to.user_agent, sealed],
            )
        })
        .map(drop)
    }

    pub fn move_to(&self, id: i64, to: Place) -> io::Result<bool> {
        self.with(|db| {
            let tx = db.transaction()?;
            let (priority, position): (i32, i64) =
                tx.query_row("SELECT priority, position FROM downloads WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let set = |id: i64, position: i64| {
                tx.execute("UPDATE downloads SET position = ?2 WHERE id = ?1", [id, position])
            };
            match to {
                Place::First | Place::Last => {
                    let (least, most): (i64, i64) =
                        tx.query_row("SELECT min(position), max(position) FROM downloads", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    set(id, if to == Place::First { least - 1 } else { most + 1 })?;
                }
                Place::Up | Place::Down => {
                    let (sign, order) = if to == Place::Up { ("<", "DESC") } else { (">", "ASC") };
                    let sql = format!(
                        "SELECT id, position FROM downloads WHERE priority = ?1 AND position {sign} ?2 AND state != 'done'
                         ORDER BY position {order} LIMIT 1"
                    );
                    let other: Option<(i64, i64)> =
                        tx.query_row(&sql, params![priority, position], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
                    if let Some((other, there)) = other {
                        set(id, there)?;
                        set(other, position)?;
                    }
                }
                Place::Before(other) => {
                    let there: Option<i64> = tx
                        .query_row(
                            "SELECT position FROM downloads WHERE id = ?1 AND priority = ?2 AND id != ?3",
                            params![other, priority, id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let Some(there) = there else {
                        return Ok(false);
                    };
                    tx.execute("UPDATE downloads SET position = position + 1 WHERE position >= ?1", [there])?;
                    set(id, there)?;
                }
            }
            tx.commit()?;
            Ok(true)
        })
    }

    pub fn settings(&self) -> io::Result<Settings> {
        let saved: Vec<(String, String)> = self.with(|db| {
            db.prepare("SELECT name, value FROM settings")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })?;
        let mut all = serde_json::to_value(Settings::default())?;
        let has_categories = saved.iter().any(|(name, _)| name == "categories");
        for (name, value) in saved {
            if let Some(slot) = all.get_mut(&name) {
                *slot = serde_json::from_str(&value)?;
            }
        }
        let mut all: Settings = serde_json::from_value(all)?;
        // Cannot be decrypted by another Windows user
        all.proxy_password = secrets::open_text(&all.proxy_password).unwrap_or_default();
        all.torrent_proxy_password = secrets::open_text(&all.torrent_proxy_password).unwrap_or_default();
        if !has_categories {
            all.categories = qldm_ipc::usual_categories(&download_folder(&all)?);
        }
        Ok(all)
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        let mut settings = settings.clone();
        settings.proxy_password = secrets::seal_text(&settings.proxy_password)?;
        settings.torrent_proxy_password = secrets::seal_text(&settings.torrent_proxy_password)?;
        let all = serde_json::to_value(settings)?;
        self.with(|db| {
            let tx = db.transaction()?;
            for (name, value) in all.as_object().into_iter().flatten() {
                tx.execute(
                    "INSERT INTO settings VALUES (?1, ?2) ON CONFLICT (name) DO UPDATE SET value = excluded.value",
                    params![name, value.to_string()],
                )?;
            }
            tx.commit()
        })
    }
}

pub fn download_folder(settings: &Settings) -> io::Result<PathBuf> {
    settings
        .download_dir
        .clone()
        .map_or_else(qldm_ipc::downloads_folder, Ok)
}

fn read(r: &SqlRow<'_>) -> rusqlite::Result<Row> {
    let state: String = r.get("state")?;
    Ok(Row {
        id: r.get("id")?,
        url: r.get("url")?,
        dir: r.get::<_, String>("dir")?.into(),
        name: r.get("name")?,
        category: r.get("category")?,
        referer: r.get("referer")?,
        user_agent: r.get("user_agent")?,
        fallback_url: r.get("fallback_url")?,
        mirrors: r
            .get::<_, Option<String>>("mirrors")?
            .and_then(|m| serde_json::from_str(&m).ok())
            .unwrap_or_default(),
        sha256: r.get("sha256")?,
        connections: r.get("connections")?,
        rate_limit: r.get("rate_limit")?,
        priority: r.get("priority")?,
        position: r.get("position")?,
        want: Want::ALL
            .iter()
            .find(|(_, t)| *t == state)
            .map_or(Want::Failed, |(w, _)| *w),
        error: r.get("error")?,
        file: r.get::<_, Option<String>>("file")?.map(Into::into),
        size: r.get::<_, Option<i64>>("size")?.map(|s| s as u64),
        untidy: r.get::<_, Option<String>>("untidy")?.map(Into::into),
        added_at: r.get("added_at")?,
        finished_at: r.get("finished_at")?,
        content_type: r.get("content_type")?,
        video: r
            .get::<_, Option<String>>("video")?
            .map(|v| serde_json::from_str(&v).unwrap_or_default()),
        list: r
            .get::<_, Option<String>>("list")?
            .and_then(|l| serde_json::from_str(&l).ok()),
        note: r.get("note")?,
        to: {
            let to = Destination {
                dir: r.get::<_, Option<String>>("to_dir")?.map(Into::into),
                name: r.get("to_name")?,
            };
            Some(to).filter(|t| *t != Destination::default())
        },
        moving_to: r.get::<_, Option<String>>("moving_to")?.map(Into::into),
        work: r.get::<_, Option<String>>("work")?.map(Into::into),
        asks: r.get("asks")?,
        dropped_at: r.get("dropped_at")?,
        torrent: r
            .get::<_, Option<String>>("torrent")?
            .map(|t| serde_json::from_str(&t).unwrap_or_default()),
        sharing: Sharing::of(r.get("sharing")?),
        given: r.get::<_, i64>("given")? as u64,
        server: r
            .get::<_, Option<String>>("server")?
            .and_then(|s| serde_json::from_str(&s).ok()),
        queue: r.get("queue")?,
        then: r
            .get::<_, Option<String>>("after")?
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default(),
    })
}

/// Checks the database and applies missing migrations in one transaction.
fn prepare(db: &mut Connection, path: &Path, steps: &[&str]) -> io::Result<()> {
    let number = |db: &Connection, name: &str| {
        db.pragma_query_value(None, name, |r| r.get::<_, i32>(0))
            .map_err(failed)
    };
    db.busy_timeout(std::time::Duration::from_secs(5)).map_err(failed)?;
    let (id, version) = (number(db, "application_id")?, number(db, "user_version")?);
    let empty: bool = db
        .query_row("SELECT NOT EXISTS (SELECT 1 FROM sqlite_schema)", [], |r| r.get(0))
        .map_err(failed)?;
    if id != APPLICATION_ID && !(id == 0 && empty) {
        return Err(io::Error::other(format!("{} is not a QLDM database", path.display())));
    }
    let newest = FIRST - 1 + steps.len() as i32;
    if version > newest {
        return Err(io::Error::other(format!(
            "{} was written by a newer version of QLDM (format {version}, this one knows {newest})",
            path.display(),
        )));
    }
    if (1..FIRST).contains(&version) {
        return Err(io::Error::other(format!(
            "{} has an unsupported database format",
            path.display()
        )));
    }
    let sound: String = db
        .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .map_err(failed)?;
    if sound != "ok" {
        return Err(io::Error::other(format!("{} is damaged ({sound})", path.display())));
    }
    db.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA secure_delete = ON; PRAGMA foreign_keys = ON;",
    )
    .map_err(failed)?;
    if version == newest {
        return Ok(());
    }
    if version > 0 {
        let copy = path.with_extension(format!("v{version}.backup.db"));
        let _ = std::fs::remove_file(&copy);
        db.execute("VACUUM INTO ?1", [text(&copy)?]).map_err(failed)?;
    }
    let tx = db.transaction().map_err(failed)?;
    let done = if version == 0 { 0 } else { version - FIRST + 1 };
    for sql in &steps[done as usize..] {
        tx.execute_batch(sql).map_err(failed)?;
    }
    tx.pragma_update(None, "application_id", APPLICATION_ID)
        .map_err(failed)?;
    tx.pragma_update(None, "user_version", newest).map_err(failed)?;
    tx.commit().map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(url: &str) -> NewDownload {
        NewDownload {
            url: url.into(),
            ..Default::default()
        }
    }

    fn order(s: &Store) -> Vec<i64> {
        let mut rows = s.all().unwrap();
        rows.sort_by_key(|r| (-r.priority, r.position));
        rows.iter().map(|r| r.id).collect()
    }

    #[test]
    fn entries_and_settings_are_there_after_reopening() {
        let dir = testkit::folder("store", "reopen");
        let path = dir.join("qldm.db");
        let s = Store::open(&path).unwrap();
        let id = s
            .add(
                &NewDownload {
                    name: Some("ü.bin".into()),
                    priority: -2,
                    ..new("https://a/")
                },
                Path::new(r"C:\d"),
                false,
            )
            .unwrap()
            .id;
        s.want(id, Want::Failed, Some("why")).unwrap();
        s.save_settings(&Settings {
            max_active: 7,
            torrent_proxy_password: "s3cret".into(),
            ..Default::default()
        })
        .unwrap();
        drop(s);
        let s = Store::open(&path).unwrap();
        let r = s.get(id).unwrap().unwrap();
        assert_eq!(
            (r.name.as_deref(), r.priority, r.want, r.error.as_deref()),
            (Some("ü.bin"), -2, Want::Failed, Some("why"))
        );
        let settings = s.settings().unwrap();
        assert_eq!(
            (settings.max_active, settings.torrent_proxy_password.as_str()),
            (7, "s3cret")
        );
        for file in std::fs::read_dir(&*dir).unwrap().flatten() {
            let bytes = std::fs::read(file.path()).unwrap_or_default();
            assert!(!bytes.windows(6).any(|w| w == b"s3cret"), "{:?}", file.path());
        }
        assert!(s.get(99).unwrap().is_none());
    }

    #[test]
    fn a_finished_or_removed_entry_does_not_come_back() {
        let dir = testkit::folder("store", "final");
        let s = Store::open(&dir.join("qldm.db")).unwrap();
        let (a, b) = (
            s.add(&new("https://a/"), &dir, false).unwrap().id,
            s.add(&new("https://b/"), &dir, false).unwrap().id,
        );
        s.finished(a, &dir.join("a"), 5).unwrap();
        s.want(a, Want::Paused, None).unwrap();
        assert_eq!(s.remove(&[b, 99], false).unwrap().len(), 1);
        s.finished(b, &dir.join("b"), 5).unwrap();
        s.want(b, Want::Queued, None).unwrap();
        let want = |id| s.get(id).unwrap().unwrap().want;
        assert_eq!((want(a), want(b)), (Want::Done, Want::Removing));
        s.clear_finished().unwrap();
        assert_eq!(order(&s), [b]);
    }

    #[test]
    fn the_order() {
        let dir = testkit::folder("store", "order");
        let s = Store::open(&dir.join("qldm.db")).unwrap();
        for i in 1..=4 {
            assert_eq!(s.add(&new("https://a/"), &dir, false).unwrap().id, i);
        }
        s.move_to(3, Place::Up).unwrap();
        assert_eq!(order(&s), [1, 3, 2, 4]);
        s.move_to(1, Place::Last).unwrap();
        s.move_to(4, Place::First).unwrap();
        assert_eq!(order(&s), [4, 3, 2, 1]);
        s.move_to(4, Place::Up).unwrap();
        s.move_to(3, Place::Down).unwrap();
        assert_eq!(order(&s), [4, 2, 3, 1]);
        assert!(s.move_to(1, Place::Before(2)).unwrap());
        assert_eq!(order(&s), [4, 1, 2, 3]);
        assert!(s.move_to(4, Place::Before(3)).unwrap());
        assert_eq!(order(&s), [1, 2, 4, 3]);
        assert!(s.move_to(1, Place::Before(2)).unwrap(), "where it is already");
        assert!(!s.move_to(1, Place::Before(1)).unwrap() && !s.move_to(1, Place::Before(9)).unwrap());
        assert_eq!(order(&s), [1, 2, 4, 3]);
        s.change(4, Some(5), None).unwrap();
        assert_eq!(order(&s), [4, 1, 2, 3]);
        assert!(!s.move_to(2, Place::Before(4)).unwrap(), "another priority");
    }

    #[test]
    fn secrets_are_not_readable_in_any_file_and_go_when_they_have_served() {
        let dir = testkit::folder("store", "secrets");
        let s = Store::open(&dir.join("qldm.db")).unwrap();
        let id = s
            .add(
                &NewDownload {
                    cookie: Some("session=s3cret".into()),
                    ..new("https://a/")
                },
                &dir,
                false,
            )
            .unwrap()
            .id;
        for f in std::fs::read_dir(&*dir).unwrap() {
            let bytes = std::fs::read(f.unwrap().path()).unwrap();
            assert!(!bytes.windows(6).any(|w| w == b"s3cret"));
        }
        assert_eq!(s.secrets(id).unwrap().cookie.as_deref(), Some("session=s3cret"));
        s.finished(id, &dir.join("a"), 1).unwrap();
        assert!(s.secrets(id).unwrap().is_empty());
    }

    #[test]
    fn a_new_format_is_all_or_nothing() {
        let dir = testkit::folder("store", "formats");
        let path = dir.join("qldm.db");
        let s = Store::open(&path).unwrap();
        s.add(&new("https://a/"), &dir, false).unwrap();
        drop(s);
        let version = |db: &Connection| {
            db.pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
                .unwrap()
        };

        let step = "ALTER TABLE downloads ADD COLUMN extra TEXT NOT NULL DEFAULT 'x';";
        let mut db = Connection::open(&path).unwrap();
        let with = |more: &[&'static str]| [STEPS, more].concat();
        let now = FIRST - 1 + STEPS.len() as i32;
        assert!(prepare(&mut db, &path, &with(&[step, "CREATE TABLE downloads (id INTEGER);"])).is_err());
        assert_eq!(version(&db), now);
        assert!(db.prepare("SELECT extra FROM downloads").is_err());

        prepare(&mut db, &path, &with(&[step])).unwrap();
        assert_eq!(version(&db), now + 1);
        let (url, extra): (String, String) = db
            .query_row("SELECT url, extra FROM downloads", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((url.as_str(), extra.as_str()), ("https://a/", "x"));
        drop(db);

        let e = Store::open(&path).err().unwrap();
        assert!(e.to_string().contains("newer version"), "{e}");
        assert_eq!(
            Store::open(&dir.join(format!("qldm.v{now}.backup.db")))
                .unwrap()
                .all()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn a_file_that_is_not_ours_or_is_damaged_is_refused_and_left_as_it_is() {
        let dir = testkit::folder("store", "foreign");
        let foreign = dir.join("foreign.db");
        Connection::open(&foreign)
            .unwrap()
            .execute_batch("CREATE TABLE t (x);")
            .unwrap();
        assert!(
            Store::open(&foreign)
                .err()
                .unwrap()
                .to_string()
                .contains("not a QLDM database")
        );

        let path = dir.join("qldm.db");
        let s = Store::open(&path).unwrap();
        for _ in 0..200 {
            s.add(&new(&format!("https://a/{}", "x".repeat(200))), &dir, false)
                .unwrap();
        }
        drop(s);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[4096 * 2..4096 * 6].fill(0x55);
        std::fs::write(&path, &bytes).unwrap();
        assert!(Store::open(&path).is_err());
        assert!(std::fs::read(&path).unwrap() == bytes);
    }
}
