//! The team database's URL: `libsql://` and `https://` go over TLS; plain `http://` is accepted only for the same
//! machine (`localhost`, `127.0.0.1`, `[::1]`). Credentials never travel in the URL: one with a user, a password,
//! a query or a fragment is refused, so the URL is safe to show and the token goes in the `Authorization` header
//! only. The same rules as harness-useful-memory's libSQL endpoint.

use super::conn::Error;

/// Hosts that may be reached without TLS (`host_of` strips the IPv6 brackets).
const LOOPBACK: [&str; 3] = ["localhost", "127.0.0.1", "::1"];

/// A validated libSQL URL: `libsql://host[:port][/path]` or `https://…` (`http://` only on loopback).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    url: String,
    host: String,
    secure: bool,
}

impl Endpoint {
    /// Parses and validates `raw`. The error never repeats the URL.
    pub fn parse(raw: &str) -> Result<Self, Error> {
        let invalid = |message: &str| Error::Remote(libsql::Error::ConnectionFailed(message.to_owned()));

        let raw = raw.trim();
        let Some((scheme, rest)) = raw.split_once("://") else {
            return Err(invalid(
                "the team database URL must start with libsql://, https:// or http://",
            ));
        };

        let secure = match scheme.to_ascii_lowercase().as_str() {
            "libsql" | "https" => true,
            "http" => false,
            _ => {
                return Err(invalid(
                    "the team database URL must start with libsql://, https:// or http://",
                ));
            }
        };

        if rest.contains(['?', '#']) {
            return Err(invalid(
                "the team database URL must not carry a query or a fragment; give the token separately",
            ));
        }

        let (authority, _path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));

        if authority.contains('@') {
            return Err(invalid(
                "the team database URL must not carry a user or a password; give the token separately",
            ));
        }

        let host = host_of(authority)
            .map_err(|_| invalid("the team database URL has no valid host"))?
            .to_ascii_lowercase();

        if host.is_empty() {
            return Err(invalid("the team database URL has no host"));
        }

        if !secure && !LOOPBACK.contains(&host.as_str()) {
            return Err(invalid(
                "plain http:// is allowed only for localhost, 127.0.0.1 and [::1]; use libsql:// or https://",
            ));
        }

        Ok(Self {
            url: format!("{scheme}://{rest}"),
            host,
            secure,
        })
    }

    /// The URL to open, exactly as given (already validated to carry no credentials).
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The URL as shown to the user: the credentials are refused at parse time, so this is the URL itself, but with
    /// the path kept — only the host is ever echoed in errors, never the full URL.
    pub fn display(&self) -> String {
        let scheme = if self.secure { "libsql" } else { "http" };
        let rest = self.url.split_once("://").map(|(_, rest)| rest).unwrap_or(&self.url);
        let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));

        format!("{scheme}://{authority}{path}")
    }

    pub fn host(&self) -> &str {
        &self.host
    }
}

/// The host of an authority (`host:port`, `[::1]:port`).
fn host_of(authority: &str) -> Result<&str, ()> {
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, _) = rest.split_once(']').ok_or(())?;

        return Ok(host);
    }

    Ok(authority.split_once(':').map_or(authority, |(host, _)| host))
}

#[cfg(test)]
mod tests {
    use super::Endpoint;

    #[test]
    fn libsql_and_https_urls_are_taken_and_http_only_on_loopback() {
        assert!(Endpoint::parse("libsql://db.example.com:8080/team").is_ok());
        assert!(Endpoint::parse("https://db.turso.io/team").is_ok());
        assert!(Endpoint::parse("http://127.0.0.1:8080").is_ok());
        assert!(Endpoint::parse("http://[::1]:8080").is_ok());

        assert!(
            Endpoint::parse("http://db.example.com").is_err(),
            "plain http off loopback"
        );
        assert!(Endpoint::parse("postgres://db/team").is_err());
        assert!(Endpoint::parse("libsql://user:pw@db/team").is_err());
        assert!(Endpoint::parse("libsql://db/team?token=x").is_err());
        assert!(Endpoint::parse("libsql://db/team#frag").is_err());
        assert!(Endpoint::parse("libsql://").is_err());
    }

    #[test]
    fn the_display_never_shows_credentials() {
        let endpoint = Endpoint::parse("libsql://db.example.com:8080/team").unwrap();
        assert_eq!(endpoint.display(), "libsql://db.example.com:8080/team");
        assert_eq!(endpoint.host(), "db.example.com");
    }
}
