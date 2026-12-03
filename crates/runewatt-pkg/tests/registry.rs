//! OCI push/pull and https fetching against an in-process mock registry that
//! implements the distribution API subset ghcr.io uses, including the
//! `WWW-Authenticate: Bearer` token challenge.

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use runewatt_pkg::net::{NetConfig, NetFetcher, OCI_MANIFEST_MEDIA_TYPE, OciManifest};
use runewatt_pkg::{Error, Package, Source, sha256_digest};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Reg {
    blobs: HashMap<String, Vec<u8>>,
    manifests: HashMap<String, Vec<u8>>, // by tag and by digest
    uploads: HashMap<String, ()>,
    token_requests: usize,
    basic_seen: bool,
    /// Serve these bytes instead of the real manifest for any manifest GET.
    evil_manifest: Option<Vec<u8>>,
    /// Redirect blob GETs to /cdn/<digest>.
    redirect_blobs: bool,
}

type S = Arc<Mutex<Reg>>;
const TOKEN: &str = "test-token-123";

async fn serve() -> (String, S) {
    let st: S = Arc::new(Mutex::new(Reg::default()));
    let app = Router::new()
        .route("/token", axum::routing::get(token))
        .route("/cdn/{digest}", axum::routing::get(cdn))
        .route("/files/{name}", axum::routing::get(files))
        .route("/redirect/{kind}", axum::routing::get(redirect))
        .fallback(v2)
        .with_state(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("127.0.0.1:{}", addr.port()), st)
}

async fn token(State(st): State<S>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    let mut s = st.lock().unwrap();
    s.token_requests += 1;
    if headers.get(header::AUTHORIZATION).is_some_and(|v| v.to_str().unwrap_or("").starts_with("Basic ")) {
        s.basic_seen = true;
    }
    assert!(q.get("scope").is_some_and(|sc| sc.starts_with("repository:")), "{q:?}");
    axum::Json(serde_json::json!({ "token": TOKEN })).into_response()
}

async fn cdn(State(st): State<S>, axum::extract::Path(d): axum::extract::Path<String>, headers: HeaderMap) -> Response {
    // Credentials must never be forwarded on blob redirects.
    assert!(headers.get(header::AUTHORIZATION).is_none(), "auth header leaked to CDN");
    match st.lock().unwrap().blobs.get(&d) {
        Some(b) => b.clone().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn files(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    match name.as_str() {
        "big.rwp" => vec![0u8; 3 << 20].into_response(),
        _ => b"hello".to_vec().into_response(),
    }
}

async fn redirect(axum::extract::Path(kind): axum::extract::Path<String>, req: Request) -> Response {
    let host = req.headers().get(header::HOST).unwrap().to_str().unwrap().to_string();
    let port = host.rsplit(':').next().unwrap();
    let loc = match kind.as_str() {
        "same" => "/files/ok.rwp".to_string(),
        _ => format!("http://localhost:{port}/files/ok.rwp"), // different host string
    };
    (StatusCode::FOUND, [(header::LOCATION, loc)]).into_response()
}

fn unauthorized(host: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, format!(r#"Bearer realm="http://{host}/token",service="mock""#))],
    )
        .into_response()
}

async fn v2(State(st): State<S>, method: Method, req: Request) -> Response {
    let host = req.headers().get(header::HOST).unwrap().to_str().unwrap().to_string();
    let authed =
        req.headers().get(header::AUTHORIZATION).is_some_and(|v| v.to_str().unwrap_or("") == format!("Bearer {TOKEN}"));
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let Some(rest) = path.strip_prefix("/v2/") else { return StatusCode::NOT_FOUND.into_response() };
    if !authed {
        return unauthorized(&host);
    }
    let body: Bytes = axum::body::to_bytes(req.into_body(), 64 << 20).await.unwrap();
    let mut s = st.lock().unwrap();
    if let Some((repo, _)) = rest.split_once("/blobs/uploads/") {
        if method == Method::POST {
            let id = format!("u{}", s.uploads.len());
            s.uploads.insert(id.clone(), ());
            return (StatusCode::ACCEPTED, [(header::LOCATION, format!("/v2/{repo}/blobs/uploads/{id}"))])
                .into_response();
        }
        if method == Method::PUT {
            let digest = query.split('&').find_map(|kv| kv.strip_prefix("digest=")).unwrap().replace("%3A", ":");
            assert_eq!(sha256_digest(&body), digest, "client sent wrong digest");
            s.blobs.insert(digest, body.to_vec());
            return StatusCode::CREATED.into_response();
        }
    }
    if let Some((_, digest)) = rest.split_once("/blobs/") {
        if s.redirect_blobs && method == Method::GET {
            return (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, format!("/cdn/{digest}"))]).into_response();
        }
        return match (s.blobs.get(digest), method) {
            (Some(_), Method::HEAD) => StatusCode::OK.into_response(),
            (Some(b), _) => b.clone().into_response(),
            (None, _) => StatusCode::NOT_FOUND.into_response(),
        };
    }
    if let Some((_, reference)) = rest.split_once("/manifests/") {
        if method == Method::PUT {
            let digest = sha256_digest(&body);
            s.manifests.insert(reference.to_string(), body.to_vec());
            s.manifests.insert(digest.clone(), body.to_vec());
            return (StatusCode::CREATED, [("Docker-Content-Digest", digest)]).into_response();
        }
        if let Some(evil) = &s.evil_manifest {
            return Response::builder()
                .header(header::CONTENT_TYPE, OCI_MANIFEST_MEDIA_TYPE)
                .body(Body::from(evil.clone()))
                .unwrap();
        }
        return match s.manifests.get(reference) {
            Some(m) => Response::builder()
                .header(header::CONTENT_TYPE, OCI_MANIFEST_MEDIA_TYPE)
                .body(Body::from(m.clone()))
                .unwrap(),
            None => StatusCode::NOT_FOUND.into_response(),
        };
    }
    StatusCode::NOT_FOUND.into_response()
}

