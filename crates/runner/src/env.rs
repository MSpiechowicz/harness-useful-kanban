//! The environment an agent CLI gets: an allowlist of the runner's own, never the runner's secrets.

use std::ffi::OsString;

/// The environment as a list of name and value, like [`std::env::vars_os`].
pub type Vars = Vec<(OsString, OsString)>;

/// Variables every child gets, when the runner has them.
const BASE: [&str; 8] = ["PATH", "HOME", "USER", "LOGNAME", "LANG", "TMPDIR", "SHELL", "TERM"];

/// Prefix of the locale variables (`LC_ALL`, `LC_CTYPE`, ...).
const LOCALE_PREFIX: &str = "LC_";

/// Variables only Windows programs look for.
const WINDOWS: [&str; 8] = [
    "SYSTEMROOT",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PATHEXT",
    "COMSPEC",
    "TEMP",
    "TMP",
];

/// How the CLI finds the user's login; passed on when set and not empty.
const CREDENTIALS: [&str; 3] = ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CONFIG_DIR"];

/// The environment variable that holds the job's scoped MCP token (design 6). The runner adds it per job, on top
/// of [`child_env`], from the `start` frame — never from its own environment, so it cannot leak into another job.
pub const JOB_TOKEN_ENV: &str = "HARNESS_KANBAN_JOB_TOKEN";

/// The environment one job's agent gets: the allowlisted [`child_env`] plus the job's scoped MCP token when the
/// daemon sent one.
pub fn job_env(base: &Vars, mcp_token: &str) -> Vars {
    let mut env = base.clone();

    if !mcp_token.is_empty() {
        env.push((JOB_TOKEN_ENV.into(), mcp_token.into()));
    }

    env
}

/// The part of `parent` a child may see. Everything else, `HARNESS_KANBAN_TOKEN` above all, is left out.
pub fn child_env(parent: &[(OsString, OsString)]) -> Vars {
    parent
        .iter()
        .filter(|(name, value)| allowed(name.to_str(), value.is_empty()))
        .cloned()
        .collect()
}

fn allowed(name: Option<&str>, empty: bool) -> bool {
    let Some(name) = name else {
        return false;
    };

    // Names are not case sensitive on Windows.
    let name = if cfg!(windows) {
        name.to_ascii_uppercase()
    } else {
        name.to_owned()
    };

    if BASE.contains(&name.as_str()) || name.starts_with(LOCALE_PREFIX) {
        return true;
    }

    if cfg!(windows) && WINDOWS.contains(&name.as_str()) {
        return true;
    }

    CREDENTIALS.contains(&name.as_str()) && !empty
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vars {
        pairs
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    }

    fn names(vars: &Vars) -> Vec<&str> {
        vars.iter().map(|(name, _)| name.to_str().unwrap()).collect()
    }

    #[test]
    fn the_runner_token_and_other_secrets_never_reach_the_child() {
        let parent = vars(&[
            ("PATH", "/usr/bin"),
            ("HARNESS_KANBAN_TOKEN", "secret"),
            ("HARNESS_KANBAN_URL", "http://127.0.0.1:4327"),
            ("AWS_SECRET_ACCESS_KEY", "secret"),
            ("GITHUB_TOKEN", "secret"),
        ]);

        assert_eq!(names(&child_env(&parent)), ["PATH"]);
    }

    #[test]
    fn the_login_and_locale_are_passed_on() {
        let parent = vars(&[
            ("HOME", "/home/me"),
            ("LC_ALL", "C"),
            ("ANTHROPIC_API_KEY", "key"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "oauth"),
            ("CLAUDE_CONFIG_DIR", "/cfg"),
        ]);

        assert_eq!(child_env(&parent), parent);
    }

    #[test]
    fn an_empty_credential_counts_as_unset() {
        let parent = vars(&[("ANTHROPIC_API_KEY", ""), ("LANG", "")]);

        assert_eq!(names(&child_env(&parent)), ["LANG"]);
    }

    #[test]
    fn the_job_env_adds_only_the_job_token() {
        let base = vars(&[("PATH", "/usr/bin"), ("HOME", "/home/me")]);

        let env = job_env(&base, "token-123");
        assert_eq!(
            env,
            vars(&[("PATH", "/usr/bin"), ("HOME", "/home/me"), (JOB_TOKEN_ENV, "token-123")])
        );

        // No token from the daemon: no variable, so an older daemon changes nothing.
        assert_eq!(job_env(&base, ""), base);
    }

    #[test]
    fn a_job_token_in_the_runner_environment_is_not_inherited() {
        let parent = vars(&[("PATH", "/usr/bin"), (JOB_TOKEN_ENV, "stale")]);

        assert_eq!(names(&child_env(&parent)), ["PATH"]);
    }
}
