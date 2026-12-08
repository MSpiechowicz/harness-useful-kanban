//! The shared webhook machinery of the API forge adapters (design 10): verify the forge's signature over the raw
//! body with the configured secret, and read which PR the event is about. GitHub and Gitea sign with
//! `HMAC-SHA256(secret, body)` — GitHub as `X-Hub-Signature-256: sha256=<hex>`, Gitea as `X-Gitea-Signature: <hex>` —
//! and GitLab sends the secret itself as `X-Gitlab-Token`. The HMAC is computed here with `sha2`, so no extra
//! dependency signs the payloads, and the comparison is constant-time.

use axum::http::HeaderMap;
use sha2::{Digest, Sha256};

use super::{ForgeError, WebhookEvent};
use crate::project::ApiForgeProject;
use crate::secrets::{self, EnvLookup};

/// The resolved webhook secret, or the error saying why there is none: without a configured `webhook_secret` the
/// endpoint stays closed and polling is the only way to see approvals.
pub(super) fn resolve_secret(config: &ApiForgeProject, env: &EnvLookup) -> Result<String, ForgeError> {
    let reference = config
        .webhook_secret
        .as_ref()
        .ok_or_else(|| ForgeError("no `project.webhook_secret` configured; webhooks are off".to_owned()))?;

    secrets::resolve(reference, &|name| env(name)).map_err(ForgeError)
}

/// The value of a header, or the error naming it.
pub(super) fn header<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str, ForgeError> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ForgeError(format!("the webhook is missing the {name} header")))
}

/// `hex(HMAC-SHA256(secret, body))`, the signature GitHub and Gitea send.
pub(super) fn hmac_sha256_hex(secret: &[u8], body: &[u8]) -> String {
    // HMAC (RFC 2104) with SHA-256's 64-byte block size.
    let mut key = if secret.len() > 64 {
        Sha256::digest(secret).to_vec()
    } else {
        secret.to_vec()
    };
    key.resize(64, 0);

    let inner_pad: Vec<u8> = key.iter().map(|byte| byte ^ 0x36).collect();
    let outer_pad: Vec<u8> = key.iter().map(|byte| byte ^ 0x5c).collect();

    let mut inner = Sha256::new();
    inner.update(&inner_pad);
    inner.update(body);

    let mut outer = Sha256::new();
    outer.update(&outer_pad);
    outer.update(inner.finalize());

    hex(&outer.finalize())
}

/// True when both strings are equal, in time that does not depend on where they differ.
pub(super) fn eq_constant_time(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());

    a.len() == b.len() && a.iter().zip(b.iter()).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// Which pull request the event is about: GitHub and Gitea put it in `pull_request.number`, GitLab in
/// `object_attributes.iid`. Events that name no PR (a check run on a commit, say) still wake the poller.
pub(super) fn event_pr_number(body: &[u8]) -> Option<i64> {
    let parsed: serde_json::Value = serde_json::from_slice(body).ok()?;

    parsed
        .get("pull_request")
        .and_then(|pr| pr.get("number"))
        .and_then(|number| number.as_i64())
        .or_else(|| {
            parsed
                .get("object_attributes")
                .and_then(|attributes| attributes.get("iid"))
                .and_then(|number| number.as_i64())
        })
}

/// The event a verified webhook carried.
pub(super) fn event(body: &[u8]) -> WebhookEvent {
    WebhookEvent {
        pr_number: event_pr_number(body),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            use std::fmt::Write as _;
            write!(text, "{byte:02x}").expect("writing to a String cannot fail");
            text
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 2104 test case 2: key "Jefe", data "what do ya want for nothing?".
    #[test]
    fn hmac_sha256_matches_rfc_2104() {
        assert_eq!(
            hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn hmac_sha256_hashes_keys_longer_than_the_block_size() {
        let long_key = vec![b'k'; 100];
        // HMAC with a long key must not panic and must differ from the short-key answer.
        assert_ne!(hmac_sha256_hex(&long_key, b"body"), hmac_sha256_hex(b"k", b"body"));
    }

    #[test]
    fn constant_time_equality() {
        assert!(eq_constant_time("abc", "abc"));
        assert!(!eq_constant_time("abc", "abd"));
        assert!(!eq_constant_time("abc", "abcd"));
        assert!(!eq_constant_time("", "a"));
        assert!(eq_constant_time("", ""));
    }

    #[test]
    fn the_event_names_the_pr_in_either_shape() {
        assert_eq!(event_pr_number(br#"{"pull_request": {"number": 7}}"#), Some(7));
        assert_eq!(event_pr_number(br#"{"object_attributes": {"iid": 12}}"#), Some(12));
        assert_eq!(event_pr_number(br#"{"check_suite": {}}"#), None);
        assert_eq!(event_pr_number(b"not json"), None);
    }
}
