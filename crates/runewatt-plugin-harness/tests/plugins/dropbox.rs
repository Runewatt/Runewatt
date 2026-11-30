use runewatt_harness::fakes::dropbox::{APP_KEY, APP_SECRET, CODE, Dropbox, REFRESH_TOKEN};
use runewatt_harness::*;

const NAME: &str = "runewatt-20261130-030000.rwbackup";

fn try_harness(d: &Dropbox, cfg: Value) -> Result<Harness, String> {
    Harness::new("dropbox")
        .config(cfg)
        .net(FakeNet::new().http("api.dropboxapi.com", d.clone()).http("content.dropboxapi.com", d.clone()))
        .build()
        .map_err(|e| format!("{e:#}"))
}

fn harness(d: &Dropbox, cfg: Value) -> Harness {
    try_harness(d, cfg).unwrap()
}

fn signed_in(d: &Dropbox, folder: &str) -> Harness {
    let mut h = harness(d, json!({ "app_key": APP_KEY, "app_secret": APP_SECRET, "code": CODE, "folder": folder }));
    h.init().unwrap();
    h
}

#[test]
fn signs_in_with_a_code_and_keeps_backups_in_parts() {
    let d = Dropbox::new();
    let mut h = signed_in(&d, "/Häuser/main/");
    assert_eq!(h.host().storage.get("refresh_token").map(Vec::as_slice), Some(REFRESH_TOKEN.as_bytes()));
    assert!(h.backup_list().unwrap().is_empty(), "no folder yet: nothing there");

    // Two full parts of 1 MiB and a short one, into the folder (not ASCII: escaped in the header).
    let big: Vec<u8> = (0..(2u32 << 20) + 777).map(|i| (i % 253) as u8).collect();
    h.backup_put(NAME, &big).unwrap();
    let st = d.state();
    assert!(!st.non_ascii_header);
    assert_eq!(st.appends, 3);
    assert_eq!(st.files.get(&format!("/Häuser/main/{NAME}")), Some(&big));
    assert_eq!(h.backup_get(NAME).unwrap(), big);

    // Pages of a folder listing are followed.
    for n in ["runewatt-20261128-030000.rwbackup", "runewatt-20261129-030000.rwbackup"] {
        h.backup_put(n, b"small").unwrap();
    }
    let mut there = h.backup_list().unwrap();
    there.sort();
    assert_eq!(there, ["runewatt-20261128-030000.rwbackup", "runewatt-20261129-030000.rwbackup", NAME]);

    h.backup_delete(NAME).unwrap();
    h.backup_delete(NAME).unwrap(); // already gone is fine
    assert!(h.backup_get(NAME).is_err());
    assert_eq!(h.backup_list().unwrap().len(), 2);
}

#[test]
fn an_expired_access_token_is_renewed() {
    let d = Dropbox::new();
    let mut h = signed_in(&d, "");
    h.backup_put(NAME, b"x").unwrap();
    let before = d.state().renewals;
    d.expire_access_token();
    assert_eq!(h.backup_list().unwrap(), [NAME]);
    assert_eq!(d.state().renewals, before + 1, "renewed once, then used");
    assert!(d.state().files.contains_key(&format!("/{NAME}")), "in the app folder itself");
}

#[test]
fn the_sign_in_is_kept_once_the_code_is_used() {
    let d = Dropbox::new();
    let mut h = signed_in(&d, "");
    assert!(d.state().code_used);
    // The code can't be traded again, and needn't be: the refresh token was kept.
    h.restart().unwrap();
    h.backup_put(NAME, b"x").unwrap();
    assert_eq!(h.backup_list().unwrap(), [NAME]);
}

#[test]
fn says_where_to_sign_in() {
    let d = Dropbox::new();
    let mut h = harness(&d, json!({ "app_key": APP_KEY, "app_secret": APP_SECRET }));
    let err = h.init().unwrap_err();
    assert!(err.contains(&format!("oauth2/authorize?client_id={APP_KEY}")), "{err}");

    let mut h = harness(&d, json!({ "app_key": APP_KEY, "app_secret": APP_SECRET, "code": "wrong" }));
    let err = h.init().unwrap_err();
    assert!(err.contains("didn't take that code"), "{err}");

    // The config schema asks for the secret before the plugin even starts.
    let err = try_harness(&d, json!({ "app_key": APP_KEY })).err().unwrap();
    assert!(err.contains("app_secret"), "{err}");
}
