//! Queues, schedule, rules for sites, proxy and statistics.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The queue of downloads for which none was chosen.
pub const MAIN: u32 = 0;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub id: u32,
    /// Empty for the main queue
    pub name: String,
    /// Downloads at the same time; 0 applies only the limit for all queues.
    pub max_active: u32,
    /// Stopped by the user until it is started again.
    pub stopped: bool,
}

/// Something that happens on certain days during a time of the day.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub on: bool,
    /// Monday first
    pub days: [bool; 7],
    /// Minutes since midnight. If `to` is not after `from`, the time ends on the following day.
    pub from: u16,
    pub to: u16,
    pub does: Does,
}

pub const DAY: u16 = 24 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Does {
    /// The queue only runs during these times.
    Run(u32),
    /// Bytes per second for all downloads instead of `Settings::rate_limit`; 0 is unlimited.
    Limit(u32),
}

impl Rule {
    /// `day` starts with 0 for Monday.
    pub fn applies(&self, day: usize, minute: u16) -> bool {
        let on = |day: usize| self.days[day % 7];
        let through_midnight = self.to <= self.from;
        self.on
            && match minute {
                m if through_midnight => (m >= self.from && on(day)) || (m < self.to && on(day + 6)),
                m => (self.from..self.to).contains(&m) && on(day),
            }
    }
}

/// What happens when a download, or all of them, are completed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Then {
    #[default]
    Nothing,
    /// Opens the file. Only for a single download.
    Open,
    Sleep,
    Hibernate,
    ShutDown,
}

impl Then {
    pub fn is_for_computer(self) -> bool {
        matches!(self, Then::Sleep | Then::Hibernate | Then::ShutDown)
    }
}

/// The computer is about to be switched off. `Request::Stay` prevents it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ending {
    pub what: Then,
    pub at: i64,
}

/// Settings for downloads from a site and its subdomains. Unset values are those of all downloads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Site {
    pub site: String,
    pub dir: Option<PathBuf>,
    pub queue: Option<u32>,
    pub connections: u32,
    pub rate_limit: u32,
    pub user_agent: Option<String>,
}

impl Site {
    pub fn covers(&self, host: &str) -> bool {
        let site = self.site.trim().trim_start_matches("www.");
        let host = host.trim_start_matches("www.");
        !site.is_empty()
            && (host.eq_ignore_ascii_case(site)
                || host.len() > site.len()
                    && host.is_char_boundary(host.len() - site.len())
                    && host[host.len() - site.len()..].eq_ignore_ascii_case(site)
                    && host[..host.len() - site.len()].ends_with('.'))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyUse {
    #[default]
    System,
    None,
    Http,
    Socks,
}

/// The speed of a download since its start, in this session of the daemon.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Speeds {
    /// Seconds between two values
    pub every: u32,
    /// Bytes per second
    pub values: Vec<u32>,
    pub average: u64,
    pub peak: u64,
}

/// What was downloaded from a site on a day.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Traffic {
    /// Days since 1970-01-01, in local time
    pub day: i32,
    pub site: String,
    /// Lowercase, empty if there is none
    pub extension: String,
    pub bytes: u64,
    pub files: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_days() {
        let mut rule = Rule {
            on: true,
            days: [true, false, false, false, false, false, false],
            from: 9 * 60,
            to: 17 * 60,
            does: Does::Run(MAIN),
        };
        assert!(rule.applies(0, 9 * 60) && rule.applies(0, 17 * 60 - 1));
        assert!(!rule.applies(0, 17 * 60) && !rule.applies(1, 10 * 60));
        (rule.from, rule.to) = (22 * 60, 6 * 60);
        assert!(rule.applies(0, 23 * 60), "Monday evening");
        assert!(rule.applies(1, 5 * 60), "and the night to Tuesday");
        assert!(!rule.applies(0, 5 * 60), "not the night before");
        (rule.from, rule.to) = (0, 0);
        assert!(
            rule.applies(0, 0) && rule.applies(0, DAY - 1) && !rule.applies(1, 0),
            "a whole day"
        );
        rule.on = false;
        assert!(!rule.applies(0, 0));
    }

    #[test]
    fn the_hosts_of_a_site() {
        let site = Site {
            site: "example.com".into(),
            ..Default::default()
        };
        for host in ["example.com", "www.example.com", "cdn.Example.com"] {
            assert!(site.covers(host), "{host}");
        }
        for host in ["badexample.com", "example.com.org", "com", ""] {
            assert!(!site.covers(host), "{host}");
        }
        assert!(!Site::default().covers("example.com"));
    }
}
