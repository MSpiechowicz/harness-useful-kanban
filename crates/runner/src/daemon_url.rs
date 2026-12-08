//! The address of the daemon the runner connects to.
//!
//! The token travels in clear text until TLS is supported, so only `http://` on this machine is accepted.

use std::net::IpAddr;

/// The daemon's address when none is given.
pub const DEFAULT_URL: &str = "http://127.0.0.1:4327";

/// Why a `--daemon` address is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UrlError {
    #[error("the daemon address `{0}` must look like http://127.0.0.1:4327 (only http is supported until TLS is)")]
    Malformed(String),

    #[error(
        "the daemon address `{0}` is not on this machine; the token travels in clear text, so only a loopback address is allowed"
    )]
    NotLoopback(String),
}

/// A loopback host and port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonUrl {
    /// The host as it goes in a URL: IPv6 addresses keep their brackets.
    host: String,
    port: u16,
}

impl DaemonUrl {
    pub fn parse(text: &str) -> Result<Self, UrlError> {
        let malformed = || UrlError::Malformed(text.to_owned());

        let rest = text.strip_prefix("http://").ok_or_else(malformed)?;
        let (authority, path) = rest
            .split_once('/')
            .map_or((rest, ""), |(authority, path)| (authority, path));

        if !path.is_empty() || authority.is_empty() || authority.contains(['@', '?', '#']) {
            return Err(malformed());
        }

        let (host, port) = split_port(authority).ok_or_else(malformed)?;
        let port = match port {
            Some(port) => port.parse::<u16>().map_err(|_| malformed())?,
            None => 80,
        };

        let bare = host.trim_start_matches('[').trim_end_matches(']');
        let loopback =
            bare.eq_ignore_ascii_case("localhost") || bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());

        if !loopback {
            return Err(UrlError::NotLoopback(text.to_owned()));
        }

        Ok(Self {
            host: host.to_owned(),
            port,
        })
    }

    /// The WebSocket address of the runner endpoint.
    pub fn runner_url(&self) -> String {
        format!("ws://{}:{}/runner", self.host, self.port)
    }

    /// The HTTP address of the daemon, where the board's MCP server lives.
    pub fn http_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }
}

/// `host` and the port text of `host[:port]` or `[v6][:port]`.
fn split_port(authority: &str) -> Option<(&str, Option<&str>)> {
    if authority.starts_with('[') {
        let end = authority.find(']')?;
        let (host, after) = authority.split_at(end + 1);

        return match after {
            "" => Some((host, None)),
            _ => Some((host, Some(after.strip_prefix(':')?))),
        };
    }

    match authority.split_once(':') {
        Some((host, port)) if !host.is_empty() && !port.contains(':') => Some((host, Some(port))),
        Some(_) => None,
        None => Some((authority, None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner_url(text: &str) -> String {
        DaemonUrl::parse(text).unwrap().runner_url()
    }

    #[test]
    fn loopback_addresses_are_accepted() {
        assert_eq!(runner_url("http://127.0.0.1:4327"), "ws://127.0.0.1:4327/runner");
        assert_eq!(runner_url("http://localhost:9000/"), "ws://localhost:9000/runner");
        assert_eq!(runner_url("http://[::1]:4327"), "ws://[::1]:4327/runner");
        assert_eq!(runner_url("http://127.0.0.1"), "ws://127.0.0.1:80/runner");
        assert_eq!(runner_url("http://LocalHost:1"), "ws://LocalHost:1/runner");
    }

    #[test]
    fn the_http_url_keeps_the_host_and_port() {
        let url = DaemonUrl::parse("http://127.0.0.1:4327").unwrap();

        assert_eq!(url.http_url(), "http://127.0.0.1:4327");
        assert_eq!(DaemonUrl::parse("http://[::1]:9").unwrap().http_url(), "http://[::1]:9");
    }

    #[test]
    fn an_address_off_this_machine_is_refused() {
        for text in [
            "http://example.com:4327",
            "http://192.168.1.5:4327",
            "http://0.0.0.0:4327",
            "http://[2001:db8::1]:1",
        ] {
            assert_eq!(
                DaemonUrl::parse(text),
                Err(UrlError::NotLoopback(text.to_owned())),
                "{text}"
            );
        }
    }

    #[test]
    fn other_schemes_and_odd_shapes_are_refused() {
        for text in [
            "https://127.0.0.1:4327",
            "ws://127.0.0.1:4327",
            "127.0.0.1:4327",
            "http://",
            "http://127.0.0.1:99999",
            "http://127.0.0.1:x",
            "http://user@127.0.0.1:4327",
            "http://127.0.0.1:4327/api",
            "http://[::1",
        ] {
            assert_eq!(
                DaemonUrl::parse(text),
                Err(UrlError::Malformed(text.to_owned())),
                "{text}"
            );
        }
    }
}
