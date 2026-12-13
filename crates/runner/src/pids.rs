//! Records of the process groups the runner started, so a runner that dies without cleaning up does not leave agents
//! running.
//!
//! While an agent runs, a file named after its process group is kept in `<work folder>/.pids`. A runner that stops
//! normally, or is told to (SIGINT, SIGTERM, SIGHUP, SIGQUIT), kills its agents and removes the files. A runner that
//! is killed (SIGKILL) or crashes leaves its agents and its files behind; the next runner to start in the same work
//! folder kills those groups ([`sweep`]) and removes the files. Until then the agents keep running: a runner that
//! cannot clean up cannot stop them.
//!
//! A group is only killed when it still looks like the one that was recorded: on Linux its leader exists, started at
//! the recorded time (a record without one is never acted on), leads its own group and runs the agent CLI: its
//! executable is the CLI's, or its name is (`argv[0]`), or it runs the CLI as a script. Where that cannot be checked
//! nothing is killed, and the files are just removed.
//!
//! The folder may hold anything an agent put there, so only small regular files are read; a FIFO, a link, a big or a
//! broken file is removed unread.

use std::fmt;
#[cfg(not(unix))]
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// The folder in the work folder that holds the records.
const FOLDER: &str = ".pids";

/// A record is four numbers; a file longer than this is not one.
const MAX_RECORD_BYTES: u64 = 256;

/// A record kept while a process group runs; removed when dropped.
#[derive(Debug)]
pub struct PidFile {
    path: PathBuf,
}

impl PidFile {
    /// Records the group led by `pgid`, started by this runner.
    pub fn create(work_dir: &Path, pgid: u32) -> io::Result<Self> {
        write_record(work_dir, pgid, std::process::id()).map(|path| Self { path })
    }
}

impl Drop for PidFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Writes the record of the group led by `pgid`, started by the runner with process id `owner`, and returns its path.
/// The record stays until a [`sweep`] or the owner's [`PidFile`] removes it.
pub fn write_record(work_dir: &Path, pgid: u32, owner: u32) -> io::Result<PathBuf> {
    let folder = work_dir.join(FOLDER);

    std::fs::create_dir_all(&folder)?;

    let record = Record {
        pgid,
        start: platform::start_time(pgid),
        owner,
        owner_start: platform::start_time(owner),
    };
    let path = folder.join(format!("{owner}-{pgid}"));

    std::fs::write(&path, record.to_string())?;

    Ok(path)
}

/// What a record file says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Record {
    pgid: u32,
    /// When the group's leader started, in the platform's unit; 0 when unknown.
    start: u64,
    /// The runner that made the record, and when it started.
    owner: u32,
    owner_start: u64,
}

impl fmt::Display for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{} {} {} {}", self.pgid, self.start, self.owner, self.owner_start)
    }
}

impl Record {
    fn parse(text: &str) -> Option<Self> {
        let mut numbers = text.split_whitespace();
        let mut next = || numbers.next()?.parse::<u64>().ok();

        let record = Self {
            pgid: u32::try_from(next()?).ok()?,
            start: next()?,
            owner: u32::try_from(next()?).ok()?,
            owner_start: next()?,
        };

        numbers.next().is_none().then_some(record)
    }
}

/// What the record file at `path` says, if it is a small regular file that says it. Nothing else is opened: opening a
/// FIFO would wait for a writer.
#[cfg(unix)]
fn read_record(path: &Path) -> Option<Record> {
    use std::os::unix::fs::OpenOptionsExt;

    // Opened non-blocking and judged through the open file, not the path: a file swapped for a FIFO between the
    // check and the open would otherwise block the open waiting for a writer. Reading a regular file is unaffected
    // by O_NONBLOCK, and a FIFO opened so returns at once and fails the check below.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NONBLOCK)
        .open(path)
        .ok()?;

    let metadata = file.metadata().ok()?;

    if !metadata.is_file() || metadata.len() > MAX_RECORD_BYTES {
        return None;
    }

    let mut text = String::new();

    file.take(MAX_RECORD_BYTES).read_to_string(&mut text).ok()?;

    Record::parse(&text)
}

