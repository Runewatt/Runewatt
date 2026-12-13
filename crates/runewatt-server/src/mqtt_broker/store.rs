//! Durable retained values and radio-topic reservations. A client's retained publication
//! commits before the broker changes memory, delivers or acknowledges it. Changes made while the
//! broker is busy (wills, Runewatt's own publishes) are in memory first and commit, in order,
//! with the next write. Writes happen without the broker lock held.

use super::{
    MAX_PACKET, MAX_RETAINED_BYTES, MAX_RETAINED_MESSAGES, Reserved, Retained, State, valid_filter, valid_topic,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use std::{path::Path, time::Duration};

pub(super) const FILE: &str = "mqtt-retained.db";
const MAX_DB_BYTES: u64 = 128 << 20;
const MAX_RESERVATIONS: usize = 256;
const MAX_FILTER_BYTES: usize = 64 << 10;

pub(super) struct Store(Connection);

impl Store {
    pub(super) fn open(config_dir: &Path) -> Result<(State, Self)> {
        let path = config_dir.join(FILE);
        if let Ok(meta) = std::fs::metadata(&path) {
            ensure!(meta.len() <= MAX_DB_BYTES, "MQTT retained database exceeds 128 MiB");
        }
        let conn = Connection::open(&path).context("opening MQTT retained database")?;
        conn.busy_timeout(Duration::from_millis(250))?;
        // A bounded rollback journal avoids an indefinitely growing WAL when another
        // reader (for example a backup) holds a snapshot open.
        conn.execute_batch(
            "PRAGMA page_size=4096; PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; PRAGMA max_page_count=32768;",
        )?;
        let page_size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        ensure!(page_size == 4096, "Unsupported MQTT retained database page size");
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(version == 0 || version == 1, "Unsupported MQTT retained database version {version}");
        let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        ensure!(check == "ok", "MQTT retained database is damaged; original file kept");
        conn.execute_batch("BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS retained (topic TEXT PRIMARY KEY NOT NULL, payload BLOB NOT NULL, qos INTEGER NOT NULL CHECK(qos BETWEEN 0 AND 2));
            CREATE TABLE IF NOT EXISTS reservations (username TEXT PRIMARY KEY NOT NULL, filters TEXT NOT NULL);
            PRAGMA user_version=1;
            COMMIT;")?;
        // Added later without a new version, so an older release run after this one (an update
        // set aside) still opens the database; it just ignores the column.
        let has_publish_only =
            conn.prepare("SELECT 1 FROM pragma_table_info('reservations') WHERE name='publish_only'")?.exists([])?;
        if !has_publish_only {
            conn.execute_batch("ALTER TABLE reservations ADD COLUMN publish_only TEXT NOT NULL DEFAULT '[]';")?;
        }
        let (count, bytes, largest, longest): (i64, i64, i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(length(CAST(topic AS BLOB))+length(payload)),0), COALESCE(MAX(length(payload)+length(CAST(topic AS BLOB))+4),0), COALESCE(MAX(length(CAST(topic AS BLOB))),0) FROM retained",
            [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        ensure!(
            count <= MAX_RETAINED_MESSAGES as i64
                && bytes <= MAX_RETAINED_BYTES as i64
                && largest <= MAX_PACKET as i64
                && longest <= i64::from(u16::MAX),
            "MQTT retained database exceeds message limits"
        );
        let (count, largest): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(MAX(MAX(length(CAST(filters AS BLOB)),length(CAST(publish_only AS BLOB)))+length(CAST(username AS BLOB))),0) FROM reservations",
            [], |r| Ok((r.get(0)?,r.get(1)?)))?;
        ensure!(
            count <= MAX_RESERVATIONS as i64 && largest <= MAX_FILTER_BYTES as i64,
            "MQTT topic reservations exceed limits"
        );
        let mut state = State::default();
        {
            let mut statement =
                conn.prepare("SELECT username, filters, publish_only FROM reservations ORDER BY username")?;
            let rows = statement
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for row in rows {
                let (username, filters, publish_only) = row?;
                let filters: Vec<String> = serde_json::from_str(&filters)?;
                let publish_only: Vec<String> = serde_json::from_str(&publish_only)?;
                Self::validate_reservation(&username, &filters)?;
                Self::validate_reservation(&username, &publish_only)?;
                // Credentials are never written to this database; a radio receives a fresh
                // password when it starts. Restrictions already apply before it does.
                state.reserved.push(Reserved {
                    username,
                    filters,
                    publish_only,
                    password: hex::encode(rand::random::<[u8; 24]>()),
                });
            }
        }
        {
            let mut statement = conn.prepare("SELECT topic, payload, qos FROM retained ORDER BY topic")?;
            let rows = statement
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, u8>(2)?)))?;
            for row in rows {
                let (topic, payload, qos) = row?;
                ensure!(valid_topic(&topic) && !payload.is_empty() && qos <= 2, "Invalid MQTT retained record");
                ensure!(state.reserved_by(&topic).is_none(), "Reserved MQTT payload found in retained database");
                state.retained_bytes += topic.len() + payload.len();
                state.retained.insert(topic, Retained { payload, qos });
            }
        }
        Ok((state, Self(conn)))
    }

    /// Apply retained changes (an empty payload clears its topic) in one transaction.
    pub(super) fn save(&mut self, changes: &[(String, Vec<u8>, u8)]) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let tx = self.0.transaction()?;
        {
            let mut delete = tx.prepare_cached("DELETE FROM retained WHERE topic=?1")?;
            let mut upsert = tx.prepare_cached("INSERT INTO retained(topic,payload,qos) VALUES(?1,?2,?3) ON CONFLICT(topic) DO UPDATE SET payload=excluded.payload,qos=excluded.qos")?;
            for (topic, payload, qos) in changes {
                if payload.is_empty() {
                    delete.execute([topic])?;
                } else {
                    upsert.execute(params![topic, payload, qos])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn read_only(&self, value: bool) {
        self.0.pragma_update(None, "query_only", value).unwrap();
    }

    #[cfg(test)]
    pub(super) fn fill_limit(&self, full: bool) {
        let pages: i64 = if full { self.0.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap() } else { 32768 };
        self.0.pragma_update(None, "max_page_count", pages).unwrap();
    }

    pub(super) fn validate_reservation(username: &str, filters: &[String]) -> Result<()> {
        ensure!(
            !username.is_empty() && username.len() <= 1024 && !username.contains('\0'),
            "Invalid radio MQTT username"
        );
        ensure!(filters.len() <= 1000 && filters.iter().all(|f| valid_filter(f)), "Invalid radio MQTT topic filters");
        ensure!(
            serde_json::to_string(filters)?.len() + username.len() <= MAX_FILTER_BYTES,
            "Radio MQTT topic filters exceed 64 KiB"
        );
        Ok(())
    }

    pub(super) fn reserve(
        &mut self,
        username: &str,
        filters: &[String],
        publish_only: &[String],
        purge: &[String],
    ) -> Result<()> {
        let tx = self.0.transaction()?;
        let count: i64 =
            tx.query_row("SELECT COUNT(*) FROM reservations WHERE username != ?1", [username], |r| r.get(0))?;
        ensure!(count < MAX_RESERVATIONS as i64, "Too many radio MQTT reservations");
        tx.execute(
            "INSERT INTO reservations(username,filters,publish_only) VALUES(?1,?2,?3) ON CONFLICT(username) DO UPDATE SET filters=excluded.filters,publish_only=excluded.publish_only",
            params![username, serde_json::to_string(filters)?, serde_json::to_string(publish_only)?],
        )?;
        {
            let mut delete = tx.prepare("DELETE FROM retained WHERE topic=?1")?;
            for topic in purge {
                delete.execute([topic])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}
