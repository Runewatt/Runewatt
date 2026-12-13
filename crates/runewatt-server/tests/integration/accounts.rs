//! Accounts end to end (docs/accounts.md): an admin adds a person with a password, they sign in
//! the way Home Assistant's apps do (login flow, code, tokens), use the home as a member, and
//! are signed out when their account is turned off or they sign out.

use futures::{SinkExt, StreamExt};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn start(dir: &tempfile::TempDir) -> Server {
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: runewatt_server::plugins::PluginOptions { enabled: false, ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

async fn recv(ws: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next()).await.expect("timeout waiting for a message") {
            None | Some(Err(_) | Ok(Message::Close(_))) => return json!({"type": "__closed"}),
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).unwrap(),
            Some(Ok(_)) => continue,
        }
    }
}

async fn try_connect(server: &Server, token: &str) -> Result<Ws, Value> {
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
    assert_eq!(recv(&mut ws).await["type"], "auth_required");
    ws.send(Message::Text(json!({"type": "auth", "access_token": token}).to_string().into())).await.unwrap();
    let m = recv(&mut ws).await;
    if m["type"] == "auth_ok" { Ok(ws) } else { Err(m) }
}

async fn connect(server: &Server, token: &str) -> Ws {
    try_connect(server, token).await.unwrap()
}

async fn call(ws: &mut Ws, id: u64, mut msg: Value) -> Value {
    msg["id"] = json!(id);
    ws.send(Message::Text(msg.to_string().into())).await.unwrap();
    loop {
        let m = recv(ws).await;
        if m["type"] == "__closed" || (m["id"] == id && m["type"] == "result") {
            return m;
        }
    }
}

async fn ok(ws: &mut Ws, id: u64, msg: Value) -> Value {
    let r = call(ws, id, msg).await;
    assert_eq!(r["success"], true, "{r}");
    r["result"].clone()
}

fn url(server: &Server, path: &str) -> String {
    format!("http://{}{path}", server.local_addr)
}

