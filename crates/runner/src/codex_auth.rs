//! An opt-in, per-container snapshot of a file-backed ChatGPT login.
use std::path::Path;

use serde_json::{Value, json};
use tokio::fs;

use crate::{env::Vars, secrets::Resolved};

const AUTH_FILE: &str = "HARNESS_KANBAN_CODEX_AUTH_FILE";
const INVALID: &str =
    "expected a ChatGPT login in HARNESS_KANBAN_CODEX_AUTH_FILE; sign in with Codex on the runner host";

/// Called only for Docker Codex jobs, after resolving role references and before spawn.
pub async fn install(home: &Path, runner: &Vars, secrets: &mut Resolved) -> Result<(), String> {
    if secrets.vars.iter().any(|(name, _)| name == "CODEX_API_KEY") {
        return Ok(());
    }
    let (_, source) = runner
        .iter()
        .find(|(name, value)| name == AUTH_FILE && !value.is_empty())
        .ok_or(
            "Codex Docker jobs require HARNESS_KANBAN_CODEX_AUTH_FILE for ChatGPT or CODEX_API_KEY for API billing",
        )?;
    if secrets
        .vars
        .iter()
        .any(|(name, _)| name == "CODEX_HOME" || name == "CODEX_ACCESS_TOKEN" || name == "OPENAI_API_KEY")
    {
        return Err("remove conflicting Codex home or authentication variables from the role to use ChatGPT".into());
    }
    let bytes = fs::read(source)
        .await
        .map_err(|_| "cannot read HARNESS_KANBAN_CODEX_AUTH_FILE")?;
    let auth: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let tokens = &auth["tokens"];
    if auth["auth_mode"] != "chatgpt" || !auth["last_refresh"].is_string() {
        return Err(INVALID.into());
    }
    for key in ["id_token", "access_token", "account_id"] {
        secrets.hide(tokens[key].as_str().filter(|v| !v.trim().is_empty()).ok_or(INVALID)?);
    }
    // Never let a disposable container rotate the host's refresh token or inherit unrelated credentials.
    let snapshot = json!({
        "auth_mode": "chatgpt",
        "last_refresh": auth["last_refresh"],
        "tokens": {
            "id_token": tokens["id_token"],
            "access_token": tokens["access_token"],
            "account_id": tokens["account_id"],
            "refresh_token": ""
        }
    });
    write_private(home, snapshot.to_string().as_bytes())
        .await
        .map_err(|_| "cannot create the private Codex login in the job home".into())
}

async fn write_private(home: &Path, data: &[u8]) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let dir = home.join(".codex");
    #[cfg(not(unix))]
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let mut builder = fs::DirBuilder::new();
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        builder.mode(0o700);
        options.mode(0o600);
    }
    builder.create(&dir).await?;
    let mut file = options.write(true).create_new(true).open(dir.join("auth.json")).await?;
    file.write_all(data).await?;
    file.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn private_snapshot_masks_tokens_and_leaves_host_login_untouched() {
        let home = tempdir().unwrap();
        let host = tempdir().unwrap();
        let source = host.path().join("auth.json");
        let login = json!({
            "auth_mode":"chatgpt", "last_refresh":"2026-12-13T00:00:00Z",
            "OPENAI_API_KEY":"unrelated-key",
            "tokens":{"access_token":"sample-access","id_token":"e30.e30.x",
                      "account_id":"sample-account","refresh_token":"never-share"}
        })
        .to_string();
        fs::write(&source, &login).await.unwrap();
        let runner = vec![(AUTH_FILE.into(), source.clone().into_os_string())];
        let mut secrets = Resolved::default();
        install(home.path(), &runner, &mut secrets).await.unwrap();
        let target = home.path().join(".codex/auth.json");
        let text = fs::read_to_string(&target).await.unwrap();
        assert!(!text.contains("never-share") && !text.contains("unrelated-key"));
        assert!(text.contains("sample-access"));
        assert_eq!(secrets.mask("sample-access e30.e30.x sample-account"), "*** *** ***");
        assert!(secrets.vars.is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&target).await.unwrap().permissions().mode() & 0o077, 0);
        }
        assert!(install(home.path(), &runner, &mut secrets).await.is_err());
        assert_eq!(fs::read_to_string(source).await.unwrap(), login);
    }

    #[tokio::test]
    async fn missing_or_invalid_login_fails_closed_and_an_api_key_needs_no_file() {
        let home = tempdir().unwrap();
        let source = home.path().join("invalid");
        let runner = vec![(AUTH_FILE.into(), source.clone().into_os_string())];
        let mut secrets = Resolved::default();
        assert!(install(home.path(), &vec![], &mut secrets).await.is_err());
        assert!(install(home.path(), &runner, &mut secrets).await.is_err());
        for invalid in ["sensitive-data", r#"{"auth_mode":"apikey","OPENAI_API_KEY":"secret"}"#] {
            fs::write(&source, invalid).await.unwrap();
            assert_eq!(install(home.path(), &runner, &mut secrets).await.unwrap_err(), INVALID);
        }
        secrets.vars.push(("CODEX_API_KEY".into(), "test-key".into()));
        install(home.path(), &runner, &mut secrets).await.unwrap();
        assert!(!home.path().join(".codex").exists());
    }
}
