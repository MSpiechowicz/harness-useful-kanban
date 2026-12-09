//! The PostgreSQL team database driver (`postgres://` URLs, the "team databases" item of docs/backlog.md),
//! driven synchronously like the others: every call runs its future with `block_on` on the store's blocking
//! thread. The store's SQL is translated on the way in — `?N` becomes `$N` — so the store code itself is
//! backend-neutral.
//!
//! TLS policy: a server off this machine always gets TLS (`sslmode=disable` is refused, `prefer`/`allow` are
//! raised to `require`; rustls verifies the chain and the host name, so `require` behaves like libpq's
//! `verify-full`). On loopback (`localhost`, a loopback address, a Unix socket) the URL's `sslmode` is followed,
//! defaulting to plain text — same trust domain as the daemon's loopback HTTP. The roots are the platform's,
//! or the PEM file `sslrootcert` names. The password never travels in the URL.

use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use bytes::BytesMut;
use tokio_postgres::types::{IsNull, ToSql, Type};
use tokio_postgres::{Client, NoTls};

use super::conn::{Error, PgError, Row, Value, block_on};
use super::endpoint::Endpoint;

/// How long connecting may take when the URL sets no `connect_timeout`.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The `application_name` the server shows for these sessions, unless the URL names one.
const APPLICATION_NAME: &str = "harness-useful-kanban";

/// Translates the store's SQLite-style positional parameters to PostgreSQL's: `?1` → `$1`. The store's SQL
/// never puts a `?` in a string literal.
pub fn translate(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut rest = sql;

    while let Some(index) = rest.find('?') {
        out.push_str(&rest[..index]);
        let digits: String = rest[index + 1..].chars().take_while(|c| c.is_ascii_digit()).collect();

        if digits.is_empty() {
            out.push('?');
            rest = &rest[index + 1..];
        } else {
            out.push('$');
            out.push_str(&digits);
            rest = &rest[index + 1 + digits.len()..];
        }
    }

    out.push_str(rest);

    out
}

/// Binds our backend-neutral values as PostgreSQL parameters.
impl ToSql for Value {
    fn to_sql(&self, ty: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        match self {
            Self::Null => Option::<i32>::None.to_sql(ty, out),
            Self::Integer(value) => value.to_sql(ty, out),
            Self::Real(value) => value.to_sql(ty, out),
            Self::Text(value) => value.to_sql(ty, out),
            Self::Blob(value) => value.to_sql(ty, out),
        }
    }

    fn accepts(_ty: &Type) -> bool {
        // The schema mirrors the SQLite one column for column, so the value's own type is the column's.
        true
    }

    tokio_postgres::types::to_sql_checked!();
}

/// Reads one column of a PostgreSQL row as a backend-neutral [`Value`].
pub fn row_value(row: &tokio_postgres::Row, index: usize) -> Result<Value, Error> {
    let column = row
        .columns()
        .get(index)
        .ok_or_else(|| Error::Conversion(format!("no column at index {index}")))?;

    let ty = column.type_().clone();

    let value = match ty {
        Type::BOOL => match row
            .try_get::<_, Option<bool>>(index)
            .map_err(|e| Error::Postgres(PgError(e)))?
        {
            Some(value) => Value::Integer(i64::from(value)),
            None => Value::Null,
        },
        Type::INT2 => match row
            .try_get::<_, Option<i16>>(index)
            .map_err(|e| Error::Postgres(PgError(e)))?
        {
            Some(value) => Value::Integer(i64::from(value)),
            None => Value::Null,
        },
        Type::INT4 => match row
            .try_get::<_, Option<i32>>(index)
            .map_err(|e| Error::Postgres(PgError(e)))?
        {
            Some(value) => Value::Integer(i64::from(value)),
            None => Value::Null,
        },
        Type::INT8 => match row
            .try_get::<_, Option<i64>>(index)
            .map_err(|e| Error::Postgres(PgError(e)))?
        {
            Some(value) => Value::Integer(value),
            None => Value::Null,
        },
        Type::FLOAT4 => match row
            .try_get::<_, Option<f32>>(index)
            .map_err(|e| Error::Postgres(PgError(e)))?
        {
            Some(value) => Value::Real(f64::from(value)),
            None => Value::Null,
        },
        Type::FLOAT8 => match row
            .try_get::<_, Option<f64>>(index)
            .map_err(|e| Error::Postgres(PgError(e)))?
        {
            Some(value) => Value::Real(value),
            None => Value::Null,
        },
        Type::TEXT | Type::VARCHAR => match row
            .try_get::<_, Option<String>>(index)
            .map_err(|e| Error::Postgres(PgError(e)))?
        {
            Some(value) => Value::Text(value),
            None => Value::Null,
        },
        Type::BYTEA => match row
            .try_get::<_, Option<Vec<u8>>>(index)
            .map_err(|e| Error::Postgres(PgError(e)))?
        {
            Some(value) => Value::Blob(value),
            None => Value::Null,
        },
        other => return Err(Error::Conversion(format!("unsupported column type {other}"))),
    };

    Ok(value)
}

