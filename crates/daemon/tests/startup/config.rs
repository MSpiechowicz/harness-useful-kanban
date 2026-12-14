//! Where each setting comes from: flags beat the environment, which beats the file, which beats the defaults.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use harness_useful_kanban::cli::Flags;
use harness_useful_kanban::config::{Config, ConfigError, DEFAULT_LISTEN};
use harness_useful_kanban::project::{ApiForgeProject, ForgeKind, Project};
use harness_useful_kanban::squad::{Harness, RoleConfig, Squad};
use harness_useful_kanban_protocol::{AgentConfig, Effort, McpServer, Runtime};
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

/// Resolves a config file with `text` in it.
fn resolve_file(text: &str) -> Result<Config, ConfigError> {
    let dir = TempDir::new().unwrap();
    let flags = Flags {
        config: Some(write(&dir, "config.toml", text)),
        data_dir: Some(dir.path().to_owned()),
        ..Flags::default()
    };

    resolve(&flags, &[])
}

#[test]
fn the_squad_is_read_from_the_file_and_a_missing_role_gets_the_defaults() {
    let config = resolve_file(
        "[squad.backend]\nseats = 2\nharness = \"codex\"\nmodel = \"gpt-5\"\n\n[squad.tester]\nharness = \"gemini\"\n",
    )
    .unwrap();

    assert_eq!(
        config.squad.backend,
        RoleConfig {
            harness: Harness::Codex,
            model: Some("gpt-5".to_owned()),
            seats: 2,
            ..RoleConfig::default()
        }
    );
    assert_eq!(config.squad.tester.harness, Harness::Gemini);
    assert_eq!(config.squad.tester.model, None);
    assert_eq!(config.squad.pm, RoleConfig::default());
    assert_eq!(config.squad.reviewer.harness, Harness::Claude);
    assert_eq!(config.squad.reviewer.seats, 1);

    let with_limits =
        resolve_file("[squad.backend]\n[squad.backend.limits]\ntimeout_secs = 600\nmax_cost_usd = 0.50\n").unwrap();
    assert_eq!(with_limits.squad.backend.limits.timeout_secs, 600);
    assert_eq!(with_limits.squad.backend.limits.max_cost_usd, Some(0.5));

    let with_requires = resolve_file("[squad.backend]\nrequires = [\"gpu\", \"gemini-login\"]\n").unwrap();
    assert_eq!(
        with_requires.squad.backend.requires,
        vec!["gpu".to_owned(), "gemini-login".to_owned()]
    );

    let with_env = resolve_file(
        "[squad.backend]\n[squad.backend.env]\nDATABASE_URL = \"op://Dev/app-db/url\"\nSTRIPE_KEY = \"vault://kv/app/stripe#key\"\n",
    )
    .unwrap();
    assert_eq!(
        with_env.squad.backend.env.get("DATABASE_URL").map(String::as_str),
        Some("op://Dev/app-db/url")
    );
    assert_eq!(with_env.squad.backend.env.len(), 2);

    let without = resolve_file("").unwrap();
    assert_eq!(without.squad, Squad::default());
}