/// What the record file at `path` says, if it is a small regular file that says it. Nothing else is opened: opening a
/// FIFO would wait for a writer.
#[cfg(not(unix))]
fn read_record(path: &Path) -> Option<Record> {
    let metadata = path.symlink_metadata().ok()?;

    if !metadata.is_file() || metadata.len() > MAX_RECORD_BYTES {
        return None;
    }

    let mut text = String::new();

    File::open(path)
        .ok()?
        .take(MAX_RECORD_BYTES)
        .read_to_string(&mut text)
        .ok()?;

    Record::parse(&text)
}

/// Kills the process groups that runners which are gone left in `work_dir`, and removes their records. `claude` is the
/// agent CLI, which the leader of a group must be running. Returns how many groups were killed.
///
/// A record of a runner that is still running is left alone, so two runners may share a work folder.
pub fn sweep(work_dir: &Path, claude: &Path) -> usize {
    sweep_agents(work_dir, &[claude])
}

pub(crate) fn sweep_agents(work_dir: &Path, agents: &[&Path]) -> usize {
    let Ok(entries) = std::fs::read_dir(work_dir.join(FOLDER)) else {
        return 0;
    };

    let mut killed = 0;

    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let record = read_record(&path);

        let Some(record) = record else {
            let _ = std::fs::remove_file(&path);

            continue;
        };

        if platform::is_running(record.owner, record.owner_start) {
            continue;
        }

        if agents
            .iter()
            .any(|agent| platform::kill_if_still_the_agent(record.pgid, record.start, agent))
        {
            eprintln!(
                "harness-useful-runner: stopped the agent process group {} that an earlier runner left running",
                record.pgid
            );

            killed += 1;
        }

        let _ = std::fs::remove_file(&path);
    }

    killed
}

#[cfg(unix)]
mod platform {
    use std::ffi::OsString;
    use std::fs::File;
    use std::io::Read;
    use std::os::unix::ffi::OsStringExt;
    use std::path::{Path, PathBuf};

    use nix::sys::signal::{Signal, kill, killpg};
    use nix::unistd::Pid;

    /// Enough of a command line to tell what runs.
    const MAX_CMDLINE_BYTES: u64 = 4096;

    fn pid_of(id: u32) -> Option<Pid> {
        i32::try_from(id).ok().map(Pid::from_raw)
    }

    /// True when a process with this id exists. A process this user may not signal exists too.
    fn exists(id: u32) -> bool {
        let Some(pid) = pid_of(id) else {
            return false;
        };

        !matches!(kill(pid, None), Err(nix::errno::Errno::ESRCH))
    }

    /// When the process started, in clock ticks since boot; 0 where that is not known.
    pub fn start_time(id: u32) -> u64 {
        stat(id).map_or(0, |stat| stat.start)
    }

    /// True when the process exists and, where its start time is known, is the one that was recorded.
    pub fn is_running(id: u32, recorded_start: u64) -> bool {
        if !exists(id) {
            return false;
        }

        match (recorded_start, stat(id)) {
            (0, _) | (_, None) => true,
            (recorded, Some(stat)) => stat.start == recorded,
        }
    }

    /// Kills the group when its leader is still the recorded process, leading its own group and running the agent.
    /// Without /proc, or without the leader's recorded start time, nothing can be told for sure, so nothing is killed.
    pub fn kill_if_still_the_agent(pgid: u32, recorded_start: u64, claude: &Path) -> bool {
        if recorded_start == 0 {
            return false;
        }

        let Some(stat) = stat(pgid) else {
            return false;
        };

        if stat.zombie || stat.group != pgid || stat.start != recorded_start || !runs(pgid, claude) {
            return false;
        }

        let Some(pid) = pid_of(pgid) else {
            return false;
        };

        killpg(pid, Signal::SIGKILL).is_ok()
    }

    /// True when the process runs `claude`: it is that executable, is called that, or runs it as a script. Names are
    /// compared whole, never searched for in the command line.
    fn runs(id: u32, claude: &Path) -> bool {
        let Some(name) = claude.file_name() else {
            return false;
        };

        let wanted = resolve(claude);
        let args = cmdline(id).unwrap_or_default();

        let is_the_executable = wanted.is_some() && std::fs::canonicalize(format!("/proc/{id}/exe")).ok() == wanted;
        let is_called_so = args
            .first()
            .and_then(|first| Path::new(first).file_name())
            .is_some_and(|called| called == name);
        let runs_it_as_a_script = wanted.is_some()
            && args
                .get(1)
                .is_some_and(|script| std::fs::canonicalize(script).ok() == wanted);

        is_the_executable || is_called_so || runs_it_as_a_script
    }