fn fetcher() -> NetFetcher {
    let mut cfg = NetConfig { allow_insecure_loopback: true, use_env_proxy: false, ..NetConfig::default() };
    cfg.max_package_bytes = 2 << 20;
    NetFetcher::new(cfg).unwrap()
}

fn sample_rwp() -> Vec<u8> {
    let m: runewatt_pkg::Manifest = serde_json::from_value(serde_json::json!({
        "manifest_version": 1, "id": "io.github.alice.thermo", "name": "Thermo",
        "version": "1.2.0", "api": "0.1.0", "domains": ["thermo"], "repository": "https://github.com/alice/thermo",
    }))
    .unwrap();
    let mut files = BTreeMap::new();
    // Minimal component header (`\0asm` + component layer version).
    files.insert("plugin.wasm".to_string(), vec![0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00]);
    Package::build(m, files).unwrap().to_bytes().unwrap()
}

#[tokio::test]
async fn push_then_pull_roundtrip_with_token_auth() {
    let (host, st) = serve().await;
    let f = fetcher();
    let rwp = sample_rwp();
    let r = f.push_package(&format!("{host}/alice/thermo"), &rwp).await.unwrap();
    assert!(r.reference.starts_with(&format!("{host}/alice/thermo@sha256:")));
    assert_eq!(r.tag_reference, format!("{host}/alice/thermo:1.2.0"));
    assert_eq!(r.package_sha256, sha256_digest(&rwp));
    assert!(st.lock().unwrap().token_requests >= 1);

    // Layout: CNCF wasm config + wasm layer + Runewatt package layer.
    let manifest: OciManifest = serde_json::from_slice(&st.lock().unwrap().manifests["1.2.0"]).unwrap();
    assert_eq!(manifest.config.media_type, "application/vnd.wasm.config.v0+json");
    assert_eq!(manifest.layers[0].media_type, "application/wasm");
    assert_eq!(manifest.layers[1].media_type, "application/vnd.runewatt.package.v1+zip");
    assert_eq!(manifest.annotations["dev.runewatt.plugin.id"], "io.github.alice.thermo");

    // Pull by digest through the generic Source API.
    let pulled = f.fetch(&Source::Oci { reference: r.reference.clone() }).await.unwrap();
    assert_eq!(pulled, rwp);

    // Pushing again is idempotent (blobs exist -> HEAD short-circuits).
    let r2 = f.push_package(&format!("{host}/alice/thermo"), &rwp).await.unwrap();
    assert_eq!(r2.manifest_digest, r.manifest_digest);

    // Blob redirects to a CDN path are followed without forwarding credentials.
    st.lock().unwrap().redirect_blobs = true;
    let fresh = fetcher(); // no cached token, but the CDN must not see one anyway
    assert_eq!(fresh.pull_oci(&r.reference).await.unwrap(), rwp);
}

