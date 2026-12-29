//! Services as runit sees them: definitions, enabled links, status and logs.

use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
};

/// Losing one of these can lock you out or take the network down.
const CRITICAL: [&str; 10] = [
    "agetty-tty1", "dbus", "udevd", "sshd", "NetworkManager", "dhcpcd", "wpa_supplicant", "iwd", "elogind", "seatd",
];

pub fn critical(name: &str) -> bool {
    CRITICAL.contains(&name)
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Disabled,
    Running { pid: u32, seconds: u64 },
    Down { seconds: u64 },
    /// enabled, but runit has not said anything useful yet
    Unknown,
}

#[derive(Clone)]
pub struct Service {
    pub name: String,
    pub state: State,
}

impl Service {
    pub fn enabled(&self) -> bool {
        self.state != State::Disabled
    }
}

/// "run: /var/service/dbus: (pid 12) 34s; run: log: ..." -> state
pub fn parse_status(line: &str) -> State {
    let main = line.split(';').next().unwrap_or("");
    let Some((kind, rest)) = main.split_once(": ") else {
        return State::Unknown;
    };
    let Some((_, detail)) = rest.split_once(": ") else {
        return State::Unknown;
    };
    let seconds = |text: &str| {
        text.split_whitespace().next().and_then(|w| w.split('s').next()?.parse().ok()).unwrap_or(0)
    };
    match kind {
        "run" => match detail.strip_prefix("(pid ").and_then(|d| d.split_once(") ")) {
            Some((pid, time)) => State::Running { pid: pid.parse().unwrap_or(0), seconds: seconds(time) },
            None => State::Unknown,
        },
        "down" => State::Down { seconds: seconds(detail) },
        _ => State::Unknown,
    }
}

pub fn duration(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

/// The last lines of a file, without reading all of it.
fn tail(path: &Path) -> Vec<String> {
    let Ok(mut file) = fs::File::open(path) else {
        return Vec::new();
    };
    let len = file.metadata().map_or(0, |m| m.len());
    let _ = file.seek(SeekFrom::Start(len.saturating_sub(64 * 1024)));
    let mut bytes = Vec::new();
    let _ = file.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).lines().map(str::to_string).collect()
}

#[derive(Clone)]
pub struct Dirs {
    /// where services are defined
    pub sv: PathBuf,
    /// where enabled ones are linked
    pub active: PathBuf,
    /// socklog's directory
    pub socklog: PathBuf,
}

impl Dirs {
    pub fn from_env() -> Dirs {
        let dir = |key: &str, default: &str| std::env::var_os(key).map_or_else(|| default.into(), PathBuf::from);
        Dirs {
            sv: dir("SXU_SV", "/etc/sv"),
            active: dir("SXU_SERVICE", "/var/service"),
            socklog: dir("SXU_SOCKLOG", "/var/log/socklog"),
        }
    }

    pub fn list(&self) -> Vec<Service> {
        let mut names: Vec<String> = [&self.sv, &self.active]
            .iter()
            .filter_map(|d| fs::read_dir(d).ok())
            .flatten()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| !n.starts_with('.'))
            .collect();
        names.sort();
        names.dedup();
        let enabled: Vec<PathBuf> =
            names.iter().map(|n| self.active.join(n)).filter(|p| p.symlink_metadata().is_ok()).collect();
        let status = if enabled.is_empty() {
            String::new()
        } else {
            Command::new("sv")
                .arg("status")
                .args(&enabled)
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default()
        };
        names
            .into_iter()
            .map(|name| {
                let link = self.active.join(&name);
                let state = if link.symlink_metadata().is_err() {
                    State::Disabled
                } else {
                    let needle = format!(": {}: ", link.display());
                    status.lines().find(|l| l.contains(&needle)).map_or(State::Unknown, parse_status)
                };
                Service { name, state }
            })
            .collect()
    }

    pub fn enable(&self, name: &str) -> Result<(), String> {
        let target = self.sv.join(name);
        if !target.is_dir() {
            return Err(format!("{} does not exist", target.display()));
        }
        symlink(target, self.active.join(name)).map_err(|e| format!("enable {name}: {e}"))
    }

    /// Only ever removes a link; a real directory stays.
    pub fn disable(&self, name: &str) -> Result<(), String> {
        let link = self.active.join(name);
        if !link.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
            return Err(format!("{} is not a link, left alone", link.display()));
        }
        fs::remove_file(link).map_err(|e| format!("disable {name}: {e}"))
    }

    pub fn control(&self, action: &str, name: &str) -> Result<(), String> {
        let out = Command::new("sv")
            .arg(action)
            .arg(self.active.join(name))
            .output()
            .map_err(|e| format!("sv: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        Err(text.lines().next().unwrap_or("sv failed").to_string())
    }

    pub fn script(&self, name: &str) -> Vec<String> {
        fs::read_to_string(self.sv.join(name).join("run"))
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// The service's own svlogd directory, else its lines from socklog.
    pub fn log(&self, name: &str) -> Vec<String> {
        let own = fs::read_to_string(self.sv.join(name).join("log/run")).ok().and_then(|script| {
            script
                .lines()
                .filter(|l| l.contains("svlogd"))
                .filter_map(|l| l.split_whitespace().last())
                .find(|dir| dir.starts_with('/'))
                .map(|dir| Path::new(dir).join("current"))
        });
        if let Some(lines) = own.map(|p| tail(&p)).filter(|l| !l.is_empty()) {
            return lines;
        }
        let (a, b) = (format!(" {name}["), format!(" {name}: "));
        let mut lines: Vec<String> = fs::read_dir(&self.socklog)
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path().join("current")))
            .flat_map(|p| tail(&p))
            .filter(|l| l.contains(&a) || l.contains(&b))
            .collect();
        // socklog lines start with a sortable timestamp
        lines.sort();
        lines.dedup();
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status() {
        let up = "run: /var/service/dbus: (pid 12) 3700s; run: log: (pid 3) 9s";
        assert_eq!(parse_status(up), State::Running { pid: 12, seconds: 3700 });
        assert_eq!(parse_status("down: /var/service/x: 5s, normally up"), State::Down { seconds: 5 });
        assert_eq!(parse_status("fail: /var/service/x: unable to change"), State::Unknown);
        assert_eq!(duration(3700), "1h");
    }

    #[test]
    fn links() {
        let root = std::env::temp_dir().join(format!("sxu-test-{}", std::process::id()));
        let dirs = Dirs { sv: root.join("sv"), active: root.join("on"), socklog: root.join("log") };
        fs::create_dir_all(dirs.sv.join("a")).unwrap();
        fs::create_dir_all(dirs.active.join("real")).unwrap();
        dirs.enable("a").unwrap();
        assert!(dirs.disable("a").is_ok());
        assert!(dirs.disable("real").is_err());
        assert!(dirs.enable("missing").is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
