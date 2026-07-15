//! Database identification, schema initialization, and durability settings.
//!
//! Opening is a trust boundary. Judy accepts only an empty database or its exact
//! application/schema identity, then requires WAL, full synchronization, and
//! foreign-key enforcement before exposing a [`rusqlite::Connection`].

use std::{path::Path, time::Duration};

use rusqlite::{Connection, TransactionBehavior};

use crate::{
    StoreError,
    schema::{APPLICATION_ID, CURRENT_SCHEMA, USER_VERSION},
};

/// Open, identify, and configure one durable connection.
///
/// Judy is greenfield: this function creates the current schema for an empty
/// database and rejects every other identified version. It never migrates an
/// older ledger or silently interprets it as the current contract.
pub fn open_connection(path: &Path) -> Result<Connection, StoreError> {
    let mut connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "foreign_keys", true)?;

    let application_id = pragma_i64(&connection, "application_id")?;
    let user_version = pragma_i64(&connection, "user_version")?;
    match (application_id, user_version) {
        (0, 0) if !has_user_tables(&connection)? => initialize(&mut connection)?,
        (APPLICATION_ID, USER_VERSION) => {}
        _ => return Err(StoreError::IncompatibleDatabase { application_id, user_version }),
    }

    // WAL keeps committed stage rows visible while another reader inspects the
    // prior publication. FULL requires its commit record to reach durable
    // storage before SQLite reports transaction success.
    let journal_mode: String =
        connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        return Err(StoreError::Durability("WAL journal mode was not activated"));
    }
    connection.pragma_update(None, "synchronous", "FULL")?;
    if pragma_i64(&connection, "synchronous")? != 2 {
        return Err(StoreError::Durability("FULL synchronization was not activated"));
    }
    if pragma_i64(&connection, "foreign_keys")? != 1 {
        return Err(StoreError::Durability("foreign-key enforcement was not activated"));
    }
    Ok(connection)
}

/// Install the current schema and its file identity in one exclusive transaction.
fn initialize(connection: &mut Connection) -> Result<(), StoreError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Exclusive)?;
    transaction.execute_batch(CURRENT_SCHEMA)?;
    transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
    transaction.pragma_update(None, "user_version", USER_VERSION)?;
    transaction.commit()?;
    Ok(())
}

/// Refuse to claim an unmarked database that already contains user data.
fn has_user_tables(connection: &Connection) -> Result<bool, StoreError> {
    let count: i64 = connection.query_row(
        "SELECT count(*) FROM sqlite_schema
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        [],
        |row| row.get(0),
    )?;
    Ok(count != 0)
}

/// Read one integer pragma through a single stable helper.
fn pragma_i64(connection: &Connection, name: &str) -> Result<i64, StoreError> {
    Ok(connection.pragma_query_value(None, name, |row| row.get(0))?)
}
