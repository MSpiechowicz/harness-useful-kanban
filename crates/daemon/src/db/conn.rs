//! One connection type for both board-store backends: a local SQLite file on rusqlite (the default) and a remote
//! libSQL team database (`libsql://`, the "team databases" item of docs/backlog.md). The store code speaks the
//! rusqlite-shaped API below regardless of the backend; remote calls are driven with `Handle::block_on` inside the
//! store's blocking thread, so the store itself stays synchronous.

use std::ops::Deref;
use std::time::Duration;

/// Builds positional parameters as a tuple of references — the one shape both drivers accept, and it
/// borrows the arguments instead of moving them. `params![a, b]`, `params![]`.
#[macro_export]
macro_rules! params {
    () => {
        ()
    };
    ($($param:expr),+ $(,)?) => {
        ($(&$param,)+)
    };
}

pub use rusqlite::TransactionBehavior;

/// A database value, backend-neutral.
#[derive(Debug, Clone)]
pub enum Value {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<u32> for Value {
    fn from(value: u32) -> Self {
        Self::Integer(i64::from(value))
    }
}

impl From<u64> for Value {
    fn from(value: u64) -> Self {
        Self::Integer(value as i64)
    }
}

impl From<usize> for Value {
    fn from(value: usize) -> Self {
        Self::Integer(value as i64)
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Integer(i64::from(value))
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Real(value)
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<Vec<u8>> for Value {
    fn from(value: Vec<u8>) -> Self {
        Self::Blob(value)
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Null, Into::into)
    }
}

/// Borrowed parameters (`params!` takes references): `&T` converts by cloning the pointee.
impl<T: Into<Value> + Clone> From<&T> for Value {
    fn from(value: &T) -> Self {
        value.clone().into()
    }
}

impl Value {
    fn to_local(&self) -> rusqlite::types::Value {
        match self {
            Self::Null => rusqlite::types::Value::Null,
            Self::Integer(integer) => rusqlite::types::Value::Integer(*integer),
            Self::Real(real) => rusqlite::types::Value::Real(*real),
            Self::Text(text) => rusqlite::types::Value::Text(text.clone()),
            Self::Blob(blob) => rusqlite::types::Value::Blob(blob.clone()),
        }
    }

