//! The team database's URL. Two backends take one: `libsql://` / `https://` (plain `http://` only on this
//! machine: `localhost`, `127.0.0.1`, `[::1]`) and `postgres://` / `postgresql://`. Credentials never travel in
//! the URL: libSQL refuses a user, a password, a query or a fragment; PostgreSQL allows a query (`sslmode`, …)
//! and a bare `user@`, but never a password — the token / password goes in the `Authorization` header or the
//! connection's password field only. The same rules as harness-useful-memory's endpoint and libSQL parsers.

use super::conn::Error;

/// Hosts that may be reached without TLS (`host_of` strips the IPv6 brackets).
const LOOPBACK: [&str; 3] = ["localhost", "127.0.0.1", "::1"];

/// The URL's scheme, lowercased.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Libsql,
    Https,
    Http,
    Postgres,
}

impl Scheme {
    fn parse(scheme: &str) -> Option<Self> {
        match scheme.to_ascii_lowercase().as_str() {
            "libsql" => Some(Self::Libsql),
            "https" => Some(Self::Https),
            "http" => Some(Self::Http),
            "postgres" | "postgresql" => Some(Self::Postgres),
            _ => None,
        }
    }

    /// The scheme as shown to the user.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Libsql => "libsql",
            Self::Https => "https",
            Self::Http => "http",
            Self::Postgres => "postgres",
        }
    }
}

/// A validated team database URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    url: String,
    scheme: Scheme,
    host: String,
    user: Option<String>,
    /// TLS is expected for this URL (`http://` and loopback PostgreSQL excepted).
    secure: bool,
}

impl Endpoint {
    /// Parses and validates `raw`. The error never repeats the URL.
    pub fn parse(raw: &str) -> Result<Self, Error> {
        let invalid = |message: &str| Error::Config(message.to_owned());

        let raw = raw.trim();
        let Some((scheme_text, rest)) = raw.split_once("://") else {
            return Err(invalid(
                "the team database URL must start with libsql://, https://, postgres:// or http://",
            ));
        };
        let Some(scheme) = Scheme::parse(scheme_text) else {
            return Err(invalid(
                "the team database URL must start with libsql://, https://, postgres:// or http://",
            ));
        };

        if rest.contains('#') {
            return Err(invalid(
                "the team database URL must not carry a fragment; give the token separately",
            ));
        }

        let (authority, _path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        let query = rest.split_once('?').map(|(_, query)| query.to_owned());

        // libSQL URLs carry no query and no user at all; PostgreSQL URLs may carry a query and a bare user.
        if matches!(scheme, Scheme::Libsql | Scheme::Https | Scheme::Http)
            && (query.is_some() || authority.contains('@'))
        {
            return Err(invalid(
                "the team database URL must not carry a user, a password or a query; give the token separately",
            ));
        }
        let (userinfo, hostport) = match authority.split_once('@') {
            Some((userinfo, hostport)) => (Some(userinfo), hostport),
            None => (None, authority),
        };

        if scheme == Scheme::Postgres && userinfo.is_some_and(|userinfo| userinfo.contains(':')) {
            return Err(invalid(
                "the team database URL must not carry a password; give it via the token",
            ));
        }

        let user = userinfo.map(str::to_owned).filter(|user| !user.is_empty());

        let host = host_of(hostport)
            .map_err(|_| invalid("the team database URL has no valid host"))?
            .to_ascii_lowercase();

        if host.is_empty() {
            return Err(invalid("the team database URL has no host"));
        }

        let secure = match scheme {
            Scheme::Libsql | Scheme::Https | Scheme::Postgres => true,
            Scheme::Http => false,
        };

        if !secure && !LOOPBACK.contains(&host.as_str()) {
            return Err(invalid(
                "plain http:// is allowed only for localhost, 127.0.0.1 and [::1]; use libsql:// or https://",
            ));
        }

        Ok(Self {
            url: format!("{scheme_text}://{rest}"),
            scheme,
            host,
            user,
            secure,
        })
    }

    /// The URL to open, exactly as given (already validated to carry no password).
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn scheme(&self) -> Scheme {
        self.scheme
    }

    /// The user named in the URL (`user@host`), when there is one; the password never is.
    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }

    /// The URL as shown to the user: the path stays, the query goes (it may name files), and never a password —
    /// refused at parse time.
    pub fn display(&self) -> String {
        let rest = self.url.split_once("://").map(|(_, rest)| rest).unwrap_or(&self.url);
        let without_query = rest.split_once('?').map(|(before, _)| before).unwrap_or(rest);

        format!("{}://{}", self.scheme.as_str(), without_query)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    /// Every host of this URL is this machine.
    pub fn is_loopback(&self) -> bool {
        LOOPBACK.contains(&self.host.as_str())
    }

    pub fn secure(&self) -> bool {
        self.secure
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
    use super::{Endpoint, Scheme};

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
        assert!(
            Endpoint::parse("postgres://db/team").is_ok(),
            "postgres is its own backend"
        );
        assert!(Endpoint::parse("libsql://user:pw@db/team").is_err());
        assert!(Endpoint::parse("libsql://db/team?token=x").is_err());
        assert!(Endpoint::parse("libsql://db/team#frag").is_err());
        assert!(Endpoint::parse("libsql://").is_err());
    }

    #[test]
    fn postgres_urls_take_a_query_and_a_bare_user_but_never_a_password() {
        let endpoint = Endpoint::parse("postgres://kanban@db.example.com:5432/team?sslmode=require").unwrap();
        assert_eq!(endpoint.scheme(), Scheme::Postgres);
        assert_eq!(endpoint.user(), Some("kanban"));
        assert_eq!(endpoint.host(), "db.example.com");
        assert!(endpoint.secure());
        assert_eq!(
            endpoint.url(),
            "postgres://kanban@db.example.com:5432/team?sslmode=require"
        );
        assert_eq!(endpoint.display(), "postgres://kanban@db.example.com:5432/team");

        assert!(Endpoint::parse("postgresql://db.example.com/team").is_ok());
        assert!(
            Endpoint::parse("postgres://kanban:secret@db.example.com/team").is_err(),
            "no password in the URL"
        );
        assert!(Endpoint::parse("postgres://db.example.com/team#frag").is_err());
        assert!(Endpoint::parse("postgres://").is_err());
    }

    #[test]
    fn the_display_never_shows_credentials() {
        let endpoint = Endpoint::parse("libsql://db.example.com:8080/team").unwrap();
        assert_eq!(endpoint.display(), "libsql://db.example.com:8080/team");
        assert_eq!(endpoint.host(), "db.example.com");
    }
}