#[test]
fn a_bad_squad_is_an_error_that_names_the_field() {
    let seats = resolve_file("[squad.backend]\nseats = 17\n").unwrap_err();
    assert!(matches!(seats, ConfigError::Squad(_)));
    assert!(seats.to_string().contains("squad.backend.seats"), "{seats}");
    assert!(seats.to_string().contains("1 to 16"), "{seats}");

    let zero = resolve_file("[squad.pm]\nseats = 0\n").unwrap_err();
    assert!(zero.to_string().contains("squad.pm.seats"), "{zero}");

    let bad_label = resolve_file("[squad.backend]\nrequires = [\"-gpu\"]\n").unwrap_err();
    assert!(bad_label.to_string().contains("squad.backend.requires"), "{bad_label}");

    let bad_timeout = resolve_file("[squad.backend]\n[squad.backend.limits]\ntimeout_secs = 0\n").unwrap_err();
    assert!(
        bad_timeout.to_string().contains("squad.backend.limits"),
        "{bad_timeout}"
    );

    let bad_cost = resolve_file("[squad.backend]\n[squad.backend.limits]\nmax_cost_usd = -1.0\n").unwrap_err();
    assert!(bad_cost.to_string().contains("squad.backend.limits"), "{bad_cost}");

    let bad_name = resolve_file("[squad.backend]\n[squad.backend.env]\n\"1BAD\" = \"env://X\"\n").unwrap_err();
    assert!(bad_name.to_string().contains("squad.backend.env"), "{bad_name}");

    let bad_ref = resolve_file("[squad.backend]\n[squad.backend.env]\nKEY = \"-not-a-ref\"\n").unwrap_err();
    assert!(bad_ref.to_string().contains("squad.backend.env"), "{bad_ref}");

    for (text, field) in [
        ("[squad.backend]\nharness = \"emacs\"\n", "harness"),
        ("[squad.manager]\nharness = \"claude\"\n", "manager"),
        ("[squad.backend]\nspeed = 3\n", "speed"),
        ("[squad.backend]\nseats = \"one\"\n", "seats"),
    ] {
        let error = resolve_file(text).unwrap_err();

        assert!(matches!(error, ConfigError::Parse { .. }), "{text}");
        assert!(error.to_string().contains(field), "{error}");
    }

    let empty = resolve_file("[squad.designer]\nmodel = \"\"\n").unwrap_err();
    assert!(empty.to_string().contains("squad.designer.model"), "{empty}");

    for bad in ["   ", "--dangerously-skip-permissions", "gpt 5", "a;b", "$(x)"] {
        let error = resolve_file(&format!("[squad.designer]\nmodel = \"{bad}\"\n")).unwrap_err();
        assert!(error.to_string().contains("squad.designer.model"), "{bad}: {error}");
    }

    for good in [
        "claude-opus-5-5",
        "openrouter/anthropic/claude-sonnet-5-5",
        "us.anthropic.model:0",
        "x@v1_2",
    ] {
        resolve_file(&format!("[squad.designer]\nmodel = \"{good}\"\n")).unwrap();
    }

    let long = resolve_file(&format!("[squad.designer]\nmodel = \"{}\"\n", "m".repeat(101))).unwrap_err();
    assert!(long.to_string().contains("squad.designer.model"), "{long}");

    let longest = resolve_file(&format!("[squad.designer]\nmodel = \"{}\"\n", "m".repeat(100))).unwrap();
    assert_eq!(longest.squad.designer.model.as_deref().map(str::len), Some(100));
}

#[test]
fn effort_and_runtime_are_read_for_a_role_and_default_to_none_and_process() {
    let config = resolve_file(
        "[squad.backend]\neffort = \"xhigh\"\n\n[squad.tester]\nruntime = \"docker\"\nimage = \"rust:1.98\"\n\n[squad.reviewer]\nruntime = \"process\"\n",
    )
    .unwrap();

    assert_eq!(config.squad.backend.effort, Some(Effort::Xhigh));
    assert_eq!(config.squad.backend.runtime, Runtime::Process);
    assert_eq!(config.squad.tester.effort, None);
    assert_eq!(
        config.squad.tester.runtime,
        Runtime::Docker {
            image: "rust:1.98".to_owned()
        }
    );
    assert_eq!(config.squad.reviewer.runtime, Runtime::Process);
    assert_eq!(config.squad.pm, RoleConfig::default());

    for effort in ["low", "medium", "high", "xhigh", "max"] {
        resolve_file(&format!("[squad.pm]\neffort = \"{effort}\"\n")).unwrap();
    }
}