    /// The canonical path of `claude`, looked for in `PATH` when it is a bare name.
    fn resolve(claude: &Path) -> Option<PathBuf> {
        if claude.parent().is_some_and(|parent| !parent.as_os_str().is_empty()) {
            return std::fs::canonicalize(claude).ok();
        }

        std::env::split_paths(&std::env::var_os("PATH")?).find_map(|folder| {
            std::fs::canonicalize(folder.join(claude))
                .ok()
                .filter(|found| found.is_file())
        })
    }

    struct Stat {
        start: u64,
        group: u32,
        zombie: bool,
    }

    /// What `/proc/<id>/stat` says; None where there is no /proc or no such process.
    fn stat(id: u32) -> Option<Stat> {
        let text = std::fs::read_to_string(format!("/proc/{id}/stat")).ok()?;
        // `pid (name) state ppid pgrp ...`; the name may hold spaces and parentheses, so look after the last one.
        let (_, rest) = text.rsplit_once(')')?;
        let fields: Vec<&str> = rest.split_whitespace().collect();

        Some(Stat {
            zombie: fields.first()?.starts_with('Z'),
            group: fields.get(2)?.parse().ok()?,
            // Field 22 of the stat line, the 20th after the name.
            start: fields.get(19)?.parse().ok()?,
        })
    }

    /// The arguments of the process, the program's name first; None where there is no /proc or no such process.
    fn cmdline(id: u32) -> Option<Vec<OsString>> {
        let mut bytes = Vec::new();

        File::open(format!("/proc/{id}/cmdline"))
            .ok()?
            .take(MAX_CMDLINE_BYTES)
            .read_to_end(&mut bytes)
            .ok()?;

        Some(
            bytes
                .split(|byte| *byte == 0)
                .filter(|arg| !arg.is_empty())
                .map(|arg| OsString::from_vec(arg.to_vec()))
                .collect(),
        )
    }
}

#[cfg(not(unix))]
mod platform {
    use std::path::Path;

    pub fn start_time(_id: u32) -> u64 {
        0
    }

    /// A Windows process id may be reused at once, so a recorded runner is taken to be gone.
    pub fn is_running(_id: u32, _recorded_start: u64) -> bool {
        false
    }

