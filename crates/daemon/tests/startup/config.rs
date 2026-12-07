//! Where each setting comes from: flags beat the environment, which beats the file, which beats the defaults.

use std::collections::HashMap;
use std::path::PathBuf;

use harness_useful_kanban::cli::Flags;
use harness_useful_kanban::config::{Config, ConfigError, DEFAULT_LISTEN};
use tempfile::TempDir;

fn resolve(flags: &Flags, env: &[(&str, &str)]) -> Result<Config, ConfigError> {
    let env: HashMap<String, String> = env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();

    Config::resolve(flags, &|name| env.get(name).cloned())
}

fn write(dir: &TempDir, name: &str, text: &str) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, text).unwrap();

    path
}

#[test]
fn flags_beat_the_environment_which_beats_the_file_which_beats_the_defaults() {
    let dir = TempDir::new().unwrap();
    let file = write(
        &dir,
        "config.toml",
        "listen = \"127.0.0.1:5001\"\ndata_dir = \"/from/file\"\n",
    );
    let env_file = file.to_str().unwrap();

    // The file alone.
    let config = resolve(&Flags::default(), &[("HARNESS_KANBAN_CONFIG", env_file)]).unwrap();
    assert_eq!(config.listen.to_string(), "127.0.0.1:5001");
    assert_eq!(config.data_dir, PathBuf::from("/from/file"));

    // The environment over the file.
    let env = [
        ("HARNESS_KANBAN_CONFIG", env_file),
        ("HARNESS_KANBAN_LISTEN", "127.0.0.1:5002"),
        ("HARNESS_KANBAN_DATA_DIR", "/from/env"),
    ];
    let config = resolve(&Flags::default(), &env).unwrap();
    assert_eq!(config.listen.to_string(), "127.0.0.1:5002");
    assert_eq!(config.data_dir, PathBuf::from("/from/env"));

    // A flag over the environment.
    let flags = Flags {
        listen: Some("127.0.0.1:5003".to_owned()),
        data_dir: Some(PathBuf::from("/from/flag")),
        config: Some(file.clone()),
    };
    let config = resolve(&flags, &env).unwrap();
    assert_eq!(config.listen.to_string(), "127.0.0.1:5003");
    assert_eq!(config.data_dir, PathBuf::from("/from/flag"));
}

#[test]
fn without_a_file_the_defaults_apply() {
    let dir = TempDir::new().unwrap();
    let env = [("HARNESS_KANBAN_DATA_DIR", dir.path().to_str().unwrap())];

    // The default config file is `<data dir>/config.toml`, and it may be missing.
    let config = resolve(&Flags::default(), &env).unwrap();

    assert_eq!(config.listen.to_string(), DEFAULT_LISTEN);
    assert_eq!(config.listen.to_string(), "127.0.0.1:4327");
    assert_eq!(config.data_dir, dir.path());
    assert!(config.token.is_none());
}

#[test]
fn the_default_config_file_is_read_from_the_data_dir() {
    let dir = TempDir::new().unwrap();
    write(&dir, "config.toml", "listen = \"127.0.0.1:5009\"\n");
    let env = [("HARNESS_KANBAN_DATA_DIR", dir.path().to_str().unwrap())];

    let config = resolve(&Flags::default(), &env).unwrap();

    assert_eq!(config.listen.to_string(), "127.0.0.1:5009");
}

#[test]
fn an_empty_variable_counts_as_unset() {
    let dir = TempDir::new().unwrap();
    let env = [
        ("HARNESS_KANBAN_DATA_DIR", dir.path().to_str().unwrap()),
        ("HARNESS_KANBAN_LISTEN", ""),
        ("HARNESS_KANBAN_TOKEN", ""),
    ];

    let config = resolve(&Flags::default(), &env).unwrap();

    assert_eq!(config.listen.to_string(), DEFAULT_LISTEN);
    assert!(config.token.is_none());
}

#[test]
fn the_token_comes_from_the_environment() {
    let dir = TempDir::new().unwrap();
    let env = [
        ("HARNESS_KANBAN_DATA_DIR", dir.path().to_str().unwrap()),
        ("HARNESS_KANBAN_TOKEN", "from-the-environment"),
    ];

    let config = resolve(&Flags::default(), &env).unwrap();

    assert_eq!(config.token.as_deref(), Some("from-the-environment"));
    assert!(!format!("{config:?}").contains("from-the-environment"));
}

#[test]
fn a_bad_file_is_an_error_not_a_default() {
    let dir = TempDir::new().unwrap();
    let flags = |path: PathBuf| Flags {
        config: Some(path),
        data_dir: Some(dir.path().to_owned()),
        ..Flags::default()
    };

    let unknown_key = write(&dir, "unknown.toml", "colour = \"red\"\n");
    assert!(matches!(
        resolve(&flags(unknown_key), &[]),
        Err(ConfigError::Parse { .. })
    ));

    let not_toml = write(&dir, "broken.toml", "listen = \n");
    assert!(matches!(resolve(&flags(not_toml), &[]), Err(ConfigError::Parse { .. })));

    // A file named on purpose must exist.
    let missing = dir.path().join("missing.toml");
    assert!(matches!(resolve(&flags(missing), &[]), Err(ConfigError::Read { .. })));
}

#[test]
fn a_listen_address_must_be_an_ip_and_port() {
    let dir = TempDir::new().unwrap();
    let flags = Flags {
        listen: Some("localhost".to_owned()),
        data_dir: Some(dir.path().to_owned()),
        ..Flags::default()
    };

    assert!(matches!(resolve(&flags, &[]), Err(ConfigError::InvalidListen(_))));
}

#[test]
fn only_loopback_addresses_may_be_served() {
    let dir = TempDir::new().unwrap();
    let with_listen = |listen: &str| Flags {
        listen: Some(listen.to_owned()),
        data_dir: Some(dir.path().to_owned()),
        ..Flags::default()
    };

    for loopback in ["127.0.0.1:4327", "127.0.0.2:4327", "[::1]:4327"] {
        let config = resolve(&with_listen(loopback), &[]).unwrap();

        assert!(config.require_loopback().is_ok(), "{loopback}");
    }

    for open in ["0.0.0.0:4328", "192.168.1.5:4327", "[::]:4327"] {
        let config = resolve(&with_listen(open), &[]).unwrap();

        assert!(
            matches!(config.require_loopback(), Err(ConfigError::NonLoopback(_))),
            "{open}"
        );
    }
}