    fn to_remote(&self) -> libsql::Value {
        match self {
            Self::Null => libsql::Value::Null,
            Self::Integer(integer) => libsql::Value::Integer(*integer),
            Self::Real(real) => libsql::Value::Real(*real),
            Self::Text(text) => libsql::Value::Text(text.clone()),
            Self::Blob(blob) => libsql::Value::Blob(blob.clone()),
        }
    }
}

/// Positional parameters, as a tuple of anything convertible to a [`Value`].
pub trait DbParams {
    fn into_values(self) -> Vec<Value>;
}

impl<T: Into<Value>, const N: usize> DbParams for [T; N] {
    fn into_values(self) -> Vec<Value> {
        self.into_iter().map(Into::into).collect()
    }
}

impl DbParams for () {
    fn into_values(self) -> Vec<Value> {
        Vec::new()
    }
}

macro_rules! impl_db_params {
    ($($name:ident),+) => {
        #[allow(non_snake_case)]
        impl<$($name: Into<Value>),+> DbParams for ($($name,)+) {
            fn into_values(self) -> Vec<Value> {
                let ($($name,)+) = self;
                vec![$($name.into(),)+]
            }
        }
    };
}

impl_db_params!(A);
impl_db_params!(A, B);
impl_db_params!(A, B, C);
impl_db_params!(A, B, C, D);
impl_db_params!(A, B, C, D, E);
impl_db_params!(A, B, C, D, E, F);
impl_db_params!(A, B, C, D, E, F, G);
impl_db_params!(A, B, C, D, E, F, G, H);
impl_db_params!(A, B, C, D, E, F, G, H, I);
impl_db_params!(A, B, C, D, E, F, G, H, I, J);
impl_db_params!(A, B, C, D, E, F, G, H, I, J, K);
impl_db_params!(A, B, C, D, E, F, G, H, I, J, K, L);
impl_db_params!(A, B, C, D, E, F, G, H, I, J, K, L, M);
impl_db_params!(A, B, C, D, E, F, G, H, I, J, K, L, M, N);
impl_db_params!(A, B, C, D, E, F, G, H, I, J, K, L, M, N, O);
impl_db_params!(A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P);
impl_db_params!(A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q);

/// A driver result.
pub type Result<T> = std::result::Result<T, Error>;

/// A driver error, from either backend.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("local database error: {0}")]
    Local(#[from] rusqlite::Error),

    #[error("team database error: {0}")]
    Remote(#[from] libsql::Error),

    #[error("postgresql error: {0}")]
    Postgres(#[from] PgError),

    #[error("postgresql: the query returned no rows")]
    PostgresNoRows,

    #[error("team database URL error: {0}")]
    Config(String),

    #[error("value conversion failure: {0}")]
    Conversion(String),
}

/// A PostgreSQL driver error. Its `Display` unwraps server errors — tokio-postgres's own says just "db error"
/// for those — while the code stays available for [`Error::is_constraint`].
#[derive(Debug)]
pub struct PgError(pub tokio_postgres::Error);

impl std::fmt::Display for PgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0.as_db_error() {
            Some(db_error) => write!(f, "{db_error}"),
            None => write!(f, "{}", self.0),
        }
    }
}

impl std::error::Error for PgError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

impl From<tokio_postgres::Error> for PgError {
    fn from(error: tokio_postgres::Error) -> Self {
        Self(error)
    }
}

impl From<tokio_postgres::Error> for Error {
    fn from(error: tokio_postgres::Error) -> Self {
        Self::Postgres(PgError(error))
    }
}

impl Error {
    /// True for a constraint violation (UNIQUE, CHECK, …), on any driver.
    pub fn is_constraint(&self) -> bool {
        match self {
            Self::Local(rusqlite::Error::SqliteFailure(code, _)) => {
                code.code == rusqlite::ErrorCode::ConstraintViolation
            }
            Self::Remote(libsql::Error::SqliteFailure(code, _)) => *code == 19, // SQLITE_CONSTRAINT
            Self::Postgres(error) => error
                .0
                .as_db_error()
                .is_some_and(|db| matches!(db.code().code(), "23502" | "23503" | "23505" | "23514")),
            _ => false,
        }
    }

