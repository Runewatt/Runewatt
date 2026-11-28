//! Review M4: an HTTP(S)_PROXY in the environment must not switch off the private-address
//! filter for plugin requests. Own test binary, because it changes process environment.

use runewatt_plugin_host::bridge::HttpRequest;
use runewatt_server::plugins::bridge::NetPolicy;
use runewatt_server::plugins::http::HttpClient;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
#[allow(unsafe_code, reason = "sets the proxy variables (std::env::set_var) before any client exists")]
async fn env_proxy_is_ignored_and_private_names_stay_blocked() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let seen = tokio::spawn(async move {
        let Ok(Ok((mut s, _))) = tokio::time::timeout(std::time::Duration::from_secs(3), l.accept()).await else {
            return String::new();
        };
        let mut buf = vec![0u8; 4096];
        let n = s.read(&mut buf).await.unwrap_or(0);
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 7\r\nconnection: close\r\n\r\nintrnal").await;
        String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or_default().to_string()
    });
    // SAFETY: set before any client exists; this test binary has no other threads using env.
    unsafe {
        for k in ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
            std::env::set_var(k, format!("http://{addr}"));
        }
        std::env::remove_var("NO_PROXY");
        std::env::remove_var("no_proxy");
    }
    let client = HttpClient::new().unwrap();
    let policy = NetPolicy { allow: vec!["*.internal.example".into(), "localhost".into()], allow_insecure_http: true };
    for url in ["http://router.internal.example/admin", "http://localhost/admin"] {
        let req = HttpRequest {
            method: "GET".into(),
            url: url.into(),
            headers: vec![],
            body: None,
            timeout_ms: 3000,
            max_response_bytes: 1 << 20,
        };
        let r = client.fetch(&policy, req).await;
        assert!(r.is_err(), "{url} must not be fetched: {:?}", r.map(|r| r.status));
    }
    let line = seen.await.unwrap();
    assert!(line.is_empty(), "request reached the environment proxy: {line:?}");
}
