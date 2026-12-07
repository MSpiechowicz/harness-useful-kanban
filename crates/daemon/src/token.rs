//! The secret that lets a request into the API.
//!
//! It is 32 random bytes as 64 hex characters, made once and kept in `<data dir>/token` (0600 on Unix), so the board
//! stays signed in across restarts. `HARNESS_KANBAN_TOKEN` replaces it without touching the file.

use std::fmt::Write as _;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The token file's name inside the data dir.
pub const FILE_NAME: &str = "token";

/// A token made by this module is this many hex characters.
const HEX_LEN: usize = 64;

/// The shortest and longest token the environment may set.
const OVERRIDE_LEN: std::ops::RangeInclusive<usize> = 32..=256;

/// How often to look again at a token file another process is still writing, and how long to wait between looks.
const READ_ATTEMPTS: u32 = 40;
const READ_WAIT: Duration = Duration::from_millis(25);

/// Why there is no usable token.
#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("cannot make a random token: {0}")]
    Random(getrandom::Error),

    #[error("cannot use the token file {}: {source}", path.display())]
    Io { path: PathBuf, source: std::io::Error },

    #[error("the token file {} {problem}; fix it with `chmod 600` (and `chown` to your user), or delete it to make a new token", path.display())]
    Unsafe { path: PathBuf, problem: &'static str },

    #[error("the token file {} does not hold a 64-character hex token; delete it to make a new one", path.display())]
    Invalid { path: PathBuf },

    #[error("HARNESS_KANBAN_TOKEN must be 32 to 256 characters of letters, digits, `-`, `_`, `.` or `~`")]
    InvalidOverride,
}

/// The token to use: the environment's when it is set, else the one in the data dir (made when missing).
pub fn resolve(dir: &Path, from_env: Option<&str>) -> Result<String, TokenError> {
    match from_env {
        Some(value) => checked_override(value),
        None => load_or_create(dir),
    }
}

/// True when `candidate` is `token`. The time it takes does not depend on where they first differ.
pub fn matches(candidate: &str, token: &str) -> bool {
    let (candidate, token) = (candidate.as_bytes(), token.as_bytes());

    // The length of the token is not a secret.
    if candidate.len() != token.len() {
        return false;
    }

    let difference = candidate
        .iter()
        .zip(token)
        .fold(0u8, |difference, (a, b)| difference | (a ^ b));

    std::hint::black_box(difference) == 0
}

fn checked_override(value: &str) -> Result<String, TokenError> {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');

    if OVERRIDE_LEN.contains(&value.len()) && value.bytes().all(allowed) {
        Ok(value.to_owned())
    } else {
        Err(TokenError::InvalidOverride)
    }
}

/// Reads `<dir>/token`, or writes a new one when there is none. Two daemons starting together end up with the same
/// token: the file is created new, and the one that loses the race reads what the winner wrote.
fn load_or_create(dir: &Path) -> Result<String, TokenError> {
    let path = dir.join(FILE_NAME);
    let io_error = |source| TokenError::Io {
        path: path.clone(),
        source,
    };

    for _ in 0..READ_ATTEMPTS {
        match create_file(&path) {
            Ok(mut file) => {
                let token = generate()?;

                if let Err(source) = writeln!(file, "{token}") {
                    drop(file);
                    std::fs::remove_file(&path).ok();

                    return Err(io_error(source));
                }

                return Ok(token);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(io_error(error)),
        }

        let content = read_existing(&path)?;
        let existing = content.trim();

        if is_generated(existing) {
            return Ok(existing.to_owned());
        }

        // An empty file is another process between creating it and writing it. Anything else is not ours to replace.
        if !existing.is_empty() {
            break;
        }

        std::thread::sleep(READ_WAIT);
    }

    Err(TokenError::Invalid { path })
}

/// Reads a token file that is already there. On Unix it must be a regular file (a link is refused), owned by this
/// user and closed to the group and others: another account could otherwise have planted or read it. Windows relies on
/// the profile folder's access list.
#[cfg(unix)]
fn read_existing(path: &Path) -> Result<String, TokenError> {
    use std::io::Read as _;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let unsafe_file = |problem| TokenError::Unsafe {
        path: path.to_owned(),
        problem,
    };
    let io_error = |source| TokenError::Io {
        path: path.to_owned(),
        source,
    };

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| {
            if error.raw_os_error() == Some(nix::libc::ELOOP) {
                unsafe_file("is a symbolic link, not a regular file")
            } else {
                io_error(error)
            }
        })?;

    // The open file, not the path: nothing can be swapped in between the check and the read.
    let meta = file.metadata().map_err(io_error)?;

    if !meta.is_file() {
        return Err(unsafe_file("is not a regular file"));
    }

    if meta.uid() != nix::unistd::getuid().as_raw() {
        return Err(unsafe_file("is not owned by the user running the daemon"));
    }

    if meta.mode() & 0o077 != 0 {
        return Err(unsafe_file("can be read or changed by other users"));
    }

    let mut content = String::new();
    file.read_to_string(&mut content).map_err(io_error)?;

    Ok(content)
}

#[cfg(not(unix))]
fn read_existing(path: &Path) -> Result<String, TokenError> {
    std::fs::read_to_string(path).map_err(|source| TokenError::Io {
        path: path.to_owned(),
        source,
    })
}

/// Creates the token file; it fails when the file exists, so a planted file or link is never written through.
fn create_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    options.open(path)
}

fn generate() -> Result<String, TokenError> {
    let mut bytes = [0u8; HEX_LEN / 2];
    getrandom::fill(&mut bytes).map_err(TokenError::Random)?;

    let mut token = String::with_capacity(HEX_LEN);
    for byte in bytes {
        write!(token, "{byte:02x}").expect("writing to a String cannot fail");
    }

    Ok(token)
}

fn is_generated(text: &str) -> bool {
    text.len() == HEX_LEN && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}