    /// True when a query returned no rows (for [`OptionalExtension`]).
    fn is_no_rows(&self) -> bool {
        matches!(
            self,
            Self::Local(rusqlite::Error::QueryReturnedNoRows)
                | Self::Remote(libsql::Error::QueryReturnedNoRows)
                | Self::PostgresNoRows
        )
    }
}

/// `Result::optional`: `Ok(None)` instead of a no-rows error.
pub trait OptionalExtension<T> {
    fn optional(self) -> Result<Option<T>>;
}

impl<T> OptionalExtension<T> for Result<T> {
    fn optional(self) -> Result<Option<T>> {
        match self {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.is_no_rows() => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// A type that can be read from a [`Value`].
pub trait FromDbValue: Sized {
    fn from_db_value(value: Value) -> Result<Self>;
}

fn wrong_type(value: &Value, expected: &str) -> Error {
    Error::Local(rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Blob,
        format!("expected {expected}, got {value:?}").into(),
    ))
}

impl FromDbValue for Value {
    fn from_db_value(value: Value) -> Result<Self> {
        Ok(value)
    }
}

impl FromDbValue for i64 {
    fn from_db_value(value: Value) -> Result<Self> {
        match value {
            Value::Integer(integer) => Ok(integer),
            other => Err(wrong_type(&other, "integer")),
        }
    }
}

impl FromDbValue for String {
    fn from_db_value(value: Value) -> Result<Self> {
        match value {
            Value::Text(text) => Ok(text),
            other => Err(wrong_type(&other, "text")),
        }
    }
}

impl FromDbValue for Vec<u8> {
    fn from_db_value(value: Value) -> Result<Self> {
        match value {
            Value::Blob(blob) => Ok(blob),
            other => Err(wrong_type(&other, "blob")),
        }
    }
}

impl FromDbValue for u32 {
    fn from_db_value(value: Value) -> Result<Self> {
        match value {
            Value::Integer(integer) => u32::try_from(integer).map_err(|_| wrong_type(&value, "u32")),
            other => Err(wrong_type(&other, "integer")),
        }
    }
}

impl FromDbValue for u64 {
    fn from_db_value(value: Value) -> Result<Self> {
        match value {
            Value::Integer(integer) => u64::try_from(integer).map_err(|_| wrong_type(&value, "u64")),
            other => Err(wrong_type(&other, "integer")),
        }
    }
}

impl FromDbValue for usize {
    fn from_db_value(value: Value) -> Result<Self> {
        match value {
            Value::Integer(integer) => usize::try_from(integer).map_err(|_| wrong_type(&value, "usize")),
            other => Err(wrong_type(&other, "integer")),
        }
    }
}

impl FromDbValue for bool {
    fn from_db_value(value: Value) -> Result<Self> {
        match value {
            Value::Integer(integer) => Ok(integer != 0),
            other => Err(wrong_type(&other, "integer")),
        }
    }
}

impl<T: FromDbValue> FromDbValue for Option<T> {
    fn from_db_value(value: Value) -> Result<Self> {
        match value {
            Value::Null => Ok(None),
            other => T::from_db_value(other).map(Some),
        }
    }
}

/// A row, from any driver.
pub enum Row<'a> {
    Local(&'a rusqlite::Row<'a>),
    Remote(libsql::Row),
    Postgres(tokio_postgres::Row),
}

impl Row<'_> {
    /// Reads the column at `index` (0-based).
    pub fn get<T: FromDbValue>(&self, index: usize) -> Result<T> {
        let value = match self {
            Self::Local(row) => {
                let value: rusqlite::types::Value = row.get(index).map_err(Error::Local)?;

                match value {
                    rusqlite::types::Value::Null => Value::Null,
                    rusqlite::types::Value::Integer(integer) => Value::Integer(integer),
                    rusqlite::types::Value::Real(real) => Value::Real(real),
                    rusqlite::types::Value::Text(text) => Value::Text(text),
                    rusqlite::types::Value::Blob(blob) => Value::Blob(blob),
                }
            }
            Self::Remote(row) => {
                let value = row.get::<libsql::Value>(index as i32).map_err(Error::Remote)?;

                match value {
                    libsql::Value::Null => Value::Null,
                    libsql::Value::Integer(integer) => Value::Integer(integer),
                    libsql::Value::Real(real) => Value::Real(real),
                    libsql::Value::Text(text) => Value::Text(text),
                    libsql::Value::Blob(blob) => Value::Blob(blob),
                }
            }
            Self::Postgres(row) => super::pg::row_value(row, index)?,
        };

        T::from_db_value(value)
    }
}

/// Runs `future` on the current runtime. Only ever called from the store's `spawn_blocking` thread (where
/// `Handle::block_on` is allowed); the remote connection's background tasks live on the runtime that created it.
pub(crate) fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Handle::current().block_on(future)
}

fn local_params(values: &[Value]) -> Vec<rusqlite::types::Value> {
    values.iter().map(Value::to_local).collect()
}

fn remote_params(values: Vec<Value>) -> libsql::params::Params {
    libsql::params::Params::Positional(values.iter().map(Value::to_remote).collect())
}

/// The connection, over any backend.
pub enum Connection {
    Local(rusqlite::Connection),
    Remote(libsql::Connection),
    Postgres(super::pg::PgConn),
}

impl Connection {
    pub fn execute<P: DbParams>(&self, sql: &str, params: P) -> Result<u64> {
        let values = params.into_values();

        match self {
            Self::Local(conn) => Ok(conn.execute(sql, rusqlite::params_from_iter(local_params(&values)))? as u64),
            Self::Remote(conn) => Ok(block_on(conn.execute(sql, remote_params(values)))?),
            Self::Postgres(conn) => conn.execute(sql, &values),
        }
    }