#[test]
fn a_bad_effort_runtime_or_image_is_an_error_that_names_the_field() {
    for (text, field) in [
        ("[squad.backend]\neffort = \"extreme\"\n", "squad.backend.effort"),
        ("[squad.backend]\neffort = \"\"\n", "squad.backend.effort"),
        ("[squad.backend]\nruntime = \"podman\"\n", "squad.backend.runtime"),
        ("[squad.tester]\nruntime = \"docker\"\n", "squad.tester.image"),
        (
            "[squad.tester]\nruntime = \"process\"\nimage = \"rust:1\"\n",
            "squad.tester.image",
        ),
        ("[squad.tester]\nimage = \"rust:1\"\n", "squad.tester.image"),
        (
            "[squad.tester]\nruntime = \"docker\"\nimage = \"\"\n",
            "squad.tester.image",
        ),
        (
            "[squad.tester]\nruntime = \"docker\"\nimage = \"rust 1\"\n",
            "squad.tester.image",
        ),
        (
            "[squad.tester]\nruntime = \"docker\"\nimage = \"--privileged\"\n",
            "squad.tester.image",
        ),
    ] {
        let error = resolve_file(text).unwrap_err();

        assert!(matches!(error, ConfigError::Squad(_)), "{text}: {error}");
        assert!(error.to_string().contains(field), "{text}: {error}");
    }

    let long = format!(
        "[squad.tester]\nruntime = \"docker\"\nimage = \"{}\"\n",
        "i".repeat(201)
    );
    assert!(
        resolve_file(&long)
            .unwrap_err()
            .to_string()
            .contains("squad.tester.image")
    );

    let longest = format!(
        "[squad.tester]\nruntime = \"docker\"\nimage = \"{}\"\n",
        "i".repeat(200)
    );
    resolve_file(&longest).unwrap();
}

#[test]
fn the_project_names_the_repository_the_base_ref_and_where_approved_tickets_are_pushed() {
    let repo = TempDir::new().unwrap();
    let path = repo.path().to_str().unwrap().replace('\\', "/");

    let config = resolve_file(&format!(
        "[project]\nrepo = \"{path}\"\nbase_ref = \"main\"\nremote = \"upstream\"\nbase_branch = \"master\"\n"
    ))
    .unwrap();
    assert_eq!(config.project.repo.as_deref(), Some(repo.path()));
    assert_eq!(config.project.base_ref, "main");
    assert_eq!(config.project.remote, "upstream");
    assert_eq!(config.project.base_branch, "master");

    let defaults = resolve_file(&format!("[project]\nrepo = \"{path}\"\n")).unwrap();
    assert_eq!(defaults.project.base_ref, "HEAD");
    assert_eq!(defaults.project.remote, "origin");
    assert_eq!(defaults.project.base_branch, "main");

    let secrets =
        resolve_file("[project]\nsecrets = [\"op://Dev/app-db/url\", \"vault://kv/test/stripe#key\"]\n").unwrap();
    assert_eq!(
        secrets.project.secrets,
        vec![
            "op://Dev/app-db/url".to_owned(),
            "vault://kv/test/stripe#key".to_owned()
        ]
    );

    let none = resolve_file("").unwrap();
    assert_eq!(none.project, Project::default());
    assert_eq!(none.project.repo, None);
    assert_eq!(none.project.base_ref, "HEAD");
    assert_eq!(none.project.remote, "origin");
    assert_eq!(none.project.base_branch, "main");
    assert!(none.project.secrets.is_empty());
    assert_eq!(none.project.forge, ForgeKind::Plain);
}

