//! Secret references a job gets, resolved on the runner with its own provider access (design 9).
//!
//! The daemon stores and sends references only, never values (`env://`, `op://`, `vault://…#…`, …). The first
//! bundled provider is the runner's own environment: `env://NAME` resolves to the value of `NAME` in the
//! runner's environment, which is exactly the environment the agent itself is not allowed to inherit. Resolved
//! values join the job's environment and are masked in everything the runner streams back to the daemon.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};

use crate::env::Vars;

/// The scheme of the first bundled provider: read the variable from the runner's own environment.
pub const ENV_SCHEME: &str = "env";

/// Values shorter than this are not masked: masking them would mangle ordinary text.
const MIN_MASK_CHARS: usize = 4;

/// What resolving a job's references produced: the variables for the agent's environment and the values to mask
/// in everything streamed back.
#[derive(Debug, Default, Clone)]
pub struct Resolved {
    /// The resolved `NAME=value` pairs for the agent's environment.
    pub vars: Vars,
    /// The resolved values, for masking.
    values: Vec<String>,
}

impl Resolved {
    /// Replaces every resolved value in `text` with `***`, so a secret the agent prints never reaches the board.
    pub fn mask(&self, text: &str) -> String {
        let mut masked = text.to_owned();

        for value in &self.values {
            masked = masked.replace(value.as_str(), "***");
        }

        masked
    }

    /// Adds a value the runner uses itself (the forge token of a clone job) to what [`Resolved::mask`] hides. It does
    /// not join the agent's environment.
    pub fn hide(&mut self, value: &str) {
        if value.chars().count() >= MIN_MASK_CHARS {
            self.values.push(value.to_owned());
        }
    }
}

/// Resolves the job's `env` references (name to reference) against the runner's own `environment`. Only
/// `env://NAME` is supported in v1; another scheme fails the job with the schemes that work.
pub fn resolve(env: &BTreeMap<String, String>, environment: &[(OsString, OsString)]) -> Result<Resolved, String> {
    let mut resolved = Resolved::default();

    for (name, reference) in env {
        let Some(variable) = reference.strip_prefix("env://") else {
            return Err(format!(
                "cannot resolve the secret reference `{reference}` for ${name}: this runner supports only `{ENV_SCHEME}://NAME` references (read from its own environment)"
            ));
        };

        if variable.is_empty() || variable.bytes().any(|byte| byte == b'=' || byte < 0x21) {
            return Err(format!(
                "`{reference}` is not an `{ENV_SCHEME}://` reference to one variable name"
            ));
        }

        let value = environment
            .iter()
            .find(|(candidate, _)| candidate.as_os_str() == OsStr::new(variable))
            .map(|(_, value)| value.clone())
            .filter(|value| !value.is_empty());

        let Some(value) = value else {
            return Err(format!(
                "cannot resolve `{reference}` for ${name}: the runner has no `{variable}` in its environment"
            ));
        };

        let text = value.to_string_lossy().into_owned();

        if text.chars().count() >= MIN_MASK_CHARS {
            resolved.values.push(text);
        }

        resolved.vars.push((OsString::from(name), value));
    }

    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
    }

    #[test]
    fn env_references_resolve_from_the_runners_own_environment() {
        let env = BTreeMap::from([
            ("DATABASE_URL".to_owned(), "env://E2E_DATABASE_URL".to_owned()),
            ("STRIPE_KEY".to_owned(), "env://E2E_STRIPE_KEY".to_owned()),
        ]);
        let runner = environment(&[
            ("E2E_DATABASE_URL", "postgres://db/app"),
            ("E2E_STRIPE_KEY", "sk_live_123"),
        ]);

        let resolved = resolve(&env, &runner).unwrap();

        assert_eq!(
            resolved.vars,
            vec![
                (OsString::from("DATABASE_URL"), OsString::from("postgres://db/app")),
                (OsString::from("STRIPE_KEY"), OsString::from("sk_live_123")),
            ]
        );
    }

    #[test]
    fn a_missing_or_empty_variable_fails_with_the_reference() {
        let env = BTreeMap::from([("DATABASE_URL".to_owned(), "env://NOPE".to_owned())]);
        let runner = environment(&[("EMPTY", "")]);

        let error = resolve(&env, &runner).unwrap_err();
        assert!(error.contains("env://NOPE"), "{error}");

        let env = BTreeMap::from([("X".to_owned(), "env://EMPTY".to_owned())]);
        assert!(resolve(&env, &runner).is_err());
    }

    #[test]
    fn another_scheme_fails_and_names_the_supported_one() {
        let env = BTreeMap::from([("DATABASE_URL".to_owned(), "op://Dev/app-db/url".to_owned())]);

        let error = resolve(&env, &[]).unwrap_err();

        assert!(error.contains("op://Dev/app-db/url"), "{error}");
        assert!(error.contains("env://NAME"), "{error}");
    }

    #[test]
    fn a_hidden_value_is_masked_but_is_not_a_variable_of_the_agent() {
        let mut resolved = Resolved::default();

        resolved.hide("ghp_secret");
        resolved.hide("ab");

        assert!(resolved.vars.is_empty());
        assert_eq!(resolved.mask("token ghp_secret, ab"), "token ***, ab");
    }

    #[test]
    fn masking_replaces_the_values_but_not_short_ones() {
        let resolved = Resolved {
            vars: Vec::new(),
            values: vec!["sk_live_123".to_owned()],
        };

        assert_eq!(
            resolved.mask("the key sk_live_123 leaked, and ab is a word"),
            "the key *** leaked, and ab is a word"
        );
        assert_eq!(resolved.mask("nothing here"), "nothing here");
    }
}
