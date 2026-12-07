//! Where the runner gets the daemon's token from.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

use crate::env::Vars;

/// The environment variable that holds the token, and the one that moves the daemon's data folder.
pub const ENV_TOKEN: &str = "HARNESS_KANBAN_TOKEN";
pub const ENV_DATA_DIR: &str = "HARNESS_KANBAN_DATA_DIR";

/// The daemon's data folder name inside the per-machine data folder.
const APP_FOLDER: &str = "harness-useful-kanban";

/// The token file's name inside the daemon's data folder.
const FILE_NAME: &str = "token";

/// Where the token comes from.
#[derive(Clone, PartialEq, Eq)]
pub enum TokenSource {
    /// The token itself, from the environment.
    Value(String),
    File(PathBuf),
}

impl fmt::Debug for TokenSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(_) => f.write_str("Value(<set>)"),
            Self::File(path) => f.debug_tuple("File").field(path).finish(),
        }
    }
}

/// Why there is no usable token.
#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("cannot read the token file {}: {source}; start the daemon once, or set {ENV_TOKEN}", path.display())]
    Read { path: PathBuf, source: std::io::Error },

    #[error("the token is empty or has characters a header cannot carry")]
    Invalid,
}

impl TokenSource {
    /// The token. A token from a file may end in a newline.
    pub fn load(&self) -> Result<String, TokenError> {
        let text = match self {
            Self::Value(value) => value.clone(),
            Self::File(path) => std::fs::read_to_string(path).map_err(|source| TokenError::Read {
                path: path.clone(),
                source,
            })?,
        };

        let token = text.trim();

        if token.is_empty() || !token.chars().all(|c| c.is_ascii_graphic()) {
            return Err(TokenError::Invalid);
        }

        Ok(token.to_owned())
    }
}

/// The value of the environment variable `name`; an empty one counts as unset.
pub fn var(env: &Vars, name: &str) -> Option<OsString> {
    env.iter()
        .find(|(candidate, _)| candidate == name)
        .map(|(_, value)| value.clone())
        .filter(|value| !value.is_empty())
}

/// The daemon's token file where the daemon keeps it: in its data folder, which is `HARNESS_KANBAN_DATA_DIR` when set,
/// else `<per-machine data folder>/harness-useful-kanban` (`%LOCALAPPDATA%` on Windows).
pub fn default_token_file(env: &Vars) -> Option<PathBuf> {
    let data_dir = match var(env, ENV_DATA_DIR) {
        Some(dir) => PathBuf::from(dir),
        None => dirs::data_local_dir()?.join(APP_FOLDER),
    };

    Some(data_dir.join(FILE_NAME))
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn a_token_file_is_read_without_its_newline() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("token");
        std::fs::write(&path, "abc123\n").unwrap();

        assert_eq!(TokenSource::File(path).load().unwrap(), "abc123");
    }

    #[test]
    fn a_missing_file_or_an_unusable_token_is_an_error() {
        let dir = TempDir::new().unwrap();

        assert!(matches!(
            TokenSource::File(dir.path().join("none")).load(),
            Err(TokenError::Read { .. })
        ));
        assert!(matches!(
            TokenSource::Value("  ".to_owned()).load(),
            Err(TokenError::Invalid)
        ));
        assert!(matches!(
            TokenSource::Value("a\nb".to_owned()).load(),
            Err(TokenError::Invalid)
        ));
    }

    #[test]
    fn the_token_is_not_in_the_debug_output() {
        assert!(!format!("{:?}", TokenSource::Value("secret".to_owned())).contains("secret"));
    }

    #[test]
    fn the_default_token_file_follows_the_daemons_data_dir_variable() {
        let env: Vars = vec![(ENV_DATA_DIR.into(), "/data".into())];

        assert_eq!(default_token_file(&env), Some(PathBuf::from("/data").join("token")));
    }
}
