//! The team database's URL. Three backends take one: `libsql://` / `https://` (plain `http://` only on this
//! machine: `localhost`, `127.0.0.1`, `[::1]`), `postgres://` / `postgresql://` and `mongodb://` /
//! `mongodb+srv://`. Credentials never travel in the URL: libSQL refuses a user, a password, a query or a
//! fragment; PostgreSQL and MongoDB allow a query (`sslmode`, … resp. `tls`, `tlsCAFile`, `replicaSet`, …) and
//! a bare `user@`, but never a password — the token / password goes in the `Authorization` header, the
//! connection's password field or the driver's credential only. The same rules as harness-useful-memory's
//! endpoint and libSQL parsers.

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
    Mongo,
    MongoSrv,
}

impl Scheme {
    fn parse(scheme: &str) -> Option<Self> {
        match scheme.to_ascii_lowercase().as_str() {
            "libsql" => Some(Self::Libsql),
            "https" => Some(Self::Https),
            "http" => Some(Self::Http),
            "postgres" | "postgresql" => Some(Self::Postgres),
            "mongodb" => Some(Self::Mongo),
            "mongodb+srv" => Some(Self::MongoSrv),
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
            Self::Mongo => "mongodb",
            Self::MongoSrv => "mongodb+srv",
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
    /// The database the URL's path names (MongoDB only; `kanban` when the path is empty).
    database: String,
    /// TLS is expected for this URL (`http://` and loopback PostgreSQL / MongoDB excepted).
    secure: bool,
}

/// The database a MongoDB URL with an empty path uses.
pub const DEFAULT_MONGO_DATABASE: &str = "kanban";

impl Endpoint {
    /// Parses and validates `raw`. The error never repeats the URL.
    pub fn parse(raw: &str) -> Result<Self, Error> {
        let invalid = |message: &str| Error::Config(message.to_owned());
        let schemes = "libsql://, https://, http://, postgres://, mongodb:// or mongodb+srv://";

        let raw = raw.trim();
        let Some((scheme_text, rest)) = raw.split_once("://") else {
            return Err(invalid(&format!("the team database URL must start with {schemes}")));
        };
        let Some(scheme) = Scheme::parse(scheme_text) else {
            return Err(invalid(&format!("the team database URL must start with {schemes}")));
        };

        if rest.contains('#') {
            return Err(invalid(
                "the team database URL must not carry a fragment; give the token separately",
            ));
        }

        let (authority, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        let query = rest.split_once('?').map(|(_, query)| query.to_owned());

        // libSQL URLs carry no query and no user at all; the others may carry a query and a bare user.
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

        if matches!(scheme, Scheme::Postgres | Scheme::Mongo | Scheme::MongoSrv)
            && userinfo.is_some_and(|userinfo| userinfo.contains(':'))
        {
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

        // A percent-encoded path (`%2Ftmp%2F…sock`) is a Unix socket: it can only be on this machine.
        let socket = host.starts_with("%2f") || host.starts_with('/');
        let loopback = socket || LOOPBACK.contains(&host.as_str());

        let pairs = |query: &Option<String>| {
            query
                .as_deref()
                .unwrap_or("")
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .map(|(key, value)| (key.to_ascii_lowercase(), value.to_ascii_lowercase()))
                .collect::<Vec<_>>()
        };
        let query_pairs = pairs(&query);

        let secure = match scheme {
            Scheme::Libsql | Scheme::Https | Scheme::Postgres | Scheme::MongoSrv => true,
            Scheme::Http => false,
            Scheme::Mongo => query_pairs
                .iter()
                .any(|(key, value)| matches!(key.as_str(), "tls" | "ssl") && value == "true"),
        };

        if !secure && !loopback {
            return Err(match scheme {
                Scheme::Http => invalid(
                    "plain http:// is allowed only for localhost, 127.0.0.1 and [::1]; use libsql:// or https://",
                ),
                Scheme::Mongo => invalid(
                    "mongodb:// without tls=true is allowed only for localhost, 127.0.0.1, [::1] and Unix sockets; off this machine use mongodb+srv:// or tls=true",
                ),
                _ => unreachable!("the other schemes are always secure"),
            });
        }

        // Off this machine the certificate checks stay on; the insecure options are refused anywhere.
        if matches!(scheme, Scheme::Mongo | Scheme::MongoSrv) {
            for (key, value) in &query_pairs {
                let insecure = matches!(
                    key.as_str(),
                    "tlsinsecure" | "tlsallowinvalidcertificates" | "tlsallowinvalidhostnames"
                );
                if insecure && value == "true" && !loopback {
                    return Err(invalid(
                        "the team database URL must not switch TLS certificate checks off",
                    ));
                }
                if matches!(key.as_str(), "tls" | "ssl") && value == "false" && !loopback && scheme == Scheme::MongoSrv
                {
                    return Err(invalid("mongodb+srv:// always uses TLS"));
                }
            }
        }

        let database = match scheme {
            Scheme::Mongo | Scheme::MongoSrv => {
                // The query goes first: its values may hold a `/` (`tlsCAFile=/etc/ca.pem`).
                let without_query = path.split('?').next().unwrap_or("");
                let name = without_query.trim_start_matches('/').split('/').next().unwrap_or("");
                let name = percent_decode(name);

                if name.is_empty() {
                    DEFAULT_MONGO_DATABASE.to_owned()
                } else {
                    name
                }
            }
            _ => String::new(),
        };

        Ok(Self {
            url: format!("{scheme_text}://{rest}"),
            scheme,
            host,
            user,
            database,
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

    /// The database the URL's path names (MongoDB URLs; empty for the others).
    pub fn database(&self) -> &str {
        &self.database
    }

    /// Every host of this URL is this machine (a percent-encoded socket path counts).
    pub fn is_loopback(&self) -> bool {
        self.host.starts_with("%2f") || self.host.starts_with('/') || LOOPBACK.contains(&self.host.as_str())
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

/// Percent-decodes a URL path segment (a database name or a socket path); invalid escapes stay as they are.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(hi), Some(lo)) = (hex(bytes.get(index + 1)), hex(bytes.get(index + 2)))
        {
            out.push(hi * 16 + lo);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }

    String::from_utf8_lossy(&out).into_owned()
}

fn hex(digit: Option<&u8>) -> Option<u8> {
    let value = *digit?;

    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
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

    #[test]
    fn mongo_urls_take_a_query_a_bare_user_and_a_database_but_never_a_password() {
        let endpoint =
            Endpoint::parse("mongodb://kanban@db.example.com:27017/team?replicaSet=rs0&tls=true&tlsCAFile=/etc/ca.pem")
                .unwrap();
        assert_eq!(endpoint.scheme(), Scheme::Mongo);
        assert_eq!(endpoint.user(), Some("kanban"));
        assert_eq!(endpoint.host(), "db.example.com");
        assert_eq!(endpoint.database(), "team");
        assert!(endpoint.secure(), "tls=true makes the URL secure");
        assert_eq!(endpoint.display(), "mongodb://kanban@db.example.com:27017/team");

        // mongodb+srv:// is always TLS and needs no tls option; an empty path names the default database.
        let endpoint = Endpoint::parse("mongodb+srv://cluster.example.com").unwrap();
        assert_eq!(endpoint.scheme(), Scheme::MongoSrv);
        assert!(endpoint.secure());
        assert_eq!(endpoint.database(), "kanban");

        // Loopback needs no TLS; a Unix socket is this machine too.
        let endpoint = Endpoint::parse("mongodb://127.0.0.1:27017/kanban?directConnection=true").unwrap();
        assert!(!endpoint.secure());
        assert!(endpoint.is_loopback());
        let endpoint = Endpoint::parse("mongodb://%2Ftmp%2Fmongodb-27017.sock/kanban?tls=false").unwrap();
        assert!(endpoint.is_loopback());
        assert_eq!(endpoint.database(), "kanban");

        // Off loopback a plain mongodb:// is refused; so are passwords, fragments and insecure options.
        assert!(Endpoint::parse("mongodb://db.example.com:27017/team").is_err());
        assert!(Endpoint::parse("mongodb://db.example.com/team?tls=false").is_err());
        assert!(Endpoint::parse("mongodb://db.example.com/team?tlsAllowInvalidCertificates=true&tls=true").is_err());
        assert!(Endpoint::parse("mongodb://kanban:secret@db.example.com/team?tls=true").is_err());
        assert!(Endpoint::parse("mongodb://db.example.com/team?tls=true#frag").is_err());
        assert!(Endpoint::parse("mongodb+srv://db.example.com?tls=false").is_err());
        assert!(Endpoint::parse("mongodb://").is_err());
    }
}