#[test]
fn the_github_and_gitea_forges_are_read_with_their_settings() {
    let repo = TempDir::new().unwrap();
    let path = repo.path().to_str().unwrap().replace('\\', "/");

    let github = resolve_file(&format!(
        "[project]\nrepo = \"{path}\"\nforge = \"github\"\nslug = \"me/app\"\ntoken = \"env://GITHUB_TOKEN\"\nreviewers = [\"alice\"]\n"
    ))
    .unwrap();
    assert_eq!(
        github.project.forge,
        ForgeKind::GitHub(ApiForgeProject {
            solo_approval: None,
            slug: "me/app".to_owned(),
            token: "env://GITHUB_TOKEN".to_owned(),
            api: "https://api.github.com".to_owned(),
            reviewers: vec!["alice".to_owned()],
            webhook_secret: None,
        })
    );

    let gitea = resolve_file(
        "[project]\nforge = \"gitea\"\nslug = \"me/app\"\ntoken = \"env://GITEA_TOKEN\"\napi = \"https://codeberg.org/api/v1\"\n",
    )
    .unwrap();
    assert_eq!(
        gitea.project.forge,
        ForgeKind::Gitea(ApiForgeProject {
            solo_approval: None,
            slug: "me/app".to_owned(),
            token: "env://GITEA_TOKEN".to_owned(),
            api: "https://codeberg.org/api/v1".to_owned(),
            reviewers: Vec::new(),
            webhook_secret: None,
        })
    );

    let gitlab =
        resolve_file("[project]\nforge = \"gitlab\"\nslug = \"group/sub/app\"\ntoken = \"env://GITLAB_TOKEN\"\n")
            .unwrap();
    assert_eq!(
        gitlab.project.forge,
        ForgeKind::GitLab(ApiForgeProject {
            solo_approval: None,
            slug: "group/sub/app".to_owned(),
            token: "env://GITLAB_TOKEN".to_owned(),
            api: "https://gitlab.com/api/v4".to_owned(),
            reviewers: Vec::new(),
            webhook_secret: None,
        })
    );

    // Gitea needs its api base; github keys need an API forge; an unknown forge is refused.
    for (text, field) in [
        (
            "[project]\nforge = \"gitea\"\nslug = \"me/app\"\ntoken = \"env://T\"\n".to_owned(),
            "project.api",
        ),
        (
            "[project]\nforge = \"gitlab\"\nslug = \"one-part\"\ntoken = \"env://T\"\n".to_owned(),
            "project.slug",
        ),
        (
            "[project]\nforge = \"github\"\nslug = \"me/app\"\n".to_owned(),
            "project.token",
        ),
        (
            "[project]\nforge = \"github\"\ntoken = \"env://T\"\n".to_owned(),
            "project.slug",
        ),
        (
            "[project]\nforge = \"github\"\nslug = \"bad slug\"\ntoken = \"env://T\"\n".to_owned(),
            "project.slug",
        ),
        ("[project]\nforge = \"bitbucket\"\n".to_owned(), "project.forge"),
        ("[project]\nslug = \"me/app\"\n".to_owned(), "project.forge"),
        (
            "[project]\nwebhook_secret = \"env://HOOK\"\n".to_owned(),
            "project.forge",
        ),
        (
            "[project]\nforge = \"github\"\nslug = \"me/app\"\ntoken = \"env://T\"\nwebhook_secret = \"a b\"\n"
                .to_owned(),
            "project.webhook_secret",
        ),
    ] {
        let error = resolve_file(&text).unwrap_err();

        assert!(matches!(error, ConfigError::Project(_)), "{text}: {error}");
        assert!(error.to_string().contains(field), "{text}: {error}");
    }
}

#[test]
fn the_webhook_secret_is_read_as_a_reference() {
    let parsed = resolve_file(
        "[project]\nforge = \"github\"\nslug = \"me/app\"\ntoken = \"env://T\"\nwebhook_secret = \"env://HOOK_SECRET\"\n",
    )
    .unwrap();

    let ForgeKind::GitHub(config) = parsed.project.forge else {
        panic!("expected the github forge");
    };
    assert_eq!(config.webhook_secret.as_deref(), Some("env://HOOK_SECRET"));
}

