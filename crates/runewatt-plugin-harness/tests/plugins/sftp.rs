use runewatt_harness::fakes::sftp::{HOST, PASSWORD, SftpServer, USER};
use runewatt_harness::*;

const NAME: &str = "runewatt-20261130-030000.rwbackup";

fn try_harness(s: &SftpServer, cfg: Value) -> Result<Harness, String> {
    Harness::new("sftp")
        .config(cfg)
        .net(FakeNet::new().tcp(HOST, 22, s.factory()))
        .build()
        .map_err(|e| format!("{e:#}"))
}

fn harness(s: &SftpServer, cfg: Value) -> Harness {
    try_harness(s, cfg).unwrap()
}

fn config(extra: Value) -> Value {
    let mut c = json!({ "host": HOST, "user": USER });
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

/// The `authorized_keys` line an error asks for.
fn key_line(err: &str) -> String {
    let at = err.find("ssh-ed25519 ").unwrap_or_else(|| panic!("no key in: {err}"));
    err[at..].split_whitespace().take(3).collect::<Vec<_>>().join(" ")
}

/// Signed in the way a person would: the first start shows the key, they add it to
/// `authorized_keys`, and the restart signs in with it.
fn signed_in(s: &SftpServer, extra: Value) -> Harness {
    let mut h = harness(s, config(extra));
    let err = h.init().unwrap_err();
    assert!(err.contains("authorized_keys"), "{err}");
    s.authorize(&key_line(&err));
    h.restart().unwrap();
    h
}

#[test]
fn signs_in_with_its_own_key_and_keeps_backups_in_parts() {
    let s = SftpServer::new();
    let mut h = signed_in(&s, json!({}));
    let st = s.state();
    assert_eq!(st.logins, ["publickey"]);
    assert!(st.client_version.starts_with("SSH-2.0-Runewatt"), "{}", st.client_version);
    let kept = h.host().storage.get("host_key").cloned().unwrap();
    assert_eq!(String::from_utf8(kept).unwrap(), format!("{HOST}:22|{}", s.fingerprint()), "trusted on first use");
    assert!(h.backup_list().unwrap().is_empty(), "no folder yet: nothing there");
    assert!(!s.state().dirs.contains(&SftpServer::home("runewatt-backups")), "listing makes no folder");

    // Two full parts of 1 MiB and a short one, through a window of 256 KiB.
    let big: Vec<u8> = (0..(2u32 << 20) + 777).map(|i| (i % 253) as u8).collect();
    h.backup_put(NAME, &big).unwrap();
    let st = s.state();
    let path = SftpServer::home(&format!("runewatt-backups/{NAME}"));
    assert_eq!(st.files.get(&path), Some(&big));
    assert_eq!(st.modes.get(&path), Some(&0o600));
    assert_eq!(st.modes.get(&SftpServer::home("runewatt-backups")), Some(&0o700));
    assert!(!st.files.keys().any(|f| f.ends_with(".part")), "renamed into place");
    assert!(st.largest_write <= 32 << 10);

    // The server sends less than asked for each read: the rest is asked for again.
    s.with(|st| st.max_read = 20_000);
    assert_eq!(h.backup_get(NAME).unwrap(), big);

    // A copy cut off halfway and a folder are left out of the listing.
    for n in ["runewatt-20261128-030000.rwbackup", "runewatt-20261129-030000.rwbackup"] {
        h.backup_put(n, b"small").unwrap();
    }
    s.with(|st| {
        st.files.insert(SftpServer::home("runewatt-backups/runewatt-20261201-030000.rwbackup.part"), vec![1]);
        st.dirs.insert(SftpServer::home("runewatt-backups/old"));
    });
    let mut there = h.backup_list().unwrap();
    there.sort();
    assert_eq!(there, ["runewatt-20261128-030000.rwbackup", "runewatt-20261129-030000.rwbackup", NAME]);

    // A copy with the same name is replaced.
    h.backup_put(NAME, b"newer").unwrap();
    assert_eq!(h.backup_get(NAME).unwrap(), b"newer");

    h.backup_delete(NAME).unwrap();
    h.backup_delete(NAME).unwrap(); // already gone is fine
    assert!(h.backup_get(NAME).is_err());
    assert_eq!(h.backup_list().unwrap().len(), 2);
    assert!(s.state().violations.is_empty(), "{:?}", s.state().violations);
}

#[test]
fn signs_in_with_a_password_and_renames_without_the_openssh_extension() {
    let s = SftpServer::new();
    s.with(|st| {
        st.password = Some(PASSWORD.into());
        st.posix_rename = false;
        st.strict = false;
    });
    let mut h = harness(&s, config(json!({ "password": PASSWORD, "folder": "/srv/backups/house" })));
    h.init().unwrap();
    assert_eq!(s.state().logins, ["password"], "the key first, then the password");
    h.backup_put(NAME, b"one").unwrap();
    h.backup_put(NAME, b"two").unwrap();
    assert_eq!(h.backup_get(NAME).unwrap(), b"two");
    let st = s.state();
    assert_eq!(st.files.get(&format!("/srv/backups/house/{NAME}")).map(Vec::as_slice), Some(&b"two"[..]));
    assert!(st.dirs.contains("/srv/backups"), "the folders above are made too");
    assert!(st.violations.is_empty(), "{:?}", st.violations);

    let mut h = harness(&s, config(json!({ "password": "nope" })));
    let err = h.init().unwrap_err();
    assert!(err.contains("not set up yet: ") && err.contains("refused the password"), "{err}");
}

#[test]
fn checks_the_host_key() {
    let s = SftpServer::new();
    let mut h = signed_in(&s, json!({}));
    h.backup_put(NAME, b"x").unwrap();

    // Reinstalled: the new key is refused until it's entered.
    s.new_host_key();
    s.hang_up();
    let err = h.restart().unwrap_err();
    assert!(err.contains("host key is") && err.contains(&s.fingerprint()), "{err}");
    let fp = s.fingerprint();
    h.reconfigure(config(json!({ "host_key": fp }))).unwrap();
    assert_eq!(h.backup_list().unwrap(), [NAME]);

    let mut h = harness(&s, config(json!({ "host_key": "SHA256:somethingelse" })));
    let err = h.init().unwrap_err();
    assert!(err.contains("not SHA256:somethingelse"), "{err}");
}

#[test]
fn reconnects_and_follows_the_servers_rekey() {
    let s = SftpServer::new();
    let mut h = signed_in(&s, json!({}));
    s.with(|st| st.rekey_after = Some(300_000));
    let big: Vec<u8> = (0..(2u32 << 20) + 5).map(|i| (i % 251) as u8).collect();
    h.backup_put(NAME, &big).unwrap();
    assert!(s.state().rekeys >= 1, "the server changed keys mid-copy");
    assert_eq!(h.backup_get(NAME).unwrap(), big);

    // The kept connection dropped between steps: one reconnect, and the step goes through.
    assert_eq!(h.backup_list().unwrap(), [NAME]);
    let before = s.state().connections;
    s.hang_up();
    h.backup_delete(NAME).unwrap();
    assert_eq!(s.state().connections, before + 1);
    assert!(h.backup_list().unwrap().is_empty());
    assert!(s.state().violations.is_empty(), "{:?}", s.state().violations);
}

#[test]
fn checks_its_settings_and_the_server() {
    let s = SftpServer::new();
    let err = try_harness(&s, json!({ "host": HOST })).err().unwrap();
    assert!(err.contains("user"), "{err}");
    let mut h = harness(&s, config(json!({ "folder": "a/../b" })));
    assert!(h.init().unwrap_err().contains(".."));

    s.with(|st| st.ciphers = "aes128-ctr,aes256-gcm@openssh.com".into());
    let err = harness(&s, config(json!({}))).init().unwrap_err();
    assert!(err.contains("chacha20-poly1305"), "{err}");
    s.with(|st| {
        st.ciphers = "chacha20-poly1305@openssh.com".into();
        st.host_keys = "rsa-sha2-512,ecdsa-sha2-nistp256".into();
    });
    let err = harness(&s, config(json!({}))).init().unwrap_err();
    assert!(err.contains("ed25519"), "{err}");

    // Off for now: the plugin starts, and the backup says why it can't.
    let mut h = harness(&s, json!({ "host": "192.168.1.61", "user": USER }));
    h.init().unwrap();
    assert!(h.backup_list().is_err());
}