#[tokio::test]
async fn tag_only_and_malformed_refs_are_refused() {
    let (host, _st) = serve().await;
    let f = fetcher();
    let err = f.pull_oci(&format!("{host}/alice/thermo:1.2.0")).await.unwrap_err();
    assert!(err.to_string().contains("pinned by digest"), "{err}");
    // Through Source::validate as well.
    assert!(f.fetch(&Source::Oci { reference: format!("{host}/alice/thermo:latest") }).await.is_err());
    assert!(f.pull_oci("alice/thermo@sha256:00").await.is_err());
}

#[tokio::test]
async fn manifest_digest_mismatch_is_refused() {
    let (host, st) = serve().await;
    let f = fetcher();
    let r = f.push_package(&format!("{host}/alice/thermo"), &sample_rwp()).await.unwrap();
    // Registry (or a MITM) serves different manifest bytes for the pinned digest.
    let mut m: serde_json::Value = serde_json::from_slice(&st.lock().unwrap().manifests["1.2.0"]).unwrap();
    m["annotations"]["evil"] = "1".into();
    st.lock().unwrap().evil_manifest = Some(serde_json::to_vec(&m).unwrap());
    match f.pull_oci(&r.reference).await {
        Err(Error::Digest { what, .. }) => assert!(what.contains("OCI manifest")),
        other => panic!("expected digest error, got {other:?}"),
    }
}

/// Serve a crafted manifest whose own digest we pin, to exercise layer checks.
async fn pin_crafted(st: &S, host: &str, manifest: serde_json::Value) -> String {
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let d = sha256_digest(&bytes);
    st.lock().unwrap().manifests.insert(d.clone(), bytes);
    format!("{host}/alice/thermo@{d}")
}

#[tokio::test]
async fn layer_checks_media_type_size_and_digest() {
    let (host, st) = serve().await;
    let f = fetcher();
    let rwp = sample_rwp();
    let config = serde_json::json!({"mediaType": "application/vnd.wasm.config.v0+json", "digest": sha256_digest(b"{}"), "size": 2});
    let layer = |media: &str, digest: String, size: u64| serde_json::json!({"mediaType": media, "digest": digest, "size": size});
    st.lock().unwrap().blobs.insert(sha256_digest(&rwp), rwp.clone());

    // Wrong config media type (e.g. a container image).
    let r = pin_crafted(&st, &host, serde_json::json!({
        "schemaVersion": 2, "mediaType": OCI_MANIFEST_MEDIA_TYPE,
        "config": {"mediaType": "application/vnd.oci.image.config.v1+json", "digest": sha256_digest(b"{}"), "size": 2},
        "layers": [layer("application/vnd.runewatt.package.v1+zip", sha256_digest(&rwp), rwp.len() as u64)],
    })).await;
    assert!(f.pull_oci(&r).await.unwrap_err().to_string().contains("not a wasm artifact"));

    // No Runewatt layer.
    let r = pin_crafted(
        &st,
        &host,
        serde_json::json!({
            "schemaVersion": 2, "config": config,
            "layers": [layer("application/wasm", sha256_digest(&rwp), rwp.len() as u64)],
        }),
    )
    .await;
    assert!(f.pull_oci(&r).await.unwrap_err().to_string().contains("no application/vnd.runewatt.package.v1+zip layer"));

    // Oversized layer is refused before download.
    let r = pin_crafted(
        &st,
        &host,
        serde_json::json!({
            "schemaVersion": 2, "config": config,
            "layers": [layer("application/vnd.runewatt.package.v1+zip", sha256_digest(&rwp), 50 << 20)],
        }),
    )
    .await;
    assert!(matches!(f.pull_oci(&r).await, Err(Error::Limit(_))));

    // Layer digest that doesn't match the served bytes.
    let fake = sha256_digest(b"something else");
    st.lock().unwrap().blobs.insert(fake.clone(), rwp.clone());
    let r = pin_crafted(
        &st,
        &host,
        serde_json::json!({
            "schemaVersion": 2, "config": config,
            "layers": [layer("application/vnd.runewatt.package.v1+zip", fake, rwp.len() as u64)],
        }),
    )
    .await;
    assert!(matches!(f.pull_oci(&r).await, Err(Error::Digest { .. })));

    // Size in manifest lies (smaller than served).
    let r = pin_crafted(
        &st,
        &host,
        serde_json::json!({
            "schemaVersion": 2, "config": config,
            "layers": [layer("application/vnd.runewatt.package.v1+zip", sha256_digest(&rwp), 10)],
        }),
    )
    .await;
    assert!(f.pull_oci(&r).await.is_err());
}

