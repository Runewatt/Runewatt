use runewatt_harness::fakes::onedrive::{CLIENT_ID, CONTENT_HOST, OneDrive, USER_CODE};
use runewatt_harness::*;

const NAME: &str = "runewatt-20261130-030000.rwbackup";

fn try_harness(d: &OneDrive, cfg: Value) -> Result<Harness, String> {
    Harness::new("onedrive")
        .config(cfg)
        .net(
            FakeNet::new()
                .http("login.microsoftonline.com", d.clone())
                .http("graph.microsoft.com", d.clone())
                .http(CONTENT_HOST, d.clone()),
        )
        .build()
        .map_err(|e| format!("{e:#}"))
}

fn harness(d: &OneDrive, cfg: Value) -> Harness {
    try_harness(d, cfg).unwrap()
}

/// Signed in the way a person would: the first start names the code, they allow it, and the
/// restart picks the sign-in up.
fn signed_in(d: &OneDrive, folder: &str) -> Harness {
    let mut h = harness(d, json!({ "client_id": CLIENT_ID, "folder": folder }));
    let err = h.init().unwrap_err();
    assert!(err.contains(USER_CODE) && err.contains("microsoft.com/devicelogin"), "{err}");
    d.allow_sign_in();
    h.restart().unwrap();
    h
}

#[test]
fn signs_in_with_a_device_code_and_keeps_backups_in_parts() {
    let d = OneDrive::new();
    let mut h = signed_in(&d, "/Häuser/main/");
    assert_eq!(d.state().tenant, "common");
    assert_eq!(h.host().storage.get("refresh_token").map(Vec::as_slice), Some(d.state().refresh_token.as_bytes()));
    assert!(h.backup_list().unwrap().is_empty(), "no folder yet: nothing there");

    // Two full parts of 960 KiB and a short one, into the folder (its name percent-encoded).
    let big: Vec<u8> = (0..(2u32 << 20) + 777).map(|i| (i % 253) as u8).collect();
    h.backup_put(NAME, &big).unwrap();
    let st = d.state();
    assert!(!st.leaked_sign_in, "the sign-in goes to Graph only");
    assert!(!st.raw_path);
    assert_eq!(st.parts, 3);
    assert_eq!(st.files.get(&format!("/Häuser/main/{NAME}")), Some(&big));
    assert_eq!(h.backup_get(NAME).unwrap(), big);
    assert!(!d.state().leaked_sign_in);

    // Pages of a folder listing are followed, and folders in it left out.
    for n in ["runewatt-20261128-030000.rwbackup", "runewatt-20261129-030000.rwbackup"] {
        h.backup_put(n, b"small").unwrap();
    }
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
}

#[test]
fn renewals_keep_the_replacement_refresh_token() {
    let d = OneDrive::new();
    let mut h = signed_in(&d, "");
    h.backup_put(NAME, b"x").unwrap();
    let before = d.state().renewals;
    d.expire_access_token();
    assert_eq!(h.backup_list().unwrap(), [NAME]);
    assert_eq!(d.state().renewals, before + 1, "renewed once, then used");
    assert!(d.state().files.contains_key(&format!("/{NAME}")), "in the app folder itself");
    // Microsoft replaced the refresh token; the old one no longer works, and the new one is kept.
    let kept = h.host().storage.get("refresh_token").cloned();
    assert_eq!(kept.as_deref(), Some(d.state().refresh_token.as_bytes()));
    h.restart().unwrap();
    d.expire_access_token();
    assert_eq!(h.backup_list().unwrap(), [NAME]);
}

#[test]
fn an_expired_download_address_is_fetched_again() {
    let d = OneDrive::new();
    let mut h = signed_in(&d, "");
    let big: Vec<u8> = (0..(1u32 << 20) + 5).map(|i| (i % 251) as u8).collect();
    h.backup_put(NAME, &big).unwrap();
    // The first part comes from the address `get_start` found; the second needs a new one.
    d.expire_download_addresses_after(1);
    assert_eq!(h.backup_get(NAME).unwrap(), big);
}

#[test]
fn waits_for_the_sign_in_and_starts_over_when_the_code_runs_out() {
    let d = OneDrive::new();
    let mut h = harness(&d, json!({ "client_id": CLIENT_ID, "tenant": "consumers" }));
    assert!(h.init().unwrap_err().contains(USER_CODE));
    // Not allowed yet: the same code, still waiting.
    let err = h.restart().unwrap_err();
    assert!(err.contains(USER_CODE), "{err}");
    assert_eq!(d.state().device_codes, 1);
    assert_eq!(d.state().tenant, "consumers");
    // Run out: a new code.
    d.expire_device_code();
    assert!(h.restart().unwrap_err().contains(USER_CODE));
    assert_eq!(d.state().device_codes, 2);
    d.allow_sign_in();
    h.restart().unwrap();
    h.backup_put(NAME, b"x").unwrap();
    assert_eq!(h.backup_list().unwrap(), [NAME]);
}

#[test]
fn takes_a_refresh_token_instead() {
    let d = OneDrive::new();
    let token = d.issue_refresh_token();
    let mut h = harness(&d, json!({ "client_id": CLIENT_ID, "refresh_token": token }));
    h.init().unwrap();
    h.backup_put(NAME, b"x").unwrap();
    assert_eq!(d.state().device_codes, 0);
    // Replaced on first use, and the replacement is what a restart uses, not the stale setting.
    assert_ne!(d.state().refresh_token, token);
    h.restart().unwrap();
    d.expire_access_token();
    assert_eq!(h.backup_list().unwrap(), [NAME]);
}

#[test]
fn checks_its_settings() {
    let d = OneDrive::new();
    let err = try_harness(&d, json!({ "folder": "x" })).err().unwrap();
    assert!(err.contains("client_id"), "{err}");
    let mut h = harness(&d, json!({ "client_id": "not an id" }));
    assert!(h.init().unwrap_err().contains("Application (client) ID"));
    let mut h = harness(&d, json!({ "client_id": CLIENT_ID, "tenant": "a/b" }));
    assert!(h.init().unwrap_err().contains("tenant"));
    let mut h = harness(&d, json!({ "client_id": CLIENT_ID, "folder": "a/../b" }));
    assert!(h.init().unwrap_err().contains(".."));
    let mut h = harness(&d, json!({ "client_id": "00000000-0000-0000-0000-000000000000" }));
    assert!(h.init().unwrap_err().contains("refused to start a sign-in"));
}