#[test]
fn a_bad_project_is_an_error_that_names_the_field() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("a-file");
    std::fs::write(&file, "x").unwrap();
    let missing = dir.path().join("missing");

    for (text, field) in [
        ("[project]\nrepo = \"relative/path\"\n".to_owned(), "project.repo"),
        (
            format!(
                "[project]\nrepo = \"{}\"\n",
                missing.to_str().unwrap().replace('\\', "/")
            ),
            "project.repo",
        ),
        (
            format!("[project]\nrepo = \"{}\"\n", file.to_str().unwrap().replace('\\', "/")),
            "project.repo",
        ),
        ("[project]\nbase_ref = \"\"\n".to_owned(), "project.base_ref"),
        ("[project]\nbase_ref = \"a b\"\n".to_owned(), "project.base_ref"),
        ("[project]\nbase_ref = \"--force\"\n".to_owned(), "project.base_ref"),
        ("[project]\nremote = \"\"\n".to_owned(), "project.remote"),
        ("[project]\nremote = \"a b\"\n".to_owned(), "project.remote"),
        ("[project]\nremote = \"--force\"\n".to_owned(), "project.remote"),
        ("[project]\nbase_branch = \"\"\n".to_owned(), "project.base_branch"),
        ("[project]\nbase_branch = \"a b\"\n".to_owned(), "project.base_branch"),
        (
            "[project]\nbase_branch = \"--force\"\n".to_owned(),
            "project.base_branch",
        ),
        ("[project]\nsecrets = [\"\"]\n".to_owned(), "project.secrets"),
        ("[project]\nsecrets = [\"a b\"]\n".to_owned(), "project.secrets"),
        ("[project]\nsecrets = [\"--force\"]\n".to_owned(), "project.secrets"),
    ] {
        let error = resolve_file(&text).unwrap_err();

        assert!(matches!(error, ConfigError::Project(_)), "{text}: {error}");
        assert!(error.to_string().contains(field), "{text}: {error}");
    }

    let unknown = resolve_file("[project]\nbranch = \"x\"\n").unwrap_err();
    assert!(matches!(unknown, ConfigError::Parse { .. }));
}

#[test]
fn the_agent_config_is_read_per_role_and_a_missing_table_gets_the_defaults() {
    let config = resolve_file(
        "[squad.backend.agent]\n\
         permission_mode = \"dontAsk\"\n\
         allowed_tools = [\"Bash(cargo test:*)\"]\n\
         disallowed_tools = [\"Bash(git push:*)\"]\n\
         claude_md = true\n\
         prompt = \"Run the tests.\"\n\
         \n\
         [squad.reviewer.agent]\n\
         disallowed_tools = [\"Bash\"]\n",
    )
    .unwrap();

    assert_eq!(
        config.squad.backend.agent,
        AgentConfig {
            permission_mode: Some("dontAsk".to_owned()),
            allowed_tools: vec!["Bash(cargo test:*)".to_owned()],
            disallowed_tools: vec!["Bash(git push:*)".to_owned()],
            claude_md: true,
            prompt: Some("Run the tests.".to_owned()),
            ..AgentConfig::default()
        }
    );
    assert_eq!(
        config.squad.reviewer.agent,
        AgentConfig {
            disallowed_tools: vec!["Bash".to_owned()],
            ..AgentConfig::default()
        }
    );
    assert_eq!(config.squad.pm.agent, AgentConfig::default());
}

#[test]
fn a_bad_agent_config_is_an_error_that_names_the_role() {
    // A read-only role takes no permission mode and no allowlist.
    let error = resolve_file("[squad.reviewer.agent]\npermission_mode = \"acceptEdits\"\n").unwrap_err();
    assert!(error.to_string().contains("squad.reviewer.agent"), "{error}");
    assert!(error.to_string().contains("only reads"), "{error}");

    let error = resolve_file("[squad.pm.agent]\nallowed_tools = [\"Bash(git log:*)\"]\n").unwrap_err();
    assert!(error.to_string().contains("squad.pm.agent"), "{error}");

    // Unsafe CLI arguments are refused.
    for (field, value) in [
        ("permission_mode", "\"-p\""),
        ("permission_mode", "\"two words\""),
        ("allowed_tools", "[\"--dangerously-skip-permissions\"]"),
        ("disallowed_tools", "[\"bad\\ntool\"]"),
    ] {
        let error = resolve_file(&format!("[squad.backend.agent]\n{field} = {value}\n")).unwrap_err();
        assert!(error.to_string().contains("squad.backend.agent"), "{field}: {error}");
    }

    // Unknown keys are refused.
    let error = resolve_file("[squad.backend.agent]\nspeed = 3\n").unwrap_err();
    assert!(matches!(error, ConfigError::Parse { .. }), "{error}");
    assert!(error.to_string().contains("speed"), "{error}");
}

