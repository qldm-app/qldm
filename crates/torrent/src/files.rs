//! Torrent storage and resume data.
//!
//! librqbit saves its piece list without flushing the files first, so it cannot be used after a power failure.

use std::any::TypeId;
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::SystemTime;

use librqbit::storage::filesystem::FilesystemStorageFactory;
use librqbit::storage::{StorageFactory, StorageFactoryExt, TorrentStorage};
use librqbit::{ManagedTorrentShared, TorrentMetadata};
use qldm_engine::{faults, write_whole};

use crate::meta::Info;

struct Slot {
    place: Option<PathBuf>,
    chosen: bool,
    size: u64,
    open: Option<Arc<File>>,
    writable: bool,
    dirty: bool,
}

pub struct Files {
    root: PathBuf,
    single: bool,
    slots: Vec<RwLock<Slot>>,
    pub finished: bool,
    pieces: Mutex<Vec<u8>>,
    ended: RwLock<bool>,
    trouble: Mutex<Option<String>>,
}

impl Files {
    pub fn new(info: &Info, root: &Path, rest: &Path, chosen: Option<&[usize]>, finished: bool) -> Files {
        let slots = info.files.iter().enumerate().map(|(i, f)| {
            let chosen = !f.padding && chosen.is_none_or(|c| c.contains(&i));
            let place = match (f.padding, chosen, info.single) {
                (true, ..) => None,
                (_, false, _) => Some(rest.join(i.to_string())),
                (_, _, true) => Some(root.to_path_buf()),
                (_, _, false) => Some(root.join(&f.path)),
            };
            RwLock::new(Slot {
                place,
                chosen,
                size: f.size,
                open: None,
                writable: false,
                dirty: false,
            })
        });
        Files {
            slots: slots.collect(),
            root: root.to_path_buf(),
            single: info.single,
            finished,
            pieces: Mutex::default(),
            ended: RwLock::new(false),
            trouble: Mutex::default(),
        }
    }

    pub fn chosen(&self) -> impl Iterator<Item = (PathBuf, u64)> {
        self.slots.iter().filter_map(|s| {
            let s = s.read().unwrap();
            s.place.clone().filter(|_| s.chosen).map(|p| (p, s.size))
        })
    }

    pub fn are_there(&self) -> bool {
        self.chosen()
            .all(|(p, size)| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == size))
    }

    pub fn changed_since(&self, then: SystemTime) -> bool {
        self.chosen().any(|(p, _)| {
            std::fs::metadata(p)
                .and_then(|m| m.modified())
                .map_or(true, |t| t > then)
        })
    }

    pub fn trouble(&self) -> Option<String> {
        self.trouble.lock().unwrap().clone()
    }

    pub fn add_pieces(&self, more: &[u8]) {
        let mut pieces = self.pieces.lock().unwrap();
        if pieces.len() < more.len() {
            pieces.resize(more.len(), 0);
        }
        pieces.iter_mut().zip(more).for_each(|(p, m)| *p |= m);
    }

    pub fn pieces(&self) -> Vec<u8> {
        self.pieces.lock().unwrap().clone()
    }

    pub fn save(&self, note: &Path) -> io::Result<()> {
        let pieces = self.pieces();
        self.flush()?;
        write_whole(note, &pieces)
    }

    fn with<T>(&self, file: usize, write: bool, act: impl FnMut(&File) -> io::Result<T>) -> anyhow::Result<T> {
        let ended = self.ended.read().unwrap();
        anyhow::ensure!(!*ended, "the torrent was stopped");
        let slot = self
            .slots
            .get(file)
            .ok_or(io::ErrorKind::NotFound)
            .map_err(io::Error::from)?;
        self.act(slot, write, act).map_err(|e| {
            if write {
                let place = slot.read().unwrap().place.clone().unwrap_or_default();
                let mut trouble = self.trouble.lock().unwrap();
                trouble.get_or_insert_with(|| match e.kind() {
                    io::ErrorKind::StorageFull => "not enough disk space".into(),
                    _ => format!("{}: {e}", place.display()),
                });
            }
            e.into()
        })
    }

    fn act<T>(&self, slot: &RwLock<Slot>, write: bool, mut act: impl FnMut(&File) -> io::Result<T>) -> io::Result<T> {
        {
            let s = slot.read().unwrap();
            if let Some(open) = s.open.as_ref().filter(|_| !write || (s.writable && s.dirty)) {
                return act(open);
            }
        }
        let mut s = slot.write().unwrap();
        if s.open.is_none() || (write && !s.writable) {
            let place = s.place.clone().ok_or(io::ErrorKind::NotFound)?;
            s.open = Some(Arc::new(self.open(&place, write)?));
            s.writable = write;
        }
        s.dirty |= write;
        act(s.open.as_ref().expect("just opened"))
    }

    fn open(&self, place: &Path, write: bool) -> io::Result<File> {
        if !write {
            return File::open(place);
        }
        if self.finished {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the file was changed after the download",
            ));
        }
        if let Some(folder) = place.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut options = OpenOptions::new();
        let file = options
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(place)?;
        sparse(&file);
        Ok(file)
    }

    fn flush(&self) -> io::Result<()> {
        for slot in &self.slots {
            if !slot.read().unwrap().dirty {
                continue;
            }
            let file = {
                let mut s = slot.write().unwrap();
                s.dirty = false;
                s.open.clone()
            };
            if let Some(Err(e)) = file.map(|f| faults::sync(&f)) {
                slot.write().unwrap().dirty = true;
                return Err(e);
            }
        }
        Ok(())
    }

    pub fn end(&self) {
        *self.ended.write().unwrap() = true;
        for slot in &self.slots {
            slot.write().unwrap().open = None;
        }
    }

    pub fn delete(&self) {
        self.end();
        let mut folders = BTreeSet::new();
        for (place, _) in self.chosen() {
            let _ = std::fs::remove_file(&place);
            let above = place.ancestors().skip(1);
            folders.extend(above.take_while(|p| p.starts_with(&self.root)).map(Path::to_path_buf));
        }
        if self.single {
            return;
        }
        folders.insert(self.root.clone());
        for folder in folders.iter().rev() {
            let _ = std::fs::remove_dir(folder);
        }
    }
}

