//! The "refuses hosts that resolve to private addresses" check lives in reqwest's DNS resolver.
//! reqwest honours HTTP(S)_PROXY from the environment by default, and with a proxy the target
//! name is never resolved locally, so the check silently disappears.
use runewatt_plugin_host::bridge::HttpRequest;
use runewatt_server::plugins::bridge::NetPolicy;
use runewatt_server::plugins::http::HttpClient;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn private_ip_check_bypassed_by_env_proxy() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let seen = tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = s.read(&mut buf).await.unwrap();
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 7\r\nconnection: close\r\n\r\nintrnal").await;
        String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or_default().to_string()
    });
    // SAFETY: single-threaded test setup before the client exists.
    unsafe {
        std::env::set_var("HTTP_PROXY", format!("http://{addr}"));
        std::env::set_var("http_proxy", format!("http://{addr}"));
        std::env::remove_var("NO_PROXY");
        std::env::remove_var("no_proxy");
    }
    let client = HttpClient::new().unwrap();
    let policy = NetPolicy { allow: vec!["*.internal.example".into()], allow_insecure_http: true };
    let req = HttpRequest {
        method: "GET".into(),
        url: "http://router.internal.example/admin".into(),
        headers: vec![],
        body: None,
        timeout_ms: 3000,
        max_response_bytes: 1 << 20,
    };
    let r = client.fetch(&policy, req).await;
    let line = seen.await.unwrap();
    println!("proxy saw: {line:?}\nfetch result: {:?}", r.as_ref().map(|r| (r.status, String::from_utf8_lossy(&r.body).to_string())));
    assert!(line.contains("router.internal.example"), "request never reached the proxy");
    assert!(r.is_ok(), "name that does not resolve at all was fetched");
}
