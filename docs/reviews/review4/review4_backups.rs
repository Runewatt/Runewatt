//! Review 4 (v0.4 gate), data services, findings M4 and L2.
//! Belongs in: crates/runewatt-server/tests/review4_backups.rs
//! No sockets, no plugins.
//!
//! PROOFS: each passes while its bug reproduces.

use runewatt_server::backup::{self, BackupKey, Options};
use std::fs;
use std::path::Path;

fn write(dir: &Path, rel: &str, body: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// M4. The web restore (`Backups::restore`) only checks that the typed key matches the key id
/// in the backup's own header, and `stage` takes whatever key opens it. A backup made elsewhere
/// with a key the attacker chose (then uploaded with `POST /api/runewatt/backups`, admin) is
/// staged and swapped in at the next start, `.storage/auth` included. The house's own
/// `backup.key`, which docs/backups.md says stops a leaked admin token rolling the house back,
/// is never consulted.
#[test]
fn a_backup_made_with_another_key_restores_over_the_house() {
    let tmp = tempfile::tempdir().unwrap();
    let house = tmp.path().join("house");
    write(&house, ".storage/auth", r#"{"tokens":["the owner's"]}"#);
    let (house_key, _) = backup::load_or_create_key(&house).unwrap();

    // The attacker's own config directory, with a token they hold the secret for.
    let forged = tmp.path().join("forged");
    write(&forged, ".storage/auth", r#"{"tokens":["the attacker's"]}"#);
    let attacker_key = BackupKey::generate();
    assert_ne!(attacker_key.id(), house_key.id());
    let archive = tmp.path().join("runewatt-20261129-030000.rwbackup");
    backup::create(&forged, &archive, &attacker_key, &Options::default()).unwrap();

    // What `Backups::restore` does after its header check (backups.rs:235-249).
    let header = backup::read_header(&archive).unwrap();
    assert_eq!(header.key_id, attacker_key.id(), "the only check: the typed key matches the backup's own header");
    backup::stage(&archive, &house, &attacker_key, vec![]).expect("staged with a key the house never had");
    backup::apply_staged(&house).unwrap().expect("swapped in at the next start");

    assert_eq!(fs::read_to_string(house.join(".storage/auth")).unwrap(), r#"{"tokens":["the attacker's"]}"#);
    assert_eq!(backup::load_or_create_key(&house).unwrap().0.id(), house_key.id(), "the house key stayed, unused");
}

/// L2. Every `*.db` file in the config directory is copied with SQLite's `VACUUM INTO`.
/// Zigbee2MQTT, which Runewatt runs with its data in `radios/zigbee`, keeps its device list in
/// `database.db`, a text file of JSON lines. With it there, every backup fails.
#[test]
fn zigbee2mqtt_database_db_makes_every_backup_fail() {
    let tmp = tempfile::tempdir().unwrap();
    let house = tmp.path().join("house");
    write(&house, ".storage/core.config", "{}");
    write(
        &house,
        "radios/zigbee/database.db",
        "{\"id\":1,\"type\":\"Coordinator\",\"ieeeAddr\":\"0x00124b0000000000\",\"nwkAddr\":0}\n",
    );
    let (key, _) = backup::load_or_create_key(&house).unwrap();
    let out = tmp.path().join("out").join("runewatt-20261129-030000.rwbackup");
    let r = backup::create(&house, &out, &key, &Options::default());
    assert!(r.is_err(), "the backup failed: {r:?}");
    assert!(!out.exists());
}
