use runewatt_harness::fakes::google_drive::{CLIENT_ID, CLIENT_SECRET, GoogleDrive, REFRESH_TOKEN, USER_CODE};
use runewatt_harness::*;
use std::time::Duration;

const NAME: &str = "runewatt-20261130-030000.rwbackup";

fn try_harness(d: &GoogleDrive, cfg: Value) -> Result<Harness, String> {
    Harness::new("google-drive")
        .config(cfg)
        .net(FakeNet::new().http("oauth2.googleapis.com", d.clone()).http("www.googleapis.com", d.clone()))
        .build()
        .map_err(|e| format!("{e:#}"))
}

fn harness(d: &GoogleDrive, cfg: Value) -> Harness {
    try_harness(d, cfg).unwrap()
}

fn config(extra: Value) -> Value {
    let mut c = json!({ "client_id": CLIENT_ID, "client_secret": CLIENT_SECRET });
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

/// The setup status entity's state.
fn status(h: &Harness) -> String {
    h.state(&h.find("sensor", "connection")).state.clone()
}

/// The code the setup panel shows.
fn shown_code(h: &Harness) -> Value {
    h.attr(&h.find("sensor", "connection"), "sign_in")
}

/// Signed in the way a person would: the setup panel shows the code, they allow it, and the
/// plugin, asking every few seconds, picks the sign-in up without a restart.
fn signed_in(d: &GoogleDrive, extra: Value) -> Harness {
    let mut h = harness(d, config(extra));
    h.init().unwrap();
    assert_eq!(status(&h), "needs_pairing");
    let sign_in = shown_code(&h);
    assert_eq!(sign_in["code"], USER_CODE);
    assert_eq!(sign_in["url"], "https://www.google.com/device");
    d.allow_sign_in();
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(status(&h), "connected");
    h
}

#[test]
fn signs_in_with_a_device_code_and_keeps_backups_in_parts() {
    let d = GoogleDrive::new();
    let mut h = signed_in(&d, json!({}));
    assert_eq!(h.host().storage.get("refresh_token").map(Vec::as_slice), Some(REFRESH_TOKEN.as_bytes()));
    assert!(h.backup_list().unwrap().is_empty(), "no folder yet: nothing there");
    assert!(d.state().files.is_empty(), "listing makes no folder");

    // Two full parts of 1 MiB and a short one, into a folder made in My Drive.
    let big: Vec<u8> = (0..(2u32 << 20) + 777).map(|i| (i % 253) as u8).collect();
    h.backup_put(NAME, &big).unwrap();
    let st = d.state();
    assert_eq!(st.parts, 3);
    let (folder, _) = st.named("Runewatt backups", "root").expect("the folder");
    let (_, f) = st.named(NAME, folder).expect("the copy, in the folder");
    assert_eq!(f.data, big);
    assert_eq!(h.backup_get(NAME).unwrap(), big);

    // Pages of a listing are followed.
    for n in ["runewatt-20261128-030000.rwbackup", "runewatt-20261129-030000.rwbackup"] {
        h.backup_put(n, b"small").unwrap();
    }
    let mut there = h.backup_list().unwrap();
    there.sort();
    assert_eq!(there, ["runewatt-20261128-030000.rwbackup", "runewatt-20261129-030000.rwbackup", NAME]);

    // A copy with the same name is updated in place, not doubled.
    h.backup_put(NAME, b"newer").unwrap();
    assert_eq!(d.state().updates, 1);
    assert_eq!(h.backup_list().unwrap().len(), 3);
    assert_eq!(h.backup_get(NAME).unwrap(), b"newer");

    h.backup_delete(NAME).unwrap();
    h.backup_delete(NAME).unwrap(); // already gone is fine
    assert!(h.backup_get(NAME).is_err());
    assert_eq!(h.backup_list().unwrap().len(), 2);
    assert_eq!(d.state().files.values().filter(|f| f.folder).count(), 1, "one folder all along");
}

#[test]
fn an_expired_access_token_is_renewed() {
    let d = GoogleDrive::new();
    let mut h = signed_in(&d, json!({ "folder": "House 'main'" }));
    h.backup_put(NAME, b"x").unwrap();
    assert!(d.state().named("House 'main'", "root").is_some(), "a quote in the name is escaped in queries");
    let before = d.state().renewals;
    d.expire_access_token();
    assert_eq!(h.backup_list().unwrap(), [NAME]);
    assert_eq!(d.state().renewals, before + 1, "renewed once, then used");
    // The sign-in and the folder are kept across a restart.
    h.restart().unwrap();
    assert_eq!(h.backup_list().unwrap(), [NAME]);
    assert_eq!(d.state().files.values().filter(|f| f.folder).count(), 1);
}

#[test]
fn uses_only_folders_it_made() {
    let d = GoogleDrive::new();
    let by_hand = d.make_folder_by_hand("Runewatt backups");
    let mut h = signed_in(&d, json!({}));
    h.backup_put(NAME, b"x").unwrap();
    let st = d.state();
    let ours: Vec<_> = st.files.iter().filter(|(id, f)| f.folder && **id != by_hand).collect();
    assert_eq!(ours.len(), 1, "its own folder, beside the one it can't see");
    let ours = ours[0].0.clone();

    // Moved to the bin: a new folder for the next copy, even across a restart.
    d.trash(&ours);
    h.restart().unwrap();
    assert!(h.backup_list().unwrap().is_empty());
    h.backup_put(NAME, b"y").unwrap();
    let st = d.state();
    assert_eq!(st.files.values().filter(|f| f.folder && !f.trashed && f.ours).count(), 1);
    assert_eq!(h.backup_get(NAME).unwrap(), b"y");
}

#[test]
fn waits_for_the_sign_in_and_starts_over_when_the_code_runs_out() {
    let d = GoogleDrive::new();
    let mut h = harness(&d, config(json!({})));
    h.init().unwrap();
    assert_eq!(shown_code(&h)["code"], USER_CODE);
    assert!(h.backup_list().unwrap_err().contains("isn't signed in yet"));
    h.advance(Duration::from_secs(15)).unwrap();
    assert_eq!(status(&h), "needs_pairing");
    // A restart picks the same code up.
    h.restart().unwrap();
    assert_eq!(shown_code(&h)["code"], USER_CODE);
    assert_eq!(d.state().device_codes, 1);
    // Run out: a new code, shown by itself.
    d.expire_device_code();
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(d.state().device_codes, 2);
    assert_eq!(shown_code(&h)["code"], USER_CODE);
    d.allow_sign_in();
    h.advance(Duration::from_secs(5)).unwrap();
    assert_eq!(status(&h), "connected");
    h.backup_put(NAME, b"x").unwrap();
    assert_eq!(h.backup_list().unwrap(), [NAME]);
    h.call("google_drive.test_connection", &[], json!({})).unwrap();
    assert!(h.call("google_drive.sign_in", &[], json!({})).unwrap_err().contains("already signed in"));
}

#[test]
fn checks_its_settings() {
    let d = GoogleDrive::new();
    let err = try_harness(&d, json!({ "client_id": CLIENT_ID })).err().unwrap();
    assert!(err.contains("client_secret"), "{err}");
    let mut h = harness(&d, config(json!({ "folder": "a/b" })));
    assert!(h.init().unwrap_err().contains("no /"));
    let mut h = harness(&d, json!({ "client_id": "someone-else", "client_secret": "x" }));
    assert!(h.init().unwrap_err().contains("refused to start a sign-in"));
    // A refresh token instead of signing in.
    let mut h = harness(&d, config(json!({ "refresh_token": REFRESH_TOKEN })));
    h.init().unwrap();
    h.backup_put(NAME, b"x").unwrap();
    assert_eq!(d.state().device_codes, 0);
}