async fn post_json(server: &Server, path: &str, body: Value) -> (u16, Value) {
    let resp = reqwest::Client::new().post(url(server, path)).json(&body).send().await.unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

/// `/auth/token` takes a form, as OAuth does.
async fn post_form(server: &Server, path: &str, fields: &[(&str, &str)]) -> (u16, Value) {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect::<String>()
    };
    let body = fields.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&");
    let resp = reqwest::Client::new()
        .post(url(server, path))
        .header("content-type", "application/x-www-form-urlencoded")
        .header("user-agent", "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0")
        .body(body)
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

async fn get(server: &Server, token: &str, path: &str) -> u16 {
    reqwest::Client::new().get(url(server, path)).bearer_auth(token).send().await.unwrap().status().as_u16()
}

/// Start a sign-in as `client_id`; the flow id.
async fn start_flow(server: &Server, client_id: &str) -> String {
    let (s, flow) = post_json(
        server,
        "/auth/login_flow",
        json!({"client_id": client_id, "redirect_uri": format!("{client_id}?auth_callback=1"), "handler": ["homeassistant", null]}),
    )
    .await;
    assert_eq!(s, 200, "{flow}");
    assert_eq!(flow["type"], "form");
    assert_eq!(flow["data_schema"][0]["name"], "username");
    flow["flow_id"].as_str().unwrap().to_owned()
}

/// Sign in all the way: (access token, refresh token).
async fn sign_in(server: &Server, client_id: &str, username: &str, password: &str) -> (String, String) {
    let flow = start_flow(server, client_id).await;
    let (s, done) = post_json(
        server,
        &format!("/auth/login_flow/{flow}"),
        json!({"client_id": client_id, "username": username, "password": password}),
    )
    .await;
    assert_eq!((s, done["type"].as_str()), (200, Some("create_entry")), "{done}");
    let code = done["result"].as_str().unwrap();
    let (s, t) = post_form(
        server,
        "/auth/token",
        &[("grant_type", "authorization_code"), ("code", code), ("client_id", client_id)],
    )
    .await;
    assert_eq!(s, 200, "{t}");
    assert_eq!(t["token_type"], "Bearer");
    assert_eq!(t["expires_in"], 1800);
    (t["access_token"].as_str().unwrap().to_owned(), t["refresh_token"].as_str().unwrap().to_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_signs_in_with_a_password_and_uses_the_home() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let client = url(&server, "/");
    let mut owner = connect(&server, server.initial_token.as_ref().unwrap()).await;

    let sam =
        ok(&mut owner, 1, json!({"type": "config/auth/create", "name": "Sam", "group_ids": ["system-users"]})).await;
    let sam_id = sam["user"]["id"].as_str().unwrap().to_owned();
    assert_eq!(sam["user"]["group_ids"], json!(["system-users"]));
    ok(
        &mut owner,
        2,
        json!({"type": "config/auth_provider/homeassistant/create", "user_id": sam_id, "username": "Sam", "password": "correct horse"}),
    )
    .await;
    let list = ok(&mut owner, 3, json!({"type": "config/auth/list"})).await;
    let listed = list.as_array().unwrap().iter().find(|u| u["id"] == sam_id.as_str()).unwrap();
    assert_eq!(listed["username"], "sam");
    assert_eq!(listed["credentials"], json!([{"type": "homeassistant"}]));
    assert_eq!(list[0]["is_owner"], true, "the owner is listed first");

    // Anyone can see how to sign in.
    let providers = reqwest::get(url(&server, "/auth/providers")).await.unwrap();
    assert_eq!(providers.status(), 200);
    assert_eq!(providers.json::<Value>().await.unwrap()["providers"][0]["type"], "homeassistant");

    // A code is never sent to another site.
    let (s, _) = post_json(
        &server,
        "/auth/login_flow",
        json!({"client_id": client, "redirect_uri": "https://evil.example/", "handler": ["homeassistant", null]}),
    )
    .await;
    assert_eq!(s, 400);

    // A wrong password shows the form again.
    let flow = start_flow(&server, &client).await;
    let (_, again) = post_json(
        &server,
        &format!("/auth/login_flow/{flow}"),
        json!({"client_id": client, "username": "sam", "password": "wrong horse"}),
    )
    .await;
    assert_eq!(again["type"], "form");
    assert_eq!(again["errors"]["base"], "invalid_auth");
    // ...and a different app can't finish someone else's sign-in.
    let (s, _) = post_json(
        &server,
        &format!("/auth/login_flow/{flow}"),
        json!({"client_id": "http://other.example/", "username": "sam", "password": "correct horse"}),
    )
    .await;
    assert_eq!(s, 400);

    let (access, refresh) = sign_in(&server, &client, "SAM", "correct horse").await;
    // A code works once.
    let flow = start_flow(&server, &client).await;
    let (_, done) = post_json(
        &server,
        &format!("/auth/login_flow/{flow}"),
        json!({"client_id": client, "username": "sam", "password": "correct horse"}),
    )
    .await;
    let code = done["result"].as_str().unwrap();
    let swap = [("grant_type", "authorization_code"), ("code", code), ("client_id", client.as_str())];
    assert_eq!(post_form(&server, "/auth/token", &swap).await.0, 200);
    assert_eq!(post_form(&server, "/auth/token", &swap).await.0, 400);
    // ...and only for the app it was made for.
    let flow = start_flow(&server, &client).await;
    let (_, done) = post_json(
        &server,
        &format!("/auth/login_flow/{flow}"),
        json!({"client_id": client, "username": "sam", "password": "correct horse"}),
    )
    .await;
    let code = done["result"].as_str().unwrap();
    let stolen = [("grant_type", "authorization_code"), ("code", code), ("client_id", "http://other.example/")];
    assert_eq!(post_form(&server, "/auth/token", &stolen).await.0, 400);

    // Sam uses the home as a member: sees and controls it, can't change how it's set up.
    assert_eq!(get(&server, &access, "/api/states").await, 200);
    assert_eq!(get(&server, &refresh, "/api/states").await, 401, "a refresh token isn't an access token");
    let mut ws = connect(&server, &access).await;
    let me = ok(&mut ws, 1, json!({"type": "auth/current_user"})).await;
    assert_eq!(me["name"], "Sam");
    assert_eq!(me["is_admin"], false);
    assert_eq!(me["group_ids"], json!(["system-users"]));
    assert_eq!(me["credentials"][0]["auth_provider_type"], "homeassistant");
    assert!(!ok(&mut ws, 2, json!({"type": "get_states"})).await.as_array().unwrap().is_empty());
    let r = call(&mut ws, 3, json!({"type": "config/auth/list"})).await;
    assert_eq!(r["error"]["code"], "unauthorized");
    let r =
        call(&mut ws, 4, json!({"type": "config/auth/update", "user_id": sam_id, "group_ids": ["system-admin"]})).await;
    assert_eq!(r["error"]["code"], "unauthorized", "a member can't make themselves an admin");
    let sessions = ok(&mut ws, 5, json!({"type": "runewatt/tokens/list"})).await;
    let session = sessions.as_array().unwrap().iter().find(|t| t["kind"] == "session").unwrap();
    assert_eq!(session["name"], "Firefox on Linux");

    // Refreshing gives a new access token, for the app that signed in only.
    let (s, t) = post_form(
        &server,
        "/auth/token",
        &[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &client)],
    )
    .await;
    assert_eq!(s, 200, "{t}");
    let access2 = t["access_token"].as_str().unwrap().to_owned();
    assert!(t.get("refresh_token").is_none());
    assert_eq!(get(&server, &access2, "/api/states").await, 200);
    let wrong =
        [("grant_type", "refresh_token"), ("refresh_token", refresh.as_str()), ("client_id", "http://other.example/")];
    assert_eq!(post_form(&server, "/auth/token", &wrong).await.0, 400);

    // Promoted to admin, Sam's open connection closes, and the same session reconnects as an
    // admin.
    ok(&mut owner, 4, json!({"type": "config/auth/update", "user_id": sam_id, "group_ids": ["system-admin"]})).await;
    assert_eq!(recv(&mut ws).await["type"], "__closed");
    let mut ws = connect(&server, &access2).await;
    assert_eq!(call(&mut ws, 1, json!({"type": "config/auth/list"})).await["success"], true);
    // An admin, but not the owner: the owner's username and password are the owner's alone
    // (v0.4 review).
    let users = ok(&mut ws, 2, json!({"type": "config/auth/list"})).await;
    let theirs = users.as_array().unwrap().iter().find(|u| u["is_owner"] == true).unwrap();
    let owner_id = theirs["id"].as_str().unwrap().to_owned();
    for (id, msg) in [
        (
            20,
            json!({"type": "config/auth_provider/homeassistant/create", "user_id": owner_id, "username": "mine", "password": "taken over"}),
        ),
        (
            21,
            json!({"type": "config/auth_provider/homeassistant/admin_change_password", "user_id": owner_id, "password": "taken over"}),
        ),
        (
            22,
            json!({"type": "config/auth_provider/homeassistant/admin_change_username", "user_id": owner_id, "username": "mine"}),
        ),
    ] {
        let r = call(&mut ws, id, msg).await;
        assert_eq!(r["success"], false, "{r}");
        assert!(r["error"]["message"].as_str().unwrap().contains("only the owner"), "{r}");
    }
    // Demoted, the admin connection doesn't stay open.
    ok(&mut owner, 5, json!({"type": "config/auth/update", "user_id": sam_id, "group_ids": ["system-users"]})).await;
    assert_eq!(recv(&mut ws).await["type"], "__closed");
    let mut ws = connect(&server, &access2).await;
    assert_eq!(call(&mut ws, 1, json!({"type": "config/auth/list"})).await["error"]["code"], "unauthorized");

    // Turned off, Sam is signed out at once and can't sign in or refresh.
    ok(&mut owner, 6, json!({"type": "config/auth/update", "user_id": sam_id, "is_active": false})).await;
    assert_eq!(recv(&mut ws).await["type"], "__closed");
    assert_eq!(get(&server, &access2, "/api/states").await, 401);
    let (s, t) =
        post_form(&server, "/auth/token", &[("grant_type", "refresh_token"), ("refresh_token", &refresh)]).await;
    assert_eq!((s, t["error"].as_str()), (400, Some("invalid_grant")));
    ok(&mut owner, 7, json!({"type": "config/auth/update", "user_id": sam_id, "is_active": true})).await;
    assert_eq!(get(&server, &access2, "/api/states").await, 200, "turned back on, the session works again");

    // Signing out ends the session and its access tokens.
    assert_eq!(post_form(&server, "/auth/token", &[("action", "revoke"), ("token", &refresh)]).await.0, 200);
    assert_eq!(get(&server, &access2, "/api/states").await, 401);
    assert!(try_connect(&server, &access2).await.is_err());

    // Removed, the account and its username are gone.
    ok(&mut owner, 8, json!({"type": "config/auth/delete", "user_id": sam_id})).await;
    let flow = start_flow(&server, &client).await;
    let (_, again) = post_json(
        &server,
        &format!("/auth/login_flow/{flow}"),
        json!({"client_id": client, "username": "sam", "password": "correct horse"}),
    )
    .await;
    assert_eq!(again["errors"]["base"], "invalid_auth");
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_your_password_signs_you_out_everywhere_else() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let client = url(&server, "/");
    let mut owner = connect(&server, server.initial_token.as_ref().unwrap()).await;
    let me = ok(&mut owner, 1, json!({"type": "auth/current_user"})).await;
    assert_eq!(me["credentials"], json!([]), "the owner starts with a token, no password");
    let owner_id = me["id"].as_str().unwrap().to_owned();
    ok(
        &mut owner,
        2,
        json!({"type": "config/auth_provider/homeassistant/create", "user_id": owner_id, "username": "alex", "password": "first password"}),
    )
    .await;
    let (laptop, _) = sign_in(&server, &client, "alex", "first password").await;
    let (_, phone_refresh) = sign_in(&server, &client, "alex", "first password").await;
    let mut ws = connect(&server, &laptop).await;
    assert_eq!(ok(&mut ws, 1, json!({"type": "auth/current_user"})).await["is_admin"], true);
    let r = call(
        &mut ws,
        2,
        json!({"type": "config/auth_provider/homeassistant/change_password", "current_password": "nope nope", "new_password": "second password"}),
    )
    .await;
    assert_eq!(r["error"]["code"], "invalid_current_password");
    ok(
        &mut ws,
        3,
        json!({"type": "config/auth_provider/homeassistant/change_password", "current_password": "first password", "new_password": "second password"}),
    )
    .await;
    let refresh = [("grant_type", "refresh_token"), ("refresh_token", phone_refresh.as_str())];
    assert_eq!(post_form(&server, "/auth/token", &refresh).await.0, 400, "the phone is signed out");
    assert_eq!(get(&server, &laptop, "/api/states").await, 200, "this laptop stays signed in");
    sign_in(&server, &client, "alex", "second password").await;

    // What's made while signed in outlives signing out.
    let made =
        ok(&mut ws, 4, json!({"type": "runewatt/tokens/create", "name": "Wall tablet", "scopes": ["states:read:*"]}))
            .await;
    let tablet = made["token"].as_str().unwrap().to_owned();
    ok(&mut owner, 3, json!({"type": "config/auth_provider/homeassistant/admin_change_password", "user_id": owner_id, "password": "third password"})).await;
    assert_eq!(get(&server, &laptop, "/api/states").await, 401, "an admin's reset signs out everywhere");
    assert_eq!(get(&server, &tablet, "/api/states").await, 200);

    // Nobody can lock the owner out.
    let r = call(&mut owner, 4, json!({"type": "config/auth/update", "user_id": owner_id, "is_active": false})).await;
    assert_eq!(r["success"], false);
    let r = call(&mut owner, 5, json!({"type": "config/auth/delete", "user_id": owner_id})).await;
    assert_eq!(r["success"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn guessing_passwords_gets_an_address_banned() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let client = url(&server, "/");
    let flow = start_flow(&server, &client).await;
    for i in 0..10 {
        let (s, r) = post_json(
            &server,
            &format!("/auth/login_flow/{flow}"),
            json!({"client_id": client, "username": "owner", "password": format!("guess {i}")}),
        )
        .await;
        assert_eq!((s, r["errors"]["base"].as_str()), (200, Some("invalid_auth")));
    }
    let (s, _) = post_json(
        &server,
        &format!("/auth/login_flow/{flow}"),
        json!({"client_id": client, "username": "owner", "password": "guess 10"}),
    )
    .await;
    assert_eq!(s, 403);
    let (s, _) = post_json(&server, "/auth/login_flow", json!({"client_id": client, "redirect_uri": client})).await;
    assert_eq!(s, 403);
}

/// The passkey commands and endpoints, short of a real authenticator (the signatures are
/// checked in runewatt-api's own tests, with pretend ones).
#[tokio::test]
async fn passkeys_need_a_name_and_https_and_count_as_wrong_tries() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut ws = connect(&server, server.initial_token.as_deref().unwrap()).await;

    assert_eq!(ok(&mut ws, 1, json!({"type": "runewatt/passkeys/list"})).await, json!([]));
    let r =
        call(&mut ws, 2, json!({"type": "runewatt/passkeys/add/start", "origin": "http://192.168.1.20:9288"})).await;
    assert_eq!(r["error"]["code"], "invalid_format", "{r}");
    assert!(r["error"]["message"].as_str().unwrap().contains("IP address"), "{r}");
    let r =
        call(&mut ws, 3, json!({"type": "runewatt/passkeys/add/start", "origin": "http://home.example:9288"})).await;
    assert!(r["error"]["message"].as_str().unwrap().contains("https"), "{r}");
    let opts = ok(&mut ws, 4, json!({"type": "runewatt/passkeys/add/start", "origin": "https://home.example"})).await;
    assert_eq!(opts["rp"]["id"], "home.example");
    assert_eq!(opts["authenticatorSelection"]["userVerification"], "required");
    let r = call(
        &mut ws,
        5,
        json!({"type": "runewatt/passkeys/add/finish", "name": "Phone", "credential": {"response": {}}}),
    )
    .await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(&mut ws, 6, json!({"type": "runewatt/passkeys/delete", "passkey_id": "nope"})).await;
    assert_eq!(r["error"]["code"], "not_found", "{r}");

    let (s, v) = post_json(&server, "/auth/passkey/start", json!({"client_id": "http://192.168.1.20:9288/"})).await;
    assert_eq!(s, 400);
    assert!(v["message"].as_str().unwrap().starts_with("Passkeys don't work at an IP address"), "{v}");
    let client = "https://home.example/";
    let (s, v) = post_json(&server, "/auth/passkey/start", json!({"client_id": client})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["options"]["rpId"], "home.example");
    assert!(v["options"]["challenge"].as_str().unwrap().len() >= 43);

    // A made-up answer is a wrong try, and enough of them get the address banned.
    let forged = json!({"client_id": client, "credential": {"id": "AAAA", "response": {"clientDataJSON": "e30"}}});
    let (s, v) = post_json(&server, "/auth/passkey/finish", forged.clone()).await;
    assert_eq!(s, 400);
    assert!(v["message"].as_str().unwrap().contains("didn't work"), "{v}");
    let mut last = 0;
    for _ in 0..10 {
        last = post_json(&server, "/auth/passkey/finish", forged.clone()).await.0;
    }
    assert_eq!(last, 403);
    assert_eq!(post_json(&server, "/auth/passkey/start", json!({"client_id": client})).await.0, 403);
}

/// A passkey signs in with the whole account, so a narrow token can't add one (and so turn a
/// wall display's token into a full sign-in), nor rename or remove the person's own.
#[tokio::test]
async fn a_narrow_token_cannot_add_a_passkey() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut owner = connect(&server, server.initial_token.as_deref().unwrap()).await;
    let made =
        ok(&mut owner, 1, json!({"type": "runewatt/tokens/create", "name": "wall", "scopes": ["states:read:light.*"]}))
            .await;
    let mut ws = connect(&server, made["token"].as_str().unwrap()).await;

    assert_eq!(ok(&mut ws, 1, json!({"type": "runewatt/passkeys/list"})).await, json!([]));
    let tries = [
        json!({"type": "runewatt/passkeys/add/start", "origin": "https://home.example"}),
        json!({"type": "runewatt/passkeys/add/finish", "name": "Mine now", "credential": {"response": {}}}),
        json!({"type": "runewatt/passkeys/rename", "passkey_id": "any", "name": "Mine now"}),
        json!({"type": "runewatt/passkeys/delete", "passkey_id": "any"}),
    ];
    for (id, msg) in (2..).zip(tries) {
        let r = call(&mut ws, id, msg).await;
        assert_eq!(r["error"]["code"], "unauthorized", "{r}");
    }
    // The person themselves still may.
    let opts =
        ok(&mut owner, 2, json!({"type": "runewatt/passkeys/add/start", "origin": "https://home.example"})).await;
    assert_eq!(opts["rp"]["id"], "home.example");
}

/// Behind `tailscale serve` or another proxy, everyone arrives from 127.0.0.1: with the proxy
/// trusted, each visitor is banned on their own, and nobody else can claim an address.
#[tokio::test]
async fn behind_a_trusted_proxy_each_visitor_is_banned_on_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let client = "http://127.0.0.1/";
    let wrong = |from: &'static str| {
        let url = url(&server, "/auth/passkey/finish");
        async move {
            reqwest::Client::new()
                .post(url)
                .header("x-forwarded-for", from)
                .json(&json!({"client_id": client, "credential": {}}))
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };

    // Not trusted yet: the header is ignored, and the proxy's own address is banned.
    for _ in 0..10 {
        wrong("100.64.0.1").await;
    }
    assert_eq!(wrong("100.64.0.2").await, 403, "everyone behind the proxy shares its ban");

    let dir2 = tempfile::tempdir().unwrap();
    let server = start(&dir2).await;
    let mut ws = connect(&server, server.initial_token.as_deref().unwrap()).await;
    let r = call(
        &mut ws,
        1,
        json!({"type": "runewatt/settings/update", "changes": {"trusted_proxies": "127.0.0.1\nnot an address"}}),
    )
    .await;
    assert_eq!(r["success"], false, "{r}");
    ok(&mut ws, 2, json!({"type": "runewatt/settings/update", "changes": {"trusted_proxies": ["127.0.0.1", "::1"]}}))
        .await;
    let wrong = |from: &'static str| {
        let url = url(&server, "/auth/passkey/finish");
        async move {
            reqwest::Client::new()
                .post(url)
                .header("x-forwarded-for", from)
                .json(&json!({"client_id": client, "credential": {}}))
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };
    for _ in 0..10 {
        assert_eq!(wrong("100.64.0.1").await, 400);
    }
    assert_eq!(wrong("100.64.0.1").await, 403, "the visitor who kept guessing is banned");
    assert_eq!(wrong("100.64.0.2").await, 400, "someone else behind the same proxy isn't");
    // What a visitor writes in front of the proxy's own entry isn't believed.
    assert_eq!(wrong("100.64.0.2, 100.64.0.1").await, 403);
}