/// A PostgreSQL connection, driven synchronously (see the module docs).
pub struct PgConn {
    client: Arc<Client>,
    /// Rows affected by the last statement, for `changes()`.
    changes: Arc<AtomicU64>,
}

impl PgConn {
    pub fn execute(&self, sql: &str, values: &[Value]) -> Result<u64, Error> {
        let sql = translate(sql);
        let count = block_on(self.client.execute(&sql, &bindings(values))).map_err(|e| {
            tracing::error!(sql, error = %e, "pg execute failed");
            Error::from(e)
        })?;
        self.changes.store(count, Ordering::Relaxed);

        Ok(count)
    }

    pub fn execute_batch(&self, sql: &str) -> Result<(), Error> {
        // Migrations are plain DDL/DML, no parameters.
        Ok(block_on(self.client.batch_execute(sql))?)
    }

    pub fn prepare(&self, sql: &str) -> PgStatement {
        PgStatement {
            client: self.client.clone(),
            changes: Arc::clone(&self.changes),
            sql: translate(sql),
        }
    }

    pub fn query_row<T, F>(&self, sql: &str, values: &[Value], f: F) -> Result<T, Error>
    where
        F: FnOnce(&Row<'_>) -> Result<T, Error>,
    {
        let row = block_on(self.client.query_opt(&translate(sql), &bindings(values)))
            .map_err(|e| Error::Postgres(PgError(e)))?;

        match row {
            Some(row) => f(&Row::Postgres(row)),
            None => Err(Error::PostgresNoRows),
        }
    }

    /// PostgreSQL's `lastval()`: the identity value of the last insert in this session (0 before any, like
    /// SQLite's `last_insert_rowid()`).
    pub fn last_insert_rowid(&self) -> i64 {
        match block_on(self.client.query_one("SELECT lastval()", &[])) {
            Ok(row) => row.get::<_, i64>(0),
            // 55000: lastval is not yet defined in this session.
            Err(_) => 0,
        }
    }

    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }

    /// `BEGIN`, or PostgreSQL's equivalent of `BEGIN IMMEDIATE` — an advisory transaction lock, so concurrent
    /// writers serialize up front instead of failing on a deadlock later. The guard commits or rolls back on drop.
    pub fn transaction(&self, immediate: bool) -> Result<PgTx, Error> {
        let begin = if immediate {
            "BEGIN; SELECT pg_advisory_xact_lock(7265727107)" // "kanban" — one writer at a time
        } else {
            "BEGIN"
        };
        block_on(self.client.batch_execute(begin))?;

        Ok(PgTx {
            client: self.client.clone(),
            done: false,
        })
    }

    /// The schema version, kept in the `_schema` table (PostgreSQL has no `user_version` pragma).
    pub fn user_version(&self) -> Result<i64, Error> {
        let row = block_on(self.client.query_one("SELECT version FROM _schema WHERE id = 1", &[]))?;

        Ok(row.get(0))
    }

    pub fn set_user_version(&self, version: i64) -> Result<(), Error> {
        self.execute(
            "UPDATE _schema SET version = ?1 WHERE id = 1",
            &[Value::Integer(version)],
        )?;

        Ok(())
    }
}

/// `&[&dyn ToSql]` from our values.
fn bindings(values: &[Value]) -> Vec<&(dyn ToSql + Sync)> {
    values.iter().map(|value| value as &(dyn ToSql + Sync)).collect()
}