    pub fn execute_batch(&self, sql: &str) -> Result<()> {
        match self {
            Self::Local(conn) => Ok(conn.execute_batch(sql)?),
            Self::Remote(conn) => {
                block_on(conn.execute_batch(sql))?;

                Ok(())
            }
            Self::Postgres(conn) => conn.execute_batch(sql),
        }
    }

    pub fn prepare(&self, sql: &str) -> Result<Statement<'_>> {
        match self {
            Self::Local(conn) => Ok(Statement::Local(conn.prepare(sql)?)),
            Self::Remote(conn) => Ok(Statement::Remote(block_on(conn.prepare(sql))?)),
            Self::Postgres(conn) => Ok(Statement::Postgres(conn.prepare(sql))),
        }
    }

    /// `query_row` with a row-mapping closure, as rusqlite has it.
    pub fn query_row<T, P: DbParams, F>(&self, sql: &str, params: P, f: F) -> Result<T>
    where
        F: FnOnce(&Row<'_>) -> Result<T>,
    {
        let mut statement = self.prepare(sql)?;

        statement.query_row_map(params, f)
    }

    pub fn transaction_with_behavior(&self, behavior: TransactionBehavior) -> Result<Transaction<'_>> {
        match self {
            Self::Local(conn) => Ok(Transaction {
                // `new_unchecked` takes `&Connection`; the store serializes access
                // to a single connection inside `spawn_blocking`, so nested
                // transactions cannot occur here.
                inner: TxInner::Local(rusqlite::Transaction::new_unchecked(conn, behavior)?),
                target: TxTarget::Shared(self),
            }),
            Self::Remote(conn) => {
                let remote_behavior = match behavior {
                    TransactionBehavior::Deferred => libsql::TransactionBehavior::Deferred,
                    TransactionBehavior::Immediate => libsql::TransactionBehavior::Immediate,
                    TransactionBehavior::Exclusive => libsql::TransactionBehavior::Exclusive,
                    _ => libsql::TransactionBehavior::Deferred,
                };
                let transaction = block_on(conn.transaction_with_behavior(remote_behavior))?;

                // Statements on the transaction must run on the transaction's own connection (its hrana
                // stream), not the shared one — dereferencing libsql's `Transaction` gives exactly that.
                let target = Connection::Remote(transaction.deref().clone());

                Ok(Transaction {
                    inner: TxInner::Remote(transaction),
                    target: TxTarget::Owned(target),
                })
            }
            Self::Postgres(conn) => Ok(Transaction {
                inner: TxInner::Postgres(conn.transaction(matches!(behavior, TransactionBehavior::Immediate))?),
                // Statements on the transaction run on the same client — it is inside the open transaction.
                target: TxTarget::Shared(self),
            }),
        }
    }

    pub fn last_insert_rowid(&self) -> i64 {
        match self {
            Self::Local(conn) => conn.last_insert_rowid(),
            Self::Remote(conn) => conn.last_insert_rowid(),
            Self::Postgres(conn) => conn.last_insert_rowid(),
        }
    }

    pub fn changes(&self) -> u64 {
        match self {
            Self::Local(conn) => conn.changes(),
            Self::Remote(conn) => conn.changes(),
            Self::Postgres(conn) => conn.changes(),
        }
    }