    pub fn kill_if_still_the_agent(_pgid: u32, _recorded_start: u64, _claude: &Path) -> bool {
        false
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use tempfile::TempDir;

    use super::*;

    /// An id no process has.
    const GONE: u32 = i32::MAX as u32;

    /// A process that leads its own group and runs until killed. Its output goes nowhere: a child that inherits
    /// this test's pipes would be reported by nextest as leaked handles when it outlives the test process.
    fn agent() -> Child {
        Command::new("sleep")
            .arg("100")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap()
    }

    /// True once `child` has been killed, which it is expected to be within a moment.
    fn dies(child: &mut Child) -> bool {
        let started = Instant::now();

        while started.elapsed() < Duration::from_secs(5) {
            if child.try_wait().unwrap().is_some() {
                return true;
            }

            std::thread::sleep(Duration::from_millis(20));
        }

        false
    }

    /// The program `child` runs, as the agent CLI the sweep is told to look for.
    fn executable_of(child: &Child) -> PathBuf {
        std::fs::canonicalize(format!("/proc/{}/exe", child.id())).unwrap()
    }

    fn records(work: &Path) -> usize {
        std::fs::read_dir(work.join(FOLDER)).map_or(0, Iterator::count)
    }

    #[test]
    fn a_group_left_by_a_runner_that_is_gone_is_killed_and_its_record_removed() {
        let work = TempDir::new().unwrap();
        let mut child = agent();

        write_record(work.path(), child.id(), GONE).unwrap();

        assert_eq!(sweep(work.path(), &executable_of(&child)), 1);
        assert!(dies(&mut child), "the group is still running");
        assert_eq!(records(work.path()), 0);
    }

    #[test]
    fn a_group_of_a_runner_that_is_still_running_is_left_alone() {
        let work = TempDir::new().unwrap();
        let mut child = agent();

        write_record(work.path(), child.id(), std::process::id()).unwrap();

        assert_eq!(sweep(work.path(), Path::new("sleep")), 0);
        assert!(child.try_wait().unwrap().is_none(), "a live runner's agent was killed");
        assert_eq!(records(work.path()), 1);

        child.kill().unwrap();
    }

    #[test]
    fn a_process_that_does_not_look_like_the_agent_is_not_killed() {
        let work = TempDir::new().unwrap();
        let mut child = agent();

        write_record(work.path(), child.id(), GONE).unwrap();

        // The recorded id now belongs to something else, as when ids are reused.
        assert_eq!(sweep(work.path(), Path::new("claude")), 0);
        assert!(child.try_wait().unwrap().is_none(), "an unrelated process was killed");
        assert_eq!(records(work.path()), 0);

        child.kill().unwrap();
    }

    #[test]
    fn a_process_whose_command_line_merely_mentions_the_agent_is_not_killed() {
        let work = TempDir::new().unwrap();
        // `sh -c 'sleep 100' claude-notes`: "claude" is in the command line, but the leader is a shell.
        let mut child = Command::new("sh")
            .args(["-c", "sleep 100", "claude-notes", "claude"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();

        write_record(work.path(), child.id(), GONE).unwrap();

        assert_eq!(sweep(work.path(), Path::new("claude")), 0);
        assert!(
            child.try_wait().unwrap().is_none(),
            "a process that only mentions claude was killed"
        );
        assert_eq!(records(work.path()), 0);

        // Kill the child's group in-process, the way the sweep does, and never our own group.
        let group = nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap());

        if nix::unistd::getpgrp() != group {
            let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
        }

        let _ = child.wait();
    }

    #[test]
    fn a_record_without_a_start_time_is_never_acted_on() {
        let work = TempDir::new().unwrap();
        let mut child = agent();

        // Planted by hand: no start time to check the process against.
        std::fs::create_dir_all(work.path().join(FOLDER)).unwrap();
        std::fs::write(
            work.path().join(FOLDER).join("planted"),
            format!("{} 0 {GONE} 0\n", child.id()),
        )
        .unwrap();

        assert_eq!(sweep(work.path(), &executable_of(&child)), 0);
        assert!(
            child.try_wait().unwrap().is_none(),
            "a record without a start time killed a process"
        );
        assert_eq!(records(work.path()), 0);

        child.kill().unwrap();
    }

    #[test]
    fn a_fifo_in_the_records_folder_does_not_hang_the_sweep_and_is_removed() {
        let work = TempDir::new().unwrap();
        let fifo = work.path().join(FOLDER).join("fifo");

        std::fs::create_dir_all(fifo.parent().unwrap()).unwrap();
        assert!(Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        std::os::unix::fs::symlink("/dev/zero", work.path().join(FOLDER).join("link")).unwrap();
        std::fs::write(work.path().join(FOLDER).join("big"), "1".repeat(10_000)).unwrap();

        let folder = work.path().to_owned();
        let (done, finished) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            let killed = sweep(&folder, Path::new("claude"));
            let _ = done.send(killed);
        });

        let killed = finished
            .recv_timeout(Duration::from_secs(5))
            .expect("the sweep is stuck on a record");

        assert_eq!(killed, 0);
        assert_eq!(records(work.path()), 0);
    }

    #[test]
    fn a_fifo_record_is_refused_without_waiting_for_a_writer() {
        let work = TempDir::new().unwrap();
        let fifo = work.path().join("fifo");

        assert!(Command::new("mkfifo").arg(&fifo).status().unwrap().success());

        // No writer: a blocking open of a FIFO would wait here forever. On a thread, so a regression fails
        // instead of hanging the suite.
        let (done, finished) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            let _ = done.send(read_record(&fifo));
        });

        assert_eq!(finished.recv_timeout(Duration::from_secs(5)), Ok(None));
    }

    #[test]
    fn a_dropped_pid_file_is_removed_and_a_broken_one_is_swept_away() {
        let work = TempDir::new().unwrap();

        drop(PidFile::create(work.path(), 1).unwrap());

        assert_eq!(records(work.path()), 0);

        std::fs::create_dir_all(work.path().join(FOLDER)).unwrap();
        std::fs::write(work.path().join(FOLDER).join("junk"), "not numbers").unwrap();

        assert_eq!(sweep(work.path(), Path::new("claude")), 0);
        assert_eq!(records(work.path()), 0);
    }
}
