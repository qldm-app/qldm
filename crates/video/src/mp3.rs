//! Conversion to MP3. Runs in a separate process.

use std::ffi::OsString;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, ExitCode};

use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{Error, GUID, HRESULT, Interface, PCSTR, PCWSTR, Result, s, w};

const FLAG: &str = "--sound-to-mp3";

const RATE: u32 = 24_000;

pub const MISSING: &str = "the converter is missing; reinstall QLDM";

/// `converter` is a program that calls `main` first.
pub fn command(converter: &Path, from: &Path, to: &Path) -> Command {
    let mut command = Command::new(converter);
    command.arg(FLAG).args([from, to]);
    command
}

pub fn main() -> Option<ExitCode> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let [flag, from, to] = args.as_slice() else { return None };
    if flag != FLAG {
        return None;
    }
    Some(match convert(Path::new(from), Path::new(to)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", said(&e));
            ExitCode::FAILURE
        }
    })
}

fn said(e: &Error) -> String {
    const NOT_FOUND: [HRESULT; 5] = [
        HRESULT(0x8007_007E_u32 as i32),
        HRESULT(0x8007_007F_u32 as i32),
        MF_E_TOPO_CODEC_NOT_FOUND,
        MF_E_INVALIDMEDIATYPE,
        MF_E_UNSUPPORTED_BYTESTREAM_TYPE,
    ];
    if NOT_FOUND.contains(&e.code()) {
        "the required codec is missing in Windows; select M4A or Opus, or install the Media Feature Pack".into()
    } else {
        format!("{} ({:#x})", e.message().trim(), e.code().0)
    }
}

type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type NewType = unsafe extern "system" fn(*mut *mut std::ffi::c_void) -> HRESULT;
type Reader = unsafe extern "system" fn(PCWSTR, *mut std::ffi::c_void, *mut *mut std::ffi::c_void) -> HRESULT;
type Writer = unsafe extern "system" fn(
    PCWSTR,
    *mut std::ffi::c_void,
    *mut std::ffi::c_void,
    *mut *mut std::ffi::c_void,
) -> HRESULT;

unsafe fn find<F: Copy>(library: PCWSTR, name: PCSTR) -> Result<F> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    // SAFETY: only the system's own folder is searched, and the library is never unloaded; the caller vouches for the type.
    unsafe {
        let library = LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let found = GetProcAddress(library, name).ok_or_else(Error::from_thread)?;
        Ok(std::mem::transmute_copy(&found))
    }
}

fn wide(path: &Path) -> Vec<u16> {
    let text = path.to_string_lossy();
    let short = text.strip_prefix(r"\\?\").filter(|p| !p.starts_with("UNC"));
    let path = short.map_or(path.as_os_str(), |p| p.as_ref());
    path.encode_wide().chain([0]).collect()
}

pub fn convert(from: &Path, to: &Path) -> Result<()> {
    let (from, to) = (wide(from), wide(to));
    // SAFETY: the types are those of the documentation; every interface is owned by exactly one variable; the texts are
    // zero-terminated and outlive the calls.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let startup: Startup = find(w!("mfplat.dll"), s!("MFStartup"))?;
        let new_type: NewType = find(w!("mfplat.dll"), s!("MFCreateMediaType"))?;
        let reader: Reader = find(w!("mfreadwrite.dll"), s!("MFCreateSourceReaderFromURL"))?;
        let writer: Writer = find(w!("mfreadwrite.dll"), s!("MFCreateSinkWriterFromURL"))?;
        startup(MF_VERSION, 0).ok()?;
        let sound = |subtype: &GUID| -> Result<IMFMediaType> {
            let mut raw = std::ptr::null_mut();
            new_type(&mut raw).ok()?;
            let new = IMFMediaType::from_raw(raw);
            new.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            new.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            Ok(new)
        };

        let mut raw = std::ptr::null_mut();
        reader(PCWSTR(from.as_ptr()), std::ptr::null_mut(), &mut raw).ok()?;
        let reader = IMFSourceReader::from_raw(raw);
        const SOUND: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        reader.SetCurrentMediaType(SOUND, None, &sound(&MFAudioFormat_PCM)?)?;
        let next = || -> Result<(u32, Option<IMFSample>)> {
            let (mut flags, mut sample) = (0, None);
            reader.ReadSample(SOUND, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            Ok((flags, sample))
        };
        let is = |flags: u32, flag: MF_SOURCE_READER_FLAG| flags & flag.0 as u32 != 0;
        let mut now = next()?;
        let plain = reader.GetCurrentMediaType(SOUND)?;
        let rate = plain.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
        let rate = if rate.is_multiple_of(11025) { 44100 } else { 48000 };
        let mp3 = sound(&MFAudioFormat_MP3)?;
        mp3.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
        mp3.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        mp3.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE)?;
        let mut raw = std::ptr::null_mut();
        writer(
            PCWSTR(to.as_ptr()),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut raw,
        )
        .ok()?;
        let writer = IMFSinkWriter::from_raw(raw);
        let stream = writer.AddStream(&mp3)?;
        writer.SetInputMediaType(stream, &plain, None)?;
        writer.BeginWriting()?;
        loop {
            let (flags, sample) = now;
            if let Some(sample) = sample {
                writer.WriteSample(stream, &sample)?;
            }
            if is(flags, MF_SOURCE_READERF_ENDOFSTREAM) {
                break;
            }
            now = next()?;
            if is(now.0, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
                writer.SetInputMediaType(stream, &reader.GetCurrentMediaType(SOUND)?, None)?;
            }
        }
        writer.Finalize()
    }
}
