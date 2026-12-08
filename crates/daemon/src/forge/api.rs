//! The shared HTTP machinery of the API forge adapters: one authenticated JSON call against the forge's base URL.
//! GitHub authenticates with `Authorization: Bearer <token>`, Gitea with `Authorization: token <token>`; the resolved
//! token is sent only in that header and never stored or logged.

use serde::Deserialize;

use super::ForgeError;
use crate::project::ApiForgeProject;
use crate::secrets::{self, EnvLookup};

/// The `User-Agent` the adapters send.
pub(super) const USER_AGENT: &str = "harness-useful-kanban";

/// How a forge authenticates and which headers it wants.
#[derive(Debug, Clone, Copy)]
pub(super) enum ForgeStyle {
    /// `Authorization: Bearer <token>`, `Accept: application/vnd.github+json`, the API-version header.
    GitHub,
    /// `Authorization: token <token>`, plain JSON.
    Gitea,
    /// `PRIVATE-TOKEN: <token>`, plain JSON.
    GitLab,
}

impl ForgeStyle {
    /// The header name and value prefix the token goes into.
    fn auth(self) -> (&'static str, &'static str) {
        match self {
            Self::GitHub => ("Authorization", "Bearer"),
            Self::Gitea => ("Authorization", "token"),
            Self::GitLab => ("PRIVATE-TOKEN", ""),
        }
    }

    fn accept(self) -> &'static str {
        match self {
            Self::GitHub => "application/vnd.github+json",
            _ => "application/json",
        }
    }

    fn extra(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::GitHub => &[("X-GitHub-Api-Version", "2022-11-28")],
            _ => &[],
        }
    }
}

/// One forge API call context: the config pieces, cloned so boxed futures are `'static`.
pub(super) struct ApiCall {
    pub slug: String,
    pub api: String,
    token_ref: String,
    client: reqwest::Client,
    env: EnvLookup,
    style: ForgeStyle,
}

impl ApiCall {
    pub fn new(project: &ApiForgeProject, client: reqwest::Client, env: EnvLookup, style: ForgeStyle) -> Self {
        Self {
            slug: project.slug.clone(),
            api: project.api.clone(),
            token_ref: project.token.clone(),
            client,
            env,
            style,
        }
    }

    /// A shared client with the per-call timeout, built by the adapter.
    pub fn client(timeout: std::time::Duration) -> reqwest::Client {
        reqwest::Client::builder()
            .timeout(timeout)
            .user_agent(USER_AGENT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    }

    /// The resolved token for this call.
    pub fn token(&self) -> Result<String, ForgeError> {
        secrets::resolve(&self.token_ref, &|name| (self.env)(name)).map_err(ForgeError)
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.api)
    }

    pub fn request(&self, method: reqwest::Method, path: &str, token: &str) -> reqwest::RequestBuilder {
        let (header, prefix) = self.style.auth();
        let value = if prefix.is_empty() {
            token.to_owned()
        } else {
            format!("{prefix} {token}")
        };

        let mut request = self
            .client
            .request(method, self.url(path))
            .header(header, value)
            .header("Accept", self.style.accept());

        for (name, value) in self.style.extra() {
            request = request.header(*name, *value);
        }

        request
    }

    /// Sends the request and parses the JSON body; a non-success status is a [`ForgeError`] naming status and body.
    pub async fn send<T: for<'de> Deserialize<'de>>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<(reqwest::StatusCode, T), ForgeError> {
        let token = self.token()?;
        let mut request = self.request(method, path, &token);

        if let Some(body) = body {
            request = request.json(body);
        }

        let response = request
            .send()
            .await
            .map_err(|error| ForgeError(format!("forge API {path} failed: {error}")))?;

        let status = response.status();
        let text = response.text().await.unwrap_or_default();

        if !status.is_success() {
            return Err(ForgeError(format!(
                "forge API {path} answered {status}: {}",
                clip(&text)
            )));
        }

        let parsed = serde_json::from_str(&text)
            .map_err(|error| ForgeError(format!("forge API {path} answered a body that is not JSON: {error}")))?;

        Ok((status, parsed))
    }

    pub async fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, ForgeError> {
        self.send(reqwest::Method::GET, path, None).await.map(|(_, body)| body)
    }

    /// Sends and returns the raw response, for calls whose failure status is an outcome (the merge call).
    pub async fn send_raw(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<reqwest::Response, ForgeError> {
        let token = self.token()?;
        let mut request = self.request(method, path, &token);

        if let Some(body) = body {
            request = request.json(body);
        }

        request
            .send()
            .await
            .map_err(|error| ForgeError(format!("forge API {path} failed: {error}")))
    }
}

/// The first 200 characters of a response body, for an error message.
pub(super) fn clip(text: &str) -> String {
    text.chars().take(200).collect()
}