#[tokio::test]
async fn https_redirects_size_caps_and_scheme_policy() {
    let (host, _st) = serve().await;
    let f = fetcher();
    // Same-host redirect is followed.
    assert_eq!(f.fetch_https(&format!("http://{host}/redirect/same"), 1 << 20).await.unwrap(), b"hello");
    // Cross-host redirect (127.0.0.1 -> localhost) is refused.
    let err = f.fetch_https(&format!("http://{host}/redirect/cross"), 1 << 20).await.unwrap_err();
    assert!(err.to_string().contains("refusing redirect"), "{err}");
    // Size cap.
    assert!(matches!(f.fetch_https(&format!("http://{host}/files/big.rwp"), 1 << 20).await, Err(Error::Limit(_))));
    // Without the loopback opt-in, http and private addresses are refused.
    let strict = NetFetcher::new(NetConfig { use_env_proxy: false, ..NetConfig::default() }).unwrap();
    assert!(strict.fetch_https(&format!("http://{host}/files/ok.rwp"), 1 << 20).await.is_err());
    let err = strict.fetch_https("https://127.0.0.1/x.rwp", 1 << 20).await.unwrap_err();
    assert!(err.to_string().contains("non-public"), "{err}");
    let err = strict.fetch_https("https://169.254.169.254/latest/meta-data", 1 << 20).await.unwrap_err();
    assert!(err.to_string().contains("non-public"), "{err}");
}

#[tokio::test]
async fn push_uses_basic_credentials_for_token() {
    let (host, st) = serve().await;
    let mut cfg = NetConfig { allow_insecure_loopback: true, use_env_proxy: false, ..NetConfig::default() };
    cfg.credentials.insert(host.clone(), ("x-access-token".into(), "ghp_secret".into()));
    let f = NetFetcher::new(cfg).unwrap();
    f.push_package(&format!("{host}/alice/thermo:edge"), &sample_rwp()).await.unwrap();
    assert!(st.lock().unwrap().basic_seen, "token request should carry basic auth");
    assert!(st.lock().unwrap().manifests.contains_key("edge"));
}

#[tokio::test]
async fn private_pull_refuses_a_cross_origin_credential_challenge() {
    let (other_host, other) = serve().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let app = Router::new().fallback(move || {
        let realm = other_host.clone();
        async move { unauthorized(&realm) }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut cfg = NetConfig { allow_insecure_loopback: true, use_env_proxy: false, ..Default::default() };
    cfg.credentials.insert(host.clone(), ("alice".into(), "private-token".into()));
    let net = NetFetcher::new(cfg).unwrap();
    let error = net
        .fetch(&Source::Oci { reference: format!("{host}/owner/plugin@sha256:{}", "0".repeat(64)) })
        .await
        .unwrap_err();
    assert!(error.to_string().contains("untrusted token endpoint"), "{error}");
    assert_eq!(other.lock().unwrap().token_requests, 0);
}