#[tokio::test]
async fn notifications_are_turned_on_per_device_and_only_reach_browser_push_services() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let mut ws = connect(&server, server.initial_token.as_deref().unwrap()).await;

    let key = ok(&mut ws, 1, json!({"type": "runewatt/push/key"})).await;
    assert_eq!(key["public_key"].as_str().unwrap().len(), 87, "a P-256 point, base64url");
    assert_eq!(ok(&mut ws, 2, json!({"type": "runewatt/push/list"})).await, json!([]));

    // A real browser key and auth secret (any P-256 point will do).
    let keys = json!({"p256dh": key["public_key"], "auth": "AAAAAAAAAAAAAAAAAAAAAA"});
    let r = call(
        &mut ws,
        3,
        json!({"type": "runewatt/push/subscribe", "name": "Laptop", "subscription": {"endpoint": "https://192.168.1.5/push", "keys": keys}}),
    )
    .await;
    assert_eq!(r["error"]["code"], "invalid_format", "{r}");
    assert!(r["error"]["message"].as_str().unwrap().contains("push service"), "{r}");
    let device = ok(
        &mut ws,
        4,
        json!({"type": "runewatt/push/subscribe", "name": "Laptop", "subscription": {"endpoint": "https://updates.push.services.mozilla.com/wpush/v2/x", "keys": keys}}),
    )
    .await;
    assert_eq!(device["service"], "Mozilla");
    let id = device["id"].as_str().unwrap();
    let renamed = ok(&mut ws, 5, json!({"type": "runewatt/push/rename", "device_id": id, "name": "Desk"})).await;
    assert_eq!(renamed["name"], "Desk");
    let r = call(&mut ws, 6, json!({"type": "runewatt/push/test", "device_id": "push_nope"})).await;
    assert_eq!(r["error"]["code"], "not_found", "{r}");

    // Sharing to the app fires the phone apps' mobile_app.share, saying which device it came from.
    let mut listener = connect(&server, server.initial_token.as_deref().unwrap()).await;
    ok(&mut listener, 1, json!({"type": "subscribe_events", "event_type": "mobile_app.share"})).await;
    ok(
        &mut ws,
        20,
        json!({"type": "runewatt/share", "subject": "Soup", "text": "https://example.com/soup", "device_id": id}),
    )
    .await;
    let event = loop {
        let m = recv(&mut listener).await;
        if m["type"] == "event" {
            break m["event"].clone();
        }
    };
    assert_eq!(event["event_type"], "mobile_app.share");
    assert_eq!(
        event["data"],
        json!({"subject": "Soup", "url": "https://example.com/soup", "device_id": id, "device_name": "Desk"})
    );
    assert!(event["context"]["user_id"].is_string(), "{event}");
    // Scanning a tag fires tag_scanned, for tag triggers.
    ok(&mut listener, 2, json!({"type": "subscribe_events", "event_type": "tag_scanned"})).await;
    ok(&mut ws, 21, json!({"type": "runewatt/tag/scanned", "tag_id": "kitchen", "device_id": id})).await;
    let event = loop {
        let m = recv(&mut listener).await;
        if m["type"] == "event" && m["event"]["event_type"] == "tag_scanned" {
            break m["event"].clone();
        }
    };
    assert_eq!(event["data"], json!({"tag_id": "kitchen", "device_id": id, "device_name": "Desk"}));
    let r = call(&mut ws, 22, json!({"type": "runewatt/tag/scanned", "tag_id": ""})).await;
    assert_eq!(r["error"]["code"], "invalid_format", "{r}");
    let r = call(&mut ws, 23, json!({"type": "runewatt/share", "subject": "Only a title"})).await;
    assert_eq!(r["error"]["code"], "invalid_format", "{r}");
    // A read-only token (a wall tablet's) can't.
    let made =
        ok(&mut ws, 24, json!({"type": "runewatt/tokens/create", "name": "Wall tablet", "scopes": ["states:read:*"]}))
            .await;
    let mut tablet = connect(&server, made["token"].as_str().unwrap()).await;
    let r = call(&mut tablet, 1, json!({"type": "runewatt/share", "text": "hi"})).await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(&mut tablet, 2, json!({"type": "runewatt/tag/scanned", "tag_id": "kitchen"})).await;
    assert_eq!(r["success"], false, "{r}");

    // The action checks what it's given, and says so when nobody named can get it.
    let r = call(
        &mut ws,
        25,
        json!({"type": "call_service", "domain": "notify", "service": "runewatt", "service_data": {}}),
    )
    .await;
    assert_eq!(r["success"], false, "{r}");
    let r = call(
        &mut ws,
        26,
        json!({"type": "call_service", "domain": "notify", "service": "runewatt", "service_data": {"message": "Hi", "target": "nobody"}}),
    )
    .await;
    assert!(r["error"]["message"].as_str().unwrap().contains("nobody named"), "{r}");

    ok(
        &mut ws,
        27,
        json!({"type": "runewatt/push/delete", "device_id": "https://updates.push.services.mozilla.com/wpush/v2/x"}),
    )
    .await;
    assert_eq!(ok(&mut ws, 28, json!({"type": "runewatt/push/list"})).await, json!([]));
}

/// The first-run token's file goes with the token: when it's revoked, and at a start after it
/// was revoked from the command line.
#[tokio::test]
async fn the_first_run_tokens_file_goes_when_it_is_revoked() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(runewatt_server::INITIAL_TOKEN_FILE);
    let s = start(&dir).await;
    let token = s.initial_token.clone().unwrap();
    assert!(file.exists());
    let id = s.auth.token_id_of(&token).unwrap();
    assert!(s.auth.revoke(&id).unwrap());
    for _ in 0..100 {
        if !file.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!file.exists(), "deleted when revoked");
    s.shutdown().await.unwrap();

    // Revoked while the server was stopped: deleted at the next start.
    std::fs::write(&file, format!("{token}\n")).unwrap();
    let s = start(&dir).await;
    assert!(!file.exists(), "deleted at start");
    s.shutdown().await.unwrap();
}