#[test]
fn mcp_servers_are_read_per_role_from_the_agent_table() {
    let config = resolve_file(
        "[squad.backend.agent.mcp_servers.memory]\n\
         type = \"stdio\"\n\
         command = \"harness-memory\"\n\
         args = [\"mcp\"]\n\
         env = { DB = \"team\" }\n\
         \n\
         [squad.backend.agent.mcp_servers.docs]\n\
         type = \"http\"\n\
         url = \"https://mcp.example.com/mcp\"\n",
    )
    .unwrap();

    assert_eq!(
        config.squad.backend.agent.mcp_servers,
        BTreeMap::from([
            (
                "memory".to_owned(),
                McpServer::Stdio {
                    command: "harness-memory".to_owned(),
                    args: vec!["mcp".to_owned()],
                    env: BTreeMap::from([("DB".to_owned(), "team".to_owned())]),
                }
            ),
            (
                "docs".to_owned(),
                McpServer::Http {
                    url: "https://mcp.example.com/mcp".to_owned()
                }
            ),
        ])
    );
    assert!(config.squad.pm.agent.mcp_servers.is_empty());

    // Unsafe servers are refused with the role named.
    for text in [
        "[squad.backend.agent.mcp_servers.x]\ntype = \"stdio\"\ncommand = \"--evil\"\n",
        "[squad.backend.agent.mcp_servers.x]\ntype = \"http\"\nurl = \"ftp://x\"\n",
        "[squad.backend.agent.mcp_servers.\"a b\"]\ntype = \"http\"\nurl = \"https://x\"\n",
        "[squad.backend.agent.mcp_servers.x]\ntype = \"stdio\"\ncommand = \"srv\"\nenv = { \"A=B\" = \"v\" }\n",
    ] {
        let error = resolve_file(text).unwrap_err();
        assert!(error.to_string().contains("squad.backend.agent"), "{text}: {error}");
    }
}

#[test]
fn the_database_defaults_to_the_local_file_in_the_data_dir() {
    let dir = TempDir::new().unwrap();
    let env = [("HARNESS_KANBAN_DATA_DIR", dir.path().to_str().unwrap())];

    let config = resolve(&Flags::default(), &env).unwrap();

    assert_eq!(
        config.database,
        harness_useful_kanban::db::Backend::Local(dir.path().join("kanban.sqlite3"))
    );
    assert_eq!(config.database.kind(), "local");
}