/// A prepared PostgreSQL statement (prepared lazily per call — the client caches by SQL text).
pub struct PgStatement {
    client: Arc<Client>,
    changes: Arc<AtomicU64>,
    sql: String,
}

impl PgStatement {
    pub fn query_row_map<T, F>(&mut self, values: &[Value], f: F) -> Result<T, Error>
    where
        F: FnOnce(&Row<'_>) -> Result<T, Error>,
    {
        let row =
            block_on(self.client.query_opt(&self.sql, &bindings(values))).map_err(|e| Error::Postgres(PgError(e)))?;

        match row {
            Some(row) => f(&Row::Postgres(row)),
            None => Err(Error::PostgresNoRows),
        }
    }

    pub fn query_map<T, F>(&mut self, values: &[Value], f: F) -> Result<std::vec::IntoIter<Result<T, Error>>, Error>
    where
        F: Fn(&Row<'_>) -> Result<T, Error>,
    {
        let rows = block_on(self.client.query(&self.sql, &bindings(values))).map_err(|e| {
            tracing::error!(sql = self.sql, error = %e, "pg query failed");
            Error::from(e)
        })?;
        let mut out = Vec::with_capacity(rows.len());

        for row in rows {
            out.push(f(&Row::Postgres(row)));
        }

        Ok(out.into_iter())
    }

    pub fn execute(&mut self, values: &[Value]) -> Result<u64, Error> {
        let count = block_on(self.client.execute(&self.sql, &bindings(values)))?;
        self.changes.store(count, Ordering::Relaxed);

        Ok(count)
    }
}

/// An open PostgreSQL transaction on the shared client: statements run on it, `COMMIT` on [`PgTx::commit`],
/// `ROLLBACK` when dropped unfinished.
pub struct PgTx {
    client: Arc<Client>,
    done: bool,
}

impl PgTx {
    pub fn commit(mut self) -> Result<(), Error> {
        self.done = true;
        Ok(block_on(self.client.batch_execute("COMMIT"))?)
    }
}

impl Drop for PgTx {
    fn drop(&mut self) {
        if !self.done
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            let _ = handle.block_on(self.client.batch_execute("ROLLBACK"));
        }
    }
}

/// Connects to the team database described by `endpoint` (`password` is the token, never from the URL).
/// Async; drive it with [`block_on`] on a blocking thread — see [`connect_blocking`].
pub async fn connect(endpoint: &Endpoint, password: Option<&str>) -> Result<PgConn, Error> {
    let (base, query) = split_query(endpoint.url());
    let mut config = tokio_postgres::Config::from_str(&base)?;

    if config.get_user().is_none() {
        let user = endpoint
            .user()
            .map(str::to_owned)
            .or_else(|| std::env::var("PGUSER").ok().filter(|v| !v.is_empty()))
            .or_else(|| std::env::var("USER").ok().filter(|v| !v.is_empty()))
            .unwrap_or_else(|| "postgres".to_owned());
        config.user(&user);
    }

    if let Some(password) = password.filter(|p| !p.is_empty()) {
        config.password(password);
    }

    if config.get_application_name().is_none() {
        config.application_name(APPLICATION_NAME);
    }

    if config.get_connect_timeout().is_none() {
        config.connect_timeout(CONNECT_TIMEOUT);
    }

    // TLS policy: off this machine always TLS; on loopback follow sslmode, plain by default.
    let local = config.get_hosts().iter().all(|host| match host {
        tokio_postgres::config::Host::Tcp(host) => {
            host == "localhost"
                || host
                    .parse::<std::net::IpAddr>()
                    .map(|ip| ip.is_loopback())
                    .unwrap_or(false)
        }
        // Unix sockets exist only on Unix; on Windows a URL can only name a TCP host.
        #[cfg(unix)]
        tokio_postgres::config::Host::Unix(_) => true,
        #[cfg(not(unix))]
        _ => true,
    }) || endpoint.is_loopback();

    let sslmode = query
        .iter()
        .find(|(key, _)| key == "sslmode")
        .map(|(_, value)| value.as_str());
    let use_tls = match sslmode {
        Some("disable") if local => false,
        Some("disable") => {
            return Err(Error::Config(
                "sslmode=disable is only allowed for a server on this machine; the team database needs TLS".to_owned(),
            ));
        }
        Some("require") | Some("verify-ca") | Some("verify-full") => true,
        Some("prefer") | Some("allow") | None if local => false,
        Some("prefer") | Some("allow") | None => true,
        Some(other) => {
            return Err(Error::Config(format!(
                "sslmode={other} is not supported; use disable (local servers only), prefer, require, verify-ca or verify-full"
            )));
        }
    };

    if use_tls {
        let tls = tls_config(&query)?;
        let connector = tokio_postgres_rustls::MakeRustlsConnect::new(tls);
        config.ssl_mode(tokio_postgres::config::SslMode::Require);
        let (client, connection) = config.connect(connector).await?;
        tokio::spawn(async move {
            if let Err(error) = connection.await {
                tracing::warn!("the postgresql connection ended with an error: {error}");
            }
        });

        Ok(PgConn {
            client: Arc::new(client),
            changes: Arc::new(AtomicU64::new(0)),
        })
    } else {
        config.ssl_mode(tokio_postgres::config::SslMode::Disable);
        let (client, connection) = config.connect(NoTls).await?;
        tokio::spawn(async move {
            if let Err(error) = connection.await {
                tracing::warn!("the postgresql connection ended with an error: {error}");
            }
        });

        Ok(PgConn {
            client: Arc::new(client),
            changes: Arc::new(AtomicU64::new(0)),
        })
    }
}

/// Connects on the current runtime's blocking thread.
pub fn connect_blocking(endpoint: &Endpoint, password: Option<&str>) -> Result<PgConn, Error> {
    block_on(connect(endpoint, password))
}

/// Splits the query off a URL: `(base, [(key, value)])`. The values are never secrets — the password is
/// refused at parse time.
fn split_query(url: &str) -> (String, Vec<(String, String)>) {
    let Some((base, query)) = url.split_once('?') else {
        return (url.to_owned(), Vec::new());
    };

    let params = query
        .split('&')
        .filter_map(|pair| {
            pair.split_once('=')
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
        })
        .collect();

    (base.to_owned(), params)
}

/// The rustls client configuration: ring provider, the platform's roots or the `sslrootcert` PEM file.
fn tls_config(query: &[(String, String)]) -> Result<rustls::ClientConfig, Error> {
    let mut roots = rustls::RootCertStore::empty();

    if let Some((_, path)) = query.iter().find(|(key, _)| key == "sslrootcert") {
        let pem =
            std::fs::read(path).map_err(|error| Error::Config(format!("cannot read sslrootcert {path}: {error}")))?;
        let certs: Vec<_> = rustls_pemfile::certs(&mut &pem[..])
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| Error::Config(format!("sslrootcert {path} is not valid PEM: {error}")))?;

        for cert in certs {
            roots
                .add(cert)
                .map_err(|error| Error::Config(format!("sslrootcert {path} holds an invalid certificate: {error}")))?;
        }
    } else {
        let loaded = rustls_native_certs::load_native_certs();

        for cert in loaded.certs {
            roots
                .add(cert)
                .map_err(|error| Error::Config(format!("a platform root certificate is invalid: {error}")))?;
        }
    }

    #[allow(deprecated)] // ring has no post-quantum KEX; the platform roots still verify chain and host
    let provider = rustls::crypto::ring::default_provider();

    Ok(rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|error| Error::Config(format!("cannot build the TLS configuration: {error}")))?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

#[cfg(test)]
mod tests {
    use super::translate;

    #[test]
    fn positional_parameters_become_dollar_parameters() {
        assert_eq!(translate("SELECT ?1, ?2"), "SELECT $1, $2");
        assert_eq!(
            translate("INSERT INTO t (a, b) VALUES (?1, ?2) ON CONFLICT (a) DO UPDATE SET b = ?3 WHERE id = ?12"),
            "INSERT INTO t (a, b) VALUES ($1, $2) ON CONFLICT (a) DO UPDATE SET b = $3 WHERE id = $12"
        );
        assert_eq!(translate("SELECT '?' , x FROM t"), "SELECT '?' , x FROM t");
        assert_eq!(translate("SELECT * FROM t"), "SELECT * FROM t");
    }
}
