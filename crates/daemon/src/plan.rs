//! Local time, traffic counting and switching off the computer.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use jiff::ZonedDateTime;
use qldm_ipc::Settings;
use qldm_ipc::plan::{Does, Speeds, Then, Traffic};

/// How long the user can prevent that the computer is switched off.
pub const NOTICE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug)]
pub struct Clock {
    /// 0 is Monday
    weekday: usize,
    minute: u16,
    /// Days since 1970-01-01
    pub day: i32,
}

impl Clock {
    pub fn now() -> Clock {
        let now = ZonedDateTime::now();
        let day = now.date().since(jiff::civil::date(1970, 1, 1));
        Clock {
            weekday: now.weekday().to_monday_zero_offset() as usize,
            minute: now.hour() as u16 * 60 + now.minute() as u16,
            day: day.map_or(0, |d| d.get_days()),
        }
    }

    pub fn is_open(&self, queue: u32, settings: &Settings) -> bool {
        let line = settings.queue(queue);
        let mut times = settings
            .schedule
            .iter()
            .filter(|r| r.on && r.does == Does::Run(line.id))
            .peekable();
        !line.stopped && (times.peek().is_none() || times.any(|r| r.applies(self.weekday, self.minute)))
    }

    /// The speed limit for all downloads at this time.
    pub fn limit(&self, settings: &Settings) -> u32 {
        let now = settings
            .schedule
            .iter()
            .filter(|r| r.applies(self.weekday, self.minute));
        let mut limits = now.filter_map(|r| match r.does {
            Does::Limit(limit) => Some(limit),
            Does::Run(_) => None,
        });
        limits.next_back().unwrap_or(settings.rate_limit)
    }
}

/// Downloaded amounts that are not in the database yet.
#[derive(Default)]
pub struct Counted {
    all: HashMap<(i32, String, String), (u64, u32)>,
    since: Option<Instant>,
}

impl Counted {
    pub fn add(&mut self, day: i32, site: &str, extension: &str, bytes: u64, files: u32) {
        if bytes == 0 && files == 0 {
            return;
        }
        let entry = self.all.entry((day, site.into(), extension.into())).or_default();
        entry.0 += bytes;
        entry.1 += files;
        self.since.get_or_insert_with(Instant::now);
    }

    pub fn is_due(&self) -> bool {
        self.since.is_some_and(|s| s.elapsed() > Duration::from_secs(30))
    }

    pub fn take(&mut self) -> Vec<Traffic> {
        self.since = None;
        let all = std::mem::take(&mut self.all).into_iter();
        all.map(|((day, site, extension), (bytes, files))| Traffic {
            day,
            site,
            extension,
            bytes,
            files,
        })
        .collect()
    }
}

/// Records the speed of a download. The interval doubles when there are too many values.
#[derive(Default)]
pub struct Pulse {
    every: u32,
    values: Vec<u32>,
    peak: u64,
    bytes: u64,
    active: Duration,
    looked: Option<Instant>,
    noted: Option<Instant>,
}

const MOST_VALUES: usize = 600;

impl Pulse {
    pub fn begin(&mut self) {
        (self.looked, self.noted) = (Some(Instant::now()), Some(Instant::now()));
    }

    /// `bytes` were downloaded since the last call.
    pub fn note(&mut self, speed: u64, bytes: u64) {
        let now = Instant::now();
        self.active += self.looked.replace(now).map_or(Duration::ZERO, |at| now - at);
        self.bytes += bytes;
        self.peak = self.peak.max(speed);
        let every = Duration::from_secs(self.every.max(1).into());
        if self.noted.is_some_and(|at| now - at < every) {
            return;
        }
        self.noted = Some(now);
        self.push(speed);
    }

    fn push(&mut self, speed: u64) {
        self.every = self.every.max(1);
        self.values.push(u32::try_from(speed).unwrap_or(u32::MAX));
        if self.values.len() >= MOST_VALUES {
            let halves = self.values.chunks(2);
            self.values = halves
                .map(|c| (c.iter().map(|v| u64::from(*v)).sum::<u64>() / c.len() as u64) as u32)
                .collect();
            self.every *= 2;
        }
    }

    pub fn show(&self) -> Speeds {
        let average = (self.bytes as f64 / self.active.as_secs_f64().max(0.001)) as u64;
        Speeds {
            every: self.every.max(1),
            values: self.values.clone(),
            average,
            // The measured speed is smoothed, so that a short download can be faster on average.
            peak: self.peak.max(average),
        }
    }
}

