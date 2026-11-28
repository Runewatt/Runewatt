//! Dashboards end to end: a signed theme pack installed through the plugin path, its themes,
//! templates and re-encoded images served over `runewatt/dashboards/*`, dashboard CRUD, and scope
//! enforcement (default deny, entity filtering).

use base64::Engine as _;
use futures::{SinkExt, StreamExt};
use runewatt_api::auth::TokenKind;
use runewatt_api::scope::ScopeSet;
use runewatt_server::plugins::{self, Grants, PluginOptions};
use runewatt_server::{Server, ServerOptions};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

const ARCADE: &str = "dev.runewatt.examples.theme_neon_arcade";

fn plugins_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
}

fn dist(name: &str) -> PathBuf {
    let p = plugins_dir().join("dist").join(name);
    assert!(p.exists(), "{} missing — run plugins/build.sh first", p.display());
    p
}

async fn start(dir: &tempfile::TempDir) -> Server {
    plugins::cli_trust_add(dir.path(), &plugins_dir().join("dev-keys/dev.pub.json")).unwrap();
    plugins::cli_install(dir.path(), &dist("theme-neon-arcade.rwp"), Grants::All, false, None).unwrap();
    runewatt_server::start(ServerOptions {
        config_dir: dir.path().to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        demo: true,
        plugins: PluginOptions { indexes: vec![dist("index.json")], ..Default::default() },
        ..Default::default()
    })
    .await
    .unwrap()
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Client {
    ws: Ws,
    next: u64,
}

impl Client {
    async fn connect(server: &Server, token: &str) -> Self {
        let (mut ws, _) =
            tokio_tungstenite::connect_async(format!("ws://{}/api/websocket", server.local_addr)).await.unwrap();
        ws.next().await;
        let mut c = Client { ws, next: 1 };
        c.send(json!({"type": "auth", "access_token": token})).await;
        assert_eq!(c.recv().await["type"], "auth_ok");
        c
    }
    async fn send(&mut self, v: Value) {
        self.ws.send(Message::Text(v.to_string().into())).await.unwrap();
    }
    async fn recv(&mut self) -> Value {
        loop {
            let m = tokio::time::timeout(Duration::from_secs(30), self.ws.next())
                .await
                .expect("ws timeout")
                .unwrap()
                .unwrap();
            if let Message::Text(t) = m {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }
    async fn cmd(&mut self, mut v: Value) -> Value {
        let id = self.next;
        self.next += 1;
        v["id"] = json!(id);
        self.send(v).await;
        loop {
            let m = self.recv().await;
            if m["id"] == id && m["type"] == "result" {
                return m;
            }
        }
    }
    async fn ok(&mut self, v: Value) -> Value {
        let m = self.cmd(v.clone()).await;
        assert_eq!(m["success"], true, "{v} -> {m}");
        m["result"].clone()
    }
    async fn fails(&mut self, v: Value) -> Value {
        let m = self.cmd(v.clone()).await;
        assert_eq!(m["success"], false, "{v} should fail -> {m}");
        m["error"].clone()
    }
}

#[tokio::test]
async fn theme_packs_are_verified_once_until_the_store_changes() {
    // v0.3 review L4: every themes, templates or asset request used to re-read and re-verify
    // every pack from disk.
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner = server.initial_token.clone().unwrap();
    let mut c = Client::connect(&server, &owner).await;
    let p = server.plugins.clone().unwrap();
    let mut seen = Vec::new();

    seen.push(c.ok(json!({"type": "runewatt/dashboards/themes/list"})).await);
    let base = p.theme_verifications();
    for _ in 0..20 {
        seen.push(c.ok(json!({"type": "runewatt/dashboards/themes/list"})).await);
        seen.push(c.ok(json!({"type": "runewatt/dashboards/templates/list"})).await);
    }
    assert_eq!(p.theme_verifications(), base, "nothing changed, so nothing is re-verified");
    let packs = |v: &Value| v.as_array().unwrap().iter().filter(|t| t["source"] == "pack").count();
    assert_eq!(packs(&seen[0]), 2);

    // Remove the pack's signer from the trust store: the next request verifies again, and the
    // pack's themes are gone.
    for e in std::fs::read_dir(dir.path().join("plugins/trust")).unwrap() {
        std::fs::remove_file(e.unwrap().path()).unwrap();
    }
    let themes = c.ok(json!({"type": "runewatt/dashboards/themes/list"})).await;
    assert_eq!(p.theme_verifications(), base + 1);
    assert_eq!(packs(&themes), 0, "an untrusted pack's themes must not be served from the cache");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn theme_pack_install_themes_templates_assets_and_crud() {
    let dir = tempfile::tempdir().unwrap();
    let server = start(&dir).await;
    let owner = server.initial_token.clone().unwrap();
    let mut c = Client::connect(&server, &owner).await;

    // The pack shows up as an active theme pack with no permissions.
    let list = c.ok(json!({"type": "runewatt/plugins/list"})).await;
    let pack = list.as_array().unwrap().iter().find(|p| p["plugin_id"] == ARCADE).cloned().expect("pack listed");
    assert_eq!(pack["kind"], "theme");
    assert_eq!(pack["status"], "active");
    assert_eq!(pack["category"], "theme");
    assert_eq!(pack["capabilities"], json!([]));
    assert_eq!(pack["theme_pack"]["themes"].as_array().unwrap().len(), 2);

    // Its themes, with the image reference rewritten to a served asset id.
    let themes = c.ok(json!({"type": "runewatt/dashboards/themes/list"})).await;
    let arcade =
        themes.as_array().unwrap().iter().find(|t| t["ref"] == format!("pack:{ARCADE}/neon-arcade")).cloned().unwrap();
    let asset = arcade["theme"]["background"]["asset"].as_str().unwrap().to_owned();
    let asset_id = asset.strip_prefix("asset:").expect("rewritten to asset id");
    let img = c.ok(json!({"type": "runewatt/dashboards/asset", "asset_id": asset_id})).await;
    assert_eq!(img["content_type"], "image/jpeg");
    let bytes = base64::engine::general_purpose::STANDARD.decode(img["data"].as_str().unwrap()).unwrap();
    assert!(bytes.starts_with(&[0xFF, 0xD8, 0xFF]));
    c.fails(json!({"type": "runewatt/dashboards/asset", "asset_id": "../../../etc/passwd"})).await;
    c.fails(json!({"type": "runewatt/dashboards/asset", "asset_id": "0".repeat(64)})).await;

    // Templates: listed with the services their actions call; adopting makes a dashboard.
    let templates = c.ok(json!({"type": "runewatt/dashboards/templates/list"})).await;
    let t = &templates.as_array().unwrap()[0];
    assert_eq!(t["template_id"], "game-night");
    assert!(
        t["actions"].as_array().unwrap().iter().any(|a| a["service"] == "light.turn_on" && a["sensitive"] == false)
    );
    let adopted = c
        .ok(json!({"type": "runewatt/dashboards/templates/adopt", "pack_id": ARCADE, "template_id": "game-night"}))
        .await;
    assert_eq!(adopted["id"], "game-night");
    assert_eq!(adopted["theme"], format!("pack:{ARCADE}/neon-arcade"));

    // Home is generated until saved.
    let dl = c.ok(json!({"type": "runewatt/dashboards/list"})).await;
    assert_eq!(dl[0]["dashboard_id"], "home");
    assert_eq!(dl[0]["generated"], true);
    let home = json!({"format": 1, "id": "home", "title": "Home", "sections": [{"id": "living", "title": "Living room", "cards": [
        {"id": "lamp", "type": "toggle", "entity": "light.living_room"},
        {"id": "sun", "type": "tile", "entity": "sensor.sun_elevation"},
    ]}]});
    c.ok(json!({"type": "runewatt/dashboards/save", "dashboard": home})).await;
    let got = c.ok(json!({"type": "runewatt/dashboards/get", "dashboard_id": "home"})).await;
    assert!(got.get("generated").is_none());

    // Invalid documents are refused with HA's error code, nothing written.
    let e = c
        .fails(json!({"type": "runewatt/dashboards/save", "dashboard": {"format": 1, "id": "x", "title": "X",
        "sections": [{"id": "s", "cards": [{"id": "a", "type": "html", "entity": "light.x"}]}]}}))
        .await;
    assert_eq!(e["code"], "invalid_format");
    let e = c.fails(json!({"type": "runewatt/dashboards/themes/save", "theme": {"format": 1, "id": "evil", "name": "Evil", "scheme": "dark",
        "palette": {"bg": "url(//evil)"}}})).await;
    assert_eq!(e["code"], "invalid_format");

    // Duplicate, export/import, delete.
    let copy = c
        .ok(json!({"type": "runewatt/dashboards/duplicate", "dashboard_id": "game-night", "title": "Game night 2"}))
        .await;
    let doc = c.ok(json!({"type": "runewatt/dashboards/export", "dashboard_id": copy["id"]})).await;
    let imported = c.ok(json!({"type": "runewatt/dashboards/import", "document": doc})).await;
    assert_ne!(imported["id"], copy["id"]);
    c.ok(json!({"type": "runewatt/dashboards/delete", "dashboard_id": imported["id"]})).await;

    // Scope enforcement: a read-only, lights-only token.
    let owner_id = server.auth.users().into_iter().find(|u| u.is_owner).unwrap().id;
    let scopes = ScopeSet::parse_all(&["dashboards:read", "states:read:light.*"]).unwrap();
    let (_, limited) = server.auth.create_token_with(&owner_id, "wall tablet", &scopes, TokenKind::User, None).unwrap();
    let mut t = Client::connect(&server, &limited).await;
    let filtered = t.ok(json!({"type": "runewatt/dashboards/get", "dashboard_id": "home"})).await;
    let ids: Vec<&str> =
        filtered["sections"][0]["cards"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec!["lamp"], "the sensor card must be hidden from a lights-only token");
    let e = t.fails(json!({"type": "runewatt/dashboards/save", "dashboard": got})).await;
    assert_eq!(e["code"], "unauthorized");
    t.fails(json!({"type": "runewatt/dashboards/themes/save", "theme": arcade["theme"]})).await;
    t.fails(json!({"type": "runewatt/dashboards/delete", "dashboard_id": "home"})).await;

    // Uninstalling the pack removes its themes and templates.
    c.ok(json!({"type": "runewatt/plugins/uninstall", "plugin_id": ARCADE})).await;
    let themes = c.ok(json!({"type": "runewatt/dashboards/themes/list"})).await;
    assert!(themes.as_array().unwrap().iter().all(|t| t["source"] != "pack"));
    assert_eq!(c.ok(json!({"type": "runewatt/dashboards/templates/list"})).await, json!([]));

    server.shutdown().await.unwrap();
}