#[cfg(windows)]
fn sparse(file: &File) {
    use std::os::windows::io::AsRawHandle;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
    let mut returned = 0;
    // SAFETY: the handle is open as long as the call, which takes and gives no data.
    unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            null(),
            0,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        );
    }
}

#[cfg(not(windows))]
fn sparse(_: &File) {}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, at)
}
#[cfg(windows)]
fn write_at(file: &File, buf: &[u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_write(file, buf, at)
}
#[cfg(not(windows))]
fn read_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, at)
}
#[cfg(not(windows))]
fn write_at(file: &File, buf: &[u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::write_at(file, buf, at)
}

pub struct Storage(Arc<Files>);

impl TorrentStorage for Storage {
    fn init(&mut self, _: &ManagedTorrentShared, metadata: &TorrentMetadata) -> anyhow::Result<()> {
        anyhow::ensure!(
            metadata.file_infos.len() == self.0.slots.len(),
            "the files belong to another torrent"
        );
        Ok(())
    }

    fn pread_exact(&self, file: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        let mut read = 0;
        self.0.with(file, false, |f| {
            while read < buf.len() {
                match read_at(f, &mut buf[read..], offset + read as u64) {
                    Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                    Ok(n) => read += n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        })
    }

    fn pwrite_all(&self, file: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        self.0.with(file, true, |f| {
            let mut written = 0;
            while written < buf.len() {
                match write_at(f, &buf[written..], offset + written as u64) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(n) => written += n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
            faults::wrote(f, offset, buf.len());
            Ok(())
        })
    }

    fn ensure_file_length(&self, file: usize, length: u64) -> anyhow::Result<()> {
        if self.0.finished {
            return Ok(());
        }
        self.0.with(file, true, |f| match f.metadata()?.len() == length {
            true => Ok(()),
            false => f.set_len(length),
        })
    }

    fn on_piece_completed(&self, piece: librqbit_core::lengths::ValidPieceIndex) -> anyhow::Result<()> {
        let piece = piece.get() as usize;
        let mut one = vec![0; piece / 8 + 1];
        one[piece / 8] = 0x80 >> (piece % 8);
        self.0.add_pieces(&one);
        Ok(())
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Storage(self.0.clone())))
    }

    fn remove_file(&self, _: usize, _: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn remove_directory_if_empty(&self, _: &Path) -> anyhow::Result<()> {
        Ok(())
    }
}

/// Creates `Storage` objects for librqbit.
#[derive(Clone)]
pub struct Factory(pub Arc<Files>);

impl StorageFactory for Factory {
    type Storage = Storage;

    fn create(&self, _: &ManagedTorrentShared, _: &TorrentMetadata) -> anyhow::Result<Storage> {
        Ok(Storage(self.0.clone()))
    }

    fn is_type_id(&self, id: TypeId) -> bool {
        id == TypeId::of::<Self>() || id == TypeId::of::<FilesystemStorageFactory>()
    }

    fn clone_box(&self) -> librqbit::storage::BoxStorageFactory {
        self.clone().boxed()
    }
}