    pub fn busy_timeout(&self, timeout: Duration) -> Result<()> {
        match self {
            Self::Local(conn) => Ok(conn.busy_timeout(timeout)?),
            Self::Remote(conn) => Ok(conn.busy_timeout(timeout)?),
            // PostgreSQL has no busy timeout; the connect timeout covers the dial.
            Self::Postgres(_) => Ok(()),
        }
    }

    /// `PRAGMA name = value`. On the remote backend it runs as a plain statement (sqld supports `user_version`).
    pub fn pragma_update<V: ToPragmaValue>(&self, name: &str, value: V) -> Result<()> {
        match self {
            Self::Local(conn) => Ok(conn.pragma_update(None, name, value.to_pragma())?),
            Self::Remote(conn) => {
                let sql = format!("PRAGMA {name} = {}", value.to_sql_literal());
                block_on(conn.execute(&sql, ())).map_err(Error::Remote)?;

                Ok(())
            }
            Self::Postgres(conn) => {
                if name == "user_version" {
                    let version = match value.to_pragma() {
                        rusqlite::types::Value::Integer(version) => version,
                        other => {
                            return Err(Error::Conversion(format!(
                                "user_version must be an integer, got {other:?}"
                            )));
                        }
                    };
                    conn.set_user_version(version)?;
                }

                // The other pragmas (journal mode, foreign keys, …) are SQLite's; PostgreSQL manages them itself.
                Ok(())
            }
        }
    }

    /// `PRAGMA name = value`, checking the returned row (local backend).
    pub fn pragma_update_and_check<V, T, F>(&self, name: &str, value: V, check: F) -> Result<()>
    where
        V: ToPragmaValue,
        T: rusqlite::types::FromSql,
        F: FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
    {
        match self {
            Self::Local(conn) => {
                conn.pragma_update_and_check(None, name, value.to_pragma(), check)?;

                Ok(())
            }
            Self::Remote(_) | Self::Postgres(_) => Ok(()),
        }
    }

    /// Reads `PRAGMA name` through `f` (used for `user_version` in migrations; works on both backends).
    pub fn pragma_query_value<T: FromDbValue, F>(&self, name: &str, f: F) -> Result<T>
    where
        F: FnOnce(&Row<'_>) -> Result<T>,
    {
        match self {
            Self::Postgres(_) if name == "user_version" => {
                self.query_row("SELECT version FROM _schema WHERE id = 1", (), f)
            }
            Self::Postgres(_) => Err(Error::Conversion(format!("no pragma {name} on postgresql"))),
            _ => self.query_row(&format!("PRAGMA {name}"), (), f),
        }
    }
}

/// A pragma value (text or integer).
pub trait ToPragmaValue {
    fn to_pragma(self) -> rusqlite::types::Value;
    /// The value as a SQL literal, for the remote backend's plain-statement pragmas.
    fn to_sql_literal(self) -> String;
}

impl ToPragmaValue for &str {
    fn to_pragma(self) -> rusqlite::types::Value {
        rusqlite::types::Value::Text(self.to_owned())
    }

    fn to_sql_literal(self) -> String {
        format!("'{}'", self.replace('\'', "''"))
    }
}

impl ToPragmaValue for i64 {
    fn to_pragma(self) -> rusqlite::types::Value {
        rusqlite::types::Value::Integer(self)
    }

