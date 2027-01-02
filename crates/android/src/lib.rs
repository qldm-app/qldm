//! Functions that the Android app calls. Requests and answers are those of docs/PROTOCOL.md, without their frames.
#![cfg(target_os = "android")]

use std::io;
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use jni::EnvUnowned;
use jni::errors::{Error, LogErrorAndDefault, ThrowRuntimeExAndDefault};
use jni::objects::{JByteArray, JClass, JObject, JString};
use qldm_daemon::program::Running;
use qldm_engine::Route;
use qldm_ipc::video::is_page;
use qrcodegen::{QrCode, QrCodeEcc};
use rqrr::PreparedImage;
use sockets::android::{Network, connect_over_mobile, resolve_over_mobile, set_networks};

static RUNNING: OnceLock<Running> = OnceLock::new();

/// Loads parts for other devices over mobile data, while Wi-Fi connects this device to them.
#[derive(Debug)]
struct Mobile;

impl Route for Mobile {
    fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        resolve_over_mobile(host, port)
    }

    fn connect(&self, to: SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
        connect_over_mobile(to, timeout)
    }
}

/// Opens the list in `data` and begins to work on it. `programs` is the folder for the libraries of the app.
/// Returns what went wrong, or an empty text.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_qldm_Core_start<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    context: JObject<'a>,
    data: JString<'a>,
    downloads: JString<'a>,
    programs: JString<'a>,
) -> JString<'a> {
    let started = env.with_env(|env| -> Result<_, Error> {
        rustls_platform_verifier::android::init_with_env(env, context)?;
        let data = PathBuf::from(data.try_to_string(env)?);
        let downloads = downloads.try_to_string(env)?;
        let programs = programs.try_to_string(env)?;
        let mut problem = String::new();
        if RUNNING.get().is_none() {
            // SAFETY: the app calls this once, before this library starts threads that read the environment.
            unsafe {
                std::env::set_var("QLDM_DATA", &data);
                std::env::set_var("QLDM_DOWNLOADS", downloads);
                std::env::set_var("QLDM_COMPONENTS", programs);
                std::env::set_var("TMPDIR", &data);
            }
            match Running::start(&data) {
                Ok(running) => {
                    running.offer_mobile(Arc::new(Mobile));
                    drop(RUNNING.set(running));
                }
                Err(e) => problem = e.to_string(),
            }
        }
        env.new_string(problem)
    });
    started.resolve::<ThrowRuntimeExAndDefault>()
}

/// Answers a request. `changes` blocks until something changes, so it needs a thread of its own.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_qldm_Core_call<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    request: JString<'a>,
) -> JString<'a> {
    let answered = env.with_env(|env| -> Result<_, Error> {
        let request = request.try_to_string(env)?;
        let answer = RUNNING.get().map_or_else(String::new, |r| r.call(&request));
        env.new_string(answer)
    });
    answered.resolve::<ThrowRuntimeExAndDefault>()
}

/// Whether the address is that of a page with a video on a known site.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_qldm_Core_isVideoPage<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    url: JString<'a>,
) -> jni::sys::jboolean {
    let known = env.with_env(|env| -> Result<_, Error> { Ok(is_page(&url.try_to_string(env)?)) });
    known.resolve::<ThrowRuntimeExAndDefault>()
}

/// The QR code of a text: a line for each row, with `1` for a dark module. Empty if the text is too long.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_qldm_Core_code<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    text: JString<'a>,
) -> JString<'a> {
    let made = env.with_env(|env| -> Result<_, Error> {
        let code = QrCode::encode_text(&text.try_to_string(env)?, QrCodeEcc::Medium);
        let rows = code.map_or_else(
            |_| Vec::new(),
            |code| {
                let side = code.size();
                let module = |x, y| if code.get_module(x, y) { '1' } else { '0' };
                (0..side)
                    .map(|y| (0..side).map(|x| module(x, y)).collect::<String>())
                    .collect()
            },
        );
        env.new_string(rows.join("\n"))
    });
    made.resolve::<ThrowRuntimeExAndDefault>()
}

/// The text of a QR code in a picture with one byte for the brightness of each pixel, or null if there is none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_qldm_Core_scan<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    picture: JByteArray<'a>,
    width: jni::sys::jint,
) -> JString<'a> {
    let read = env.with_env(|env| -> Result<_, Error> {
        let picture = env.convert_byte_array(picture)?;
        let width = usize::try_from(width).unwrap_or(0).max(1);
        let mut image =
            PreparedImage::prepare_from_greyscale(width, picture.len() / width, |x, y| picture[y * width + x]);
        let text = image.detect_grids().iter().find_map(|code| code.decode().ok());
        text.map_or_else(|| Ok(JString::default()), |(_, text)| env.new_string(text))
    });
    // A picture that cannot be read, for whatever reason, has no code. The next one follows soon.
    read.resolve::<LogErrorAndDefault>()
}

/// Sets the connected networks. Each line has the handle of a network, whether it is a VPN,
/// whether it is the internet over mobile data, and its interface.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_qldm_Core_setNetworks<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    networks: JString<'a>,
) {
    let read = env.with_env(|env| -> Result<_, Error> {
        let networks = networks.try_to_string(env)?;
        let one = |line: &str| {
            let mut parts = line.splitn(4, ' ');
            Some(Network {
                handle: parts.next()?.parse::<i64>().ok()? as u64,
                is_vpn: parts.next()? == "true",
                is_mobile: parts.next()? == "true",
                name: parts.next()?.into(),
            })
        };
        set_networks(networks.lines().filter_map(one).collect());
        Ok(())
    });
    read.resolve::<ThrowRuntimeExAndDefault>();
}

/// Waits for the invitations of known devices, as long as the app is visible.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_qldm_Core_listen<'a>(_: EnvUnowned<'a>, _: JClass<'a>, on: jni::sys::jboolean) {
    if let Some(running) = RUNNING.get() {
        running.listen(on);
    }
}

/// Lets all downloads wait, for example until the device is connected to Wi-Fi.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_qldm_Core_hold<'a>(_: EnvUnowned<'a>, _: JClass<'a>, on: jni::sys::jboolean) {
    if let Some(running) = RUNNING.get() {
        running.hold(on);
    }
}