#[test]
fn a_libsql_url_selects_the_team_database_and_the_environment_beats_the_file() {
    let dir = TempDir::new().unwrap();
    let file = write(
        &dir,
        "config.toml",
        "[database]\nurl = \"libsql://db.example.com:8080/team\"\ntoken = \"env://DB_TOKEN\"\n",
    );
    let data = dir.path().join("data");
    let env = [
        ("HARNESS_KANBAN_CONFIG", file.to_str().unwrap()),
        ("HARNESS_KANBAN_DATA_DIR", data.to_str().unwrap()),
        ("DB_TOKEN", "secret-from-env"),
    ];

    // The file's URL, the reference resolved from the environment.
    let config = resolve(&Flags::default(), &env).unwrap();
    let harness_useful_kanban::db::Backend::Libsql { endpoint, token } = &config.database else {
        panic!("expected a libSQL backend, got {:?}", config.database);
    };
    assert_eq!(endpoint.url(), "libsql://db.example.com:8080/team");
    assert_eq!(token.as_deref(), Some("secret-from-env"));
    assert_eq!(config.database.kind(), "libsql");
    // The token never shows up in the debug output.
    assert!(!format!("{:?}", config.database).contains("secret-from-env"));

    // The environment's URL and literal token win over the file.
    let env = [
        ("HARNESS_KANBAN_CONFIG", file.to_str().unwrap()),
        ("HARNESS_KANBAN_DATA_DIR", data.to_str().unwrap()),
        ("HARNESS_KANBAN_DATABASE_URL", "https://other.example.com/db"),
        ("HARNESS_KANBAN_DATABASE_TOKEN", "literal-from-env"),
    ];
    let config = resolve(&Flags::default(), &env).unwrap();
    let harness_useful_kanban::db::Backend::Libsql { endpoint, token } = &config.database else {
        panic!("expected a libSQL backend, got {:?}", config.database);
    };
    assert_eq!(endpoint.url(), "https://other.example.com/db");
    assert_eq!(token.as_deref(), Some("literal-from-env"));
}

#[test]
fn an_invalid_team_database_url_is_refused_with_the_reason() {
    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("data");
    let data_dir = data_dir.to_str().unwrap();
    let file = write(&dir, "config.toml", "[database]\nurl = \"mysql://db/team\"\n");
    let env = [
        ("HARNESS_KANBAN_CONFIG", file.to_str().unwrap()),
        ("HARNESS_KANBAN_DATA_DIR", data_dir),
    ];

    let error = resolve(&Flags::default(), &env).unwrap_err();
    let text = error.to_string();
    assert!(text.contains("team database"), "{text}");
    assert!(text.contains("libsql://"), "{text}");

    // A password in a postgres:// URL is refused; it goes via the token.
    let file = write(
        &dir,
        "config3.toml",
        "[database]\nurl = \"postgres://kanban:secret@db/team\"\n",
    );
    let env = [
        ("HARNESS_KANBAN_CONFIG", file.to_str().unwrap()),
        ("HARNESS_KANBAN_DATA_DIR", data_dir),
    ];
    let error = resolve(&Flags::default(), &env).unwrap_err();
    assert!(error.to_string().contains("password"), "{}", error.to_string());

    // A plain http:// URL off loopback is refused too.
    let env = [
        ("HARNESS_KANBAN_DATA_DIR", data_dir),
        ("HARNESS_KANBAN_DATABASE_URL", "http://db.example.com:8080"),
    ];
    let error = resolve(&Flags::default(), &env).unwrap_err();
    assert!(error.to_string().contains("localhost"), "{}", error.to_string());
}

#[test]
fn a_token_in_the_config_file_must_be_an_env_reference() {
    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("data");
    let data_dir = data_dir.to_str().unwrap();
    let file = write(
        &dir,
        "config.toml",
        "[database]\nurl = \"libsql://db.example.com/team\"\ntoken = \"literal-in-file\"\n",
    );
    let env = [
        ("HARNESS_KANBAN_CONFIG", file.to_str().unwrap()),
        ("HARNESS_KANBAN_DATA_DIR", data_dir),
    ];

    let error = resolve(&Flags::default(), &env).unwrap_err();
    assert!(error.to_string().contains("env://"), "{}", error.to_string());

    // And the referenced variable must be set.
    let file = write(
        &dir,
        "config2.toml",
        "[database]\nurl = \"libsql://db.example.com/team\"\ntoken = \"env://MISSING_TOKEN\"\n",
    );
    let env = [
        ("HARNESS_KANBAN_CONFIG", file.to_str().unwrap()),
        ("HARNESS_KANBAN_DATA_DIR", data_dir),
    ];
    let error = resolve(&Flags::default(), &env).unwrap_err();
    assert!(error.to_string().contains("MISSING_TOKEN"), "{}", error.to_string());
}
