mod ls;
mod queue;
mod spawn;

use super::{plist, warm};
use ccm_core::persist::{tmp_path, write_via};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) use queue::wait_exit;
pub(super) use spawn::{detached, interactive};
pub(super) const FAILURE: &str = "update-failure.json";

struct Apply<'a> {
    pid: i32,
    dest: &'a Path,
    config: &'a Path,
    relaunch: Option<&'a [String]>,
}

impl<'a> Apply<'a> {
    fn parse(args: &'a [String]) -> Option<Self> {
        let [wait, pid, dest_flag, dest, config_flag, config, tail @ ..] = args else { return None };
        if wait != "--wait" || dest_flag != "--dest" || config_flag != "--config-dir" || dest.is_empty() || config.is_empty() {
            return None;
        }
        let pid = pid.parse::<i32>().ok().filter(|pid| *pid > 0)?;
        let relaunch = match tail {
            [] => None,
            [flag] if flag == "--relaunch" => Some(&tail[1..]),
            [flag, separator, rest @ ..] if flag == "--relaunch" && separator == "--" => Some(rest),
            _ => return None,
        };
        Some(Self { pid, dest: Path::new(dest), config: Path::new(config), relaunch })
    }

    fn run(
        &self,
        wait: impl FnOnce(i32, Duration) -> io::Result<()>,
        open: impl FnOnce(&Path, &[String]) -> io::Result<()>,
        register: impl FnOnce(&Path) -> i32,
    ) -> io::Result<()> {
        let start = Instant::now();
        let mut timing = json!({"previous_pid": self.pid});
        let failure = self.config.join(FAILURE);
        if self.relaunch.is_some() {
            let _ = fs::remove_file(&failure);
        }
        let result = self.launch(start, &mut timing, wait, open, register);
        fs::create_dir_all(self.config)?;
        if let Err(err) = &result {
            timing["reason"] = json!(err.to_string());
            save(&failure, &timing)?;
        }
        timing["total_us"] = json!(start.elapsed().as_micros());
        save(&self.config.join("update-timing.json"), &timing)?;
        let mut log = OpenOptions::new().create(true).append(true).open(self.config.join("update.log"))?;
        writeln!(log, "{timing}")?;
        result
    }

    fn target(&self, timing: &mut Value) -> io::Result<PathBuf> {
        let target = plist::read(self.dest)?;
        let id = target.identity;
        timing["target"] = json!({"version": id.version, "build": id.build, "commit": id.commit});
        Ok(target.executable)
    }

    fn launch(
        &self,
        start: Instant,
        timing: &mut Value,
        wait: impl FnOnce(i32, Duration) -> io::Result<()>,
        open: impl FnOnce(&Path, &[String]) -> io::Result<()>,
        register: impl FnOnce(&Path) -> i32,
    ) -> io::Result<()> {
        warm::spawn_page_cache_warm(self.target(timing)?, self.config.to_owned());
        timing["warm_us"] = json!(start.elapsed().as_micros());
        wait(self.pid, Duration::from_secs(30)).map_err(|e| io::Error::other(format!("Waiting for the previous app to exit: {e}")))?;
        timing["exit_us"] = json!(start.elapsed().as_micros());
        let Some(args) = self.relaunch else { return Ok(()) };
        // Another install can replace the warmed bundle while the previous process exits.
        let executable = self.target(timing)?;
        let (read, write) = io::pipe()?;
        let child = detached(&executable, args, Some(write.as_raw_fd()));
        drop(write);
        timing["spawn_us"] = json!(start.elapsed().as_micros());
        let pid = match child {
            Ok(pid) => pid,
            Err(err) => {
                timing["spawn_error"] = json!(err.to_string());
                let result = open(self.dest, args);
                timing["open_us"] = json!(start.elapsed().as_micros());
                return result;
            }
        };
        timing["pid"] = json!(pid);
        queue::watch(pid, read, Duration::from_secs(5), |name| timing[name] = json!(start.elapsed().as_micros()))
            .map_err(|e| io::Error::other(format!("Restart failed before the first frame: {e}")))?;
        timing["registration_status"] = json!(register(self.dest));
        timing["registered_us"] = json!(start.elapsed().as_micros());
        Ok(())
    }
}

fn save(path: &Path, value: &Value) -> io::Result<()> {
    write_via(&tmp_path(path, std::process::id()), path, &serde_json::to_vec(value)?)
}

pub(super) fn apply(args: &[String]) -> io::Result<()> {
    let apply = Apply::parse(args).ok_or_else(|| {
        io::Error::other("Expected --apply-update --wait <pid> --dest <bundle> --config-dir <dir> [--relaunch [-- <args...>]]")
    })?;
    interactive(true);
    apply.run(wait_exit, ls::open, ls::register)
}

#[cfg(test)]
mod tests;