/// Switches the computer off, or only says so in a debug build.
pub fn switch_off(what: Then) -> std::io::Result<String> {
    if cfg!(debug_assertions) {
        return Ok(format!("a release build would now: {what:?}"));
    }
    power(what).map(|()| format!("computer: {what:?}"))
}

#[cfg(windows)]
fn power(what: Then) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Power::SetSuspendState;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    match what {
        Then::Nothing | Then::Open => Ok(()),
        Then::Sleep | Then::Hibernate => match unsafe { SetSuspendState(what == Then::Hibernate, false, false) } {
            false => Err(std::io::Error::last_os_error()),
            true => Ok(()),
        },
        // Without /f, so that programs with unsaved documents can prevent it
        Then::ShutDown => {
            let program = std::path::Path::new(&std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into()))
                .join("System32\\shutdown.exe");
            let done = std::process::Command::new(program)
                .args(["/s", "/t", "0"])
                .creation_flags(CREATE_NO_WINDOW)
                .status()?;
            done.success()
                .then_some(())
                .ok_or_else(|| std::io::Error::other(done.to_string()))
        }
    }
}

/// macOS chooses itself between sleep and hibernation. It shuts down as from its menu, so other programs can save.
#[cfg(target_os = "macos")]
fn power(what: Then) -> std::io::Result<()> {
    let mut command = match what {
        Then::Nothing | Then::Open => return Ok(()),
        Then::Sleep | Then::Hibernate => {
            let mut command = std::process::Command::new("/usr/bin/pmset");
            command.arg("sleepnow");
            command
        }
        Then::ShutDown => {
            let mut command = std::process::Command::new("/usr/bin/osascript");
            command.args(["-e", "tell application \"System Events\" to shut down"]);
            command
        }
    };
    let done = command.status()?;
    done.success()
        .then_some(())
        .ok_or_else(|| std::io::Error::other(done.to_string()))
}

/// Apps cannot switch the device off.
#[cfg(target_os = "android")]
fn power(_: Then) -> std::io::Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn power(what: Then) -> std::io::Result<()> {
    let word = match what {
        Then::Nothing | Then::Open => return Ok(()),
        Then::Sleep => "suspend",
        Then::Hibernate => "hibernate",
        Then::ShutDown => "poweroff",
    };
    let done = std::process::Command::new("systemctl").arg(word).status()?;
    done.success()
        .then_some(())
        .ok_or_else(|| std::io::Error::other(done.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use qldm_ipc::plan::{Line, MAIN, Rule};

    fn rule(does: Does, from: u16, to: u16) -> Rule {
        let (on, days) = (true, [true; 7]);
        Rule {
            on,
            days,
            from,
            to,
            does,
        }
    }

    #[test]
    fn a_queue_runs_at_its_times() {
        let night = Line {
            id: 1,
            name: "Night".into(),
            ..Default::default()
        };
        let mut settings = Settings {
            queues: vec![night],
            schedule: vec![rule(Does::Run(1), 60, 360), rule(Does::Run(1), 1320, 1380)],
            ..Default::default()
        };
        let at = |minute| Clock {
            weekday: 2,
            minute,
            day: 0,
        };
        assert!(at(100).is_open(1, &settings) && at(1330).is_open(1, &settings));
        assert!(!at(700).is_open(1, &settings));
        assert!(at(700).is_open(MAIN, &settings), "no times are set for it");
        assert!(at(700).is_open(9, &settings), "one that is gone is the main queue");
        settings.schedule.iter_mut().for_each(|r| r.on = false);
        assert!(at(700).is_open(1, &settings));
        settings.queues[0].stopped = true;
        assert!(!at(700).is_open(1, &settings));
    }

    #[test]
    fn the_limit_of_the_time() {
        let settings = Settings {
            rate_limit: 5,
            schedule: vec![rule(Does::Limit(100), 480, 1020), rule(Does::Limit(0), 600, 660)],
            ..Default::default()
        };
        let at = |minute| Clock {
            weekday: 0,
            minute,
            day: 0,
        };
        assert_eq!([400, 500, 610, 700].map(|m| at(m).limit(&settings)), [5, 100, 0, 100]);
    }

    #[test]
    fn long_downloads_keep_a_limited_number_of_values() {
        let mut pulse = Pulse::default();
        for second in 0..5000 {
            if second % u64::from(pulse.every.max(1)) == 0 {
                pulse.push(second);
            }
        }
        let shown = pulse.show();
        assert!(shown.values.len() < MOST_VALUES && shown.every == 16, "{}", shown.every);
        assert!(shown.values.is_sorted());
    }
}
