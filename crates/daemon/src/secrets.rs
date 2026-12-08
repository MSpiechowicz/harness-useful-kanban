//! Resolving secret references on the daemon's side (design 9). The daemon needs one: the forge token. Only
//! `env://NAME` is supported in v0 — the value is read from the daemon's own environment and never stored, logged
//! or sent anywhere but the forge API's Authorization header.

/// Reads the daemon's environment; shared with the forge adapters to resolve references.
pub type EnvLookup = std::sync::Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Resolves a secret reference with the daemon's own access. `env` reads the daemon's environment.
pub fn resolve(reference: &str, env: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    let Some(name) = reference.strip_prefix("env://") else {
        return Err(format!(
            "the reference `{reference}` cannot be resolved by the daemon: only `env://NAME` is supported in v0"
        ));
    };

    if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("the reference `{reference}` names no environment variable"));
    }

    env(name)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("the environment variable {name} of `{reference}` is not set"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_references_resolve_from_the_given_environment() {
        let env = |name: &str| (name == "GITHUB_TOKEN").then(|| "secret".to_owned());

        assert_eq!(resolve("env://GITHUB_TOKEN", &env), Ok("secret".to_owned()));
        assert!(resolve("env://OTHER", &env).unwrap_err().contains("OTHER"));
        assert!(resolve("op://Dev/x", &env).unwrap_err().contains("only `env://NAME`"));
        assert!(resolve("env://", &env).is_err());
    }
}