    fn to_sql_literal(self) -> String {
        self.to_string()
    }
}

/// A prepared statement, over any backend.
pub enum Statement<'a> {
    Local(rusqlite::Statement<'a>),
    Remote(libsql::Statement),
    Postgres(super::pg::PgStatement),
}

impl<'a> Statement<'a> {
    /// One row mapped by `f`; errors when there is none (as rusqlite's `Statement::query_row`).
    pub fn query_row_map<T, P: DbParams, F>(&mut self, params: P, f: F) -> Result<T>
    where
        F: FnOnce(&Row<'_>) -> Result<T>,
    {
        let values = params.into_values();

        match self {
            Self::Local(statement) => {
                let mut rows = statement
                    .query(rusqlite::params_from_iter(local_params(&values)))
                    .map_err(Error::Local)?;

                match rows.next() {
                    Ok(Some(row)) => f(&Row::Local(row)),
                    Ok(None) => Err(Error::Local(rusqlite::Error::QueryReturnedNoRows)),
                    Err(error) => Err(Error::Local(error)),
                }
            }
            Self::Remote(statement) => {
                let row = block_on(statement.query_row(remote_params(values))).map_err(Error::Remote)?;

                f(&Row::Remote(row))
            }
            Self::Postgres(statement) => statement.query_row_map(&values, f),
        }
    }

    /// Maps every row with `f`, eagerly, as an iterator of results (like rusqlite's `query_map`).
    pub fn query_map<T, P: DbParams, F>(&mut self, params: P, f: F) -> Result<std::vec::IntoIter<Result<T>>>
    where
        F: Fn(&Row<'_>) -> Result<T>,
    {
        let values = params.into_values();

        match self {
            Self::Local(statement) => {
                let mut rows = statement
                    .query(rusqlite::params_from_iter(local_params(&values)))
                    .map_err(Error::Local)?;
                let mut out = Vec::new();

                loop {
                    match rows.next() {
                        Ok(Some(row)) => out.push(f(&Row::Local(row))),
                        Ok(None) => break,
                        Err(error) => return Err(Error::Local(error)),
                    }
                }

                Ok(out.into_iter())
            }
            Self::Remote(statement) => {
                let mut rows = block_on(statement.query(remote_params(values)))?;
                let mut out = Vec::new();

                loop {
                    match block_on(rows.next()) {
                        Ok(Some(row)) => out.push(f(&Row::Remote(row))),
                        Ok(None) => break,
                        Err(error) => return Err(Error::Remote(error)),
                    }
                }

                Ok(out.into_iter())
            }
            Self::Postgres(statement) => statement.query_map(&values, f),
        }
    }

    pub fn execute<P: DbParams>(&mut self, params: P) -> Result<u64> {
        let values = params.into_values();

        match self {
            Self::Local(statement) => Ok(statement.execute(rusqlite::params_from_iter(local_params(&values)))? as u64),
            Self::Remote(statement) => Ok(block_on(statement.execute(remote_params(values)))? as u64),
            Self::Postgres(statement) => statement.execute(&values),
        }
    }
}

enum TxInner<'a> {
    Local(rusqlite::Transaction<'a>),
    Remote(libsql::Transaction),
    Postgres(super::pg::PgTx),
}

/// The connection statements on a [`Transaction`] run on: the shared one for a local file (rusqlite's
/// transaction is just a guard on it), the transaction's own for a remote one.
enum TxTarget<'a> {
    Shared(&'a Connection),
    Owned(Connection),
}

/// An open transaction. Derefs to the [`Connection`] its statements run on, so `&tx` coerces to `&Connection`
/// like rusqlite's.
pub struct Transaction<'a> {
    inner: TxInner<'a>,
    target: TxTarget<'a>,
}

impl<'a> Transaction<'a> {
    pub fn commit(self) -> Result<()> {
        match self.inner {
            TxInner::Local(transaction) => Ok(transaction.commit()?),
            TxInner::Remote(transaction) => Ok(block_on(transaction.commit())?),
            TxInner::Postgres(transaction) => transaction.commit(),
        }
    }
}

impl Deref for Transaction<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        match &self.target {
            TxTarget::Shared(conn) => conn,
            TxTarget::Owned(conn) => conn,
        }
    }
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Local(_) => f.debug_tuple("Connection::Local").finish_non_exhaustive(),
            Self::Remote(_) => f.debug_tuple("Connection::Remote").finish_non_exhaustive(),
            Self::Postgres(_) => f.debug_tuple("Connection::Postgres").finish_non_exhaustive(),
        }
    }
}
