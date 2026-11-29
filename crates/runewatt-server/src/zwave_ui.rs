//! Z-Wave JS UI's own web page, through Runewatt.
//!
//! Z-Wave JS UI listens on `127.0.0.1` only. An admin asks for a link
//! (`runewatt/radios/zwave/ui`) and gets `/api/radios/zwave/ui/<ticket>/`: everything under it,
//! websockets included, is passed to Z-Wave JS UI as it is. Its page uses relative paths only, so
//! it works under that prefix unchanged. The ticket is the key (a browser opening a page sends no
//! bearer token), it's long and random, and it stops working after a few hours or when Z-Wave
//! stops.
//!
//! The page is Z-Wave JS UI's own code running at Runewatt's address. That gives it nothing it
//! hasn't got already: it's the program Runewatt runs, on this machine, with its own files.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::Body;
use axum::extract::ws::{Message as Ax, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Path, Request};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::MethodFilter;
use futures::{SinkExt, StreamExt};
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use tokio_tungstenite::tungstenite::Message as Tg;

use crate::zwave::Zwave;

/// Where the links start.
pub const BASE: &str = "/api/radios/zwave/ui";

/// Its page needs inline scripts and styles of its own; nothing outside this address.
const CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; frame-ancestors 'self'; \
form-action 'self'";

fn gone() -> Response {
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "This link to Z-Wave JS UI doesn't work any more: it lasts a few hours, and only while Z-Wave runs. \
         Open it again from Settings › Radios.",
    )
        .into_response()
}

/// Headers that belong to one connection, not to what's asked or answered.
fn hop(h: &HeaderName) -> bool {
    matches!(
        h.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

/// What's passed on from the browser: not where it was going, nor Runewatt's own credentials.
fn passed_on(h: &HeaderName) -> bool {
    !hop(h)
        && !matches!(h.as_str(), "host" | "authorization" | "cookie" | "origin" | "referer" | "forwarded")
        && !h.as_str().starts_with("x-forwarded-")
}

fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default()
    })
}

/// A `Location` from Z-Wave JS UI, as the browser should see it.
fn relocate(loc: &str, port: u16, ticket: &str) -> String {
    let local = format!("http://127.0.0.1:{port}");
    let path = loc.strip_prefix(&local).unwrap_or(loc);
    if path.starts_with('/') && !path.starts_with("//") { format!("{BASE}/{ticket}{path}") } else { path.to_owned() }
}

/// The path and query to ask Z-Wave JS UI for.
fn upstream_path(rest: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!("/{rest}?{q}"),
        None => format!("/{rest}"),
    }
}

async fn proxy(z: Arc<Zwave>, params: HashMap<String, String>, req: Request) -> Response {
    let ticket = params.get("ticket").map(String::as_str).unwrap_or_default();
    let Some(port) = z.ui_port_for(ticket) else { return gone() };
    let rest = params.get("rest").map(String::as_str).unwrap_or_default();
    let path = upstream_path(rest, req.uri().query());
    let wants_ws = req
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    if wants_ws {
        let (mut parts, _) = req.into_parts();
        return match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
            Ok(ws) => {
                let url = format!("ws://127.0.0.1:{port}{path}");
                ws.on_upgrade(move |socket| bridge(socket, url)).into_response()
            }
            Err(e) => e.into_response(),
        };
    }
    let (parts, body) = req.into_parts();
    let mut out = client().request(parts.method.clone(), format!("http://127.0.0.1:{port}{path}"));
    for (k, v) in &parts.headers {
        if passed_on(k) {
            out = out.header(k, v);
        }
    }
    if parts.method != Method::GET && parts.method != Method::HEAD {
        out = out.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }
    let answer = match out.send().await {
        Ok(a) => a,
        Err(e) => {
            tracing::debug!("Z-Wave JS UI didn't answer: {e}");
            return (StatusCode::BAD_GATEWAY, "Z-Wave JS UI didn't answer. It may be starting; try again in a moment.")
                .into_response();
        }
    };
    let mut headers = HeaderMap::new();
    for (k, v) in answer.headers() {
        if hop(k) {
            continue;
        }
        if k == header::LOCATION
            && let Some(moved) = v.to_str().ok().map(|l| relocate(l, port, ticket))
            && let Ok(v) = HeaderValue::from_str(&moved)
        {
            headers.insert(header::LOCATION, v);
            continue;
        }
        headers.append(k, v.clone());
    }
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    // Links out of the page don't carry the ticket with them.
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    let status = answer.status();
    let mut r = Response::new(Body::from_stream(answer.bytes_stream()));
    *r.status_mut() = status;
    *r.headers_mut() = headers;
    r
}

/// Messages both ways until either side closes.
async fn bridge(browser: WebSocket, url: String) {
    let Ok((upstream, _)) = tokio_tungstenite::connect_async(&url).await else {
        tracing::debug!("couldn't open Z-Wave JS UI's websocket");
        return;
    };
    let (mut b_tx, mut b_rx) = browser.split();
    let (mut u_tx, mut u_rx) = upstream.split();
    let to_upstream = async {
        while let Some(Ok(m)) = b_rx.next().await {
            let m = match m {
                Ax::Text(t) => Tg::text(t.as_str()),
                Ax::Binary(b) => Tg::binary(b),
                Ax::Ping(b) => Tg::Ping(b),
                Ax::Pong(b) => Tg::Pong(b),
                Ax::Close(_) => break,
            };
            if u_tx.send(m).await.is_err() {
                break;
            }
        }
        let _ = u_tx.close().await;
    };
    let to_browser = async {
        while let Some(Ok(m)) = u_rx.next().await {
            let m = match m {
                Tg::Text(t) => Ax::Text(t.as_str().into()),
                Tg::Binary(b) => Ax::Binary(b),
                Tg::Ping(b) => Ax::Ping(b),
                Tg::Pong(b) => Ax::Pong(b),
                Tg::Close(_) => break,
                Tg::Frame(_) => continue,
            };
            if b_tx.send(m).await.is_err() {
                break;
            }
        }
        let _ = b_tx.close().await;
    };
    tokio::select! {
        () = to_upstream => {}
        () = to_browser => {}
    }
}

pub fn routes(z: Arc<Zwave>) -> Vec<RouteSpec> {
    let mut v = Vec::new();
    // Without the slash, relative paths in the page would miss the ticket.
    v.push(
        RouteSpec::get(
            &format!("{BASE}/{{ticket}}"),
            "zwave_ui_root",
            "radios",
            Need::Public,
            "Z-Wave JS UI's page (moves to the same path with a slash)",
            || {
                axum::routing::get(|Path(t): Path<String>| async move {
                    (StatusCode::FOUND, [(header::LOCATION, format!("{BASE}/{t}/"))]).into_response()
                })
            },
        )
        .hidden()
        .not_for_agents(),
    );
    let methods = [Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE];
    for path in [format!("{BASE}/{{ticket}}/"), format!("{BASE}/{{ticket}}/{{*rest}}")] {
        for m in &methods {
            let z = z.clone();
            let filter = MethodFilter::try_from(m.clone()).expect("a plain method");
            let op =
                format!("zwave_ui_{}{}", m.as_str().to_lowercase(), if path.ends_with('/') { "_root" } else { "" });
            v.push(
                RouteSpec::new(
                    m.clone(),
                    &path,
                    &op,
                    "radios",
                    Need::Public,
                    "Z-Wave JS UI's own page, with a link from runewatt/radios/zwave/ui (the ticket is the key)",
                    move || {
                        let z = z.clone();
                        axum::routing::on(filter, move |Path(p): Path<HashMap<String, String>>, req: Request| {
                            proxy(z.clone(), p, req)
                        })
                    },
                )
                .hidden()
                .not_for_agents(),
            );
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_stay_under_the_ticket() {
        assert_eq!(relocate("/settings", 5000, "abc"), "/api/radios/zwave/ui/abc/settings");
        assert_eq!(relocate("http://127.0.0.1:5000/x?y=1", 5000, "abc"), "/api/radios/zwave/ui/abc/x?y=1");
        assert_eq!(relocate("settings", 5000, "abc"), "settings");
        assert_eq!(relocate("https://example.com/", 5000, "abc"), "https://example.com/");
        assert_eq!(relocate("//example.com/", 5000, "abc"), "//example.com/");
    }

    #[test]
    fn passes_on_only_what_it_should() {
        for h in ["accept", "content-type", "content-length", "accept-encoding", "sec-websocket-key"] {
            assert!(passed_on(&HeaderName::from_static(h)), "{h}");
        }
        for h in ["host", "authorization", "cookie", "connection", "x-forwarded-for", "origin", "upgrade"] {
            assert!(!passed_on(&HeaderName::from_static(h)), "{h}");
        }
        assert_eq!(upstream_path("", None), "/");
        assert_eq!(upstream_path("socket.io/", Some("EIO=4&transport=polling")), "/socket.io/?EIO=4&transport=polling");
    }

    fn zwave() -> (Arc<Zwave>, tempfile::TempDir) {
        let broker = crate::mqtt_broker::Broker::new(crate::mqtt_broker::MqttOptions {
            password: "a-long-password".into(),
            ..crate::mqtt_broker::MqttOptions::default()
        });
        let d = tempfile::tempdir().unwrap();
        (Zwave::new(d.path(), broker, crate::mqtt_broker::MqttOptions::default()), d)
    }

    async fn serve(app: axum::Router) -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        port
    }

    #[tokio::test]
    async fn passes_pages_and_websockets_through() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        // Z-Wave JS UI, as far as this is concerned.
        let upstream = axum::Router::new()
            .route(
                "/hello",
                axum::routing::get(|h: HeaderMap, q: axum::extract::RawQuery| async move {
                    let leaked = h.contains_key(header::AUTHORIZATION) || h.contains_key(header::COOKIE);
                    (
                        [("x-up", "1")],
                        format!("hi {} {}", q.0.unwrap_or_default(), if leaked { "leaked" } else { "clean" }),
                    )
                }),
            )
            .route("/move", axum::routing::get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/hello")]) }))
            .route(
                "/echo",
                axum::routing::post(|b: Body| async move {
                    let mut n = 0;
                    let mut s = b.into_data_stream();
                    while let Some(Ok(c)) = s.next().await {
                        n += c.len();
                    }
                    n.to_string()
                }),
            )
            .route(
                "/ws",
                axum::routing::get(|ws: WebSocketUpgrade| async move {
                    ws.on_upgrade(|mut s| async move {
                        while let Some(Ok(m)) = s.next().await {
                            if let Ax::Text(t) = m {
                                let _ = s.send(Ax::Text(format!("echo {}", t.as_str()).into())).await;
                            }
                        }
                    })
                }),
            );
        let up = serve(upstream).await;
        let (z, _d) = zwave();
        let front = axum::Router::new().route(
            &format!("{BASE}/{{ticket}}/{{*rest}}"),
            axum::routing::any({
                let z = z.clone();
                move |Path(p): Path<HashMap<String, String>>, req: Request| proxy(z.clone(), p, req)
            }),
        );
        let port = serve(front).await;
        let c = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().build().unwrap();
        let at = |t: &str, rest: &str| format!("http://127.0.0.1:{port}{BASE}/{t}/{rest}");

        // No link yet: nothing gets through.
        let r = c.get(at("nope", "hello")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);

        z.pretend_running(up);
        let link = z.ui_link().unwrap();
        let t = link.trim_start_matches(BASE).trim_matches('/').to_owned();
        let r = c
            .get(at(&t, "hello?a=1"))
            .header(header::AUTHORIZATION, "Bearer runewatt-token")
            .header(header::COOKIE, "x=1")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()["x-up"], "1");
        assert_eq!(r.headers()[header::REFERRER_POLICY], "no-referrer");
        assert!(r.headers().contains_key(header::CONTENT_SECURITY_POLICY));
        assert_eq!(r.text().await.unwrap(), "hi a=1 clean");

        let r = c.get(at(&t, "move")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::FOUND);
        assert_eq!(r.headers()[header::LOCATION], format!("{BASE}/{t}/hello"));

        let body = vec![7u8; 3 * 1024 * 1024];
        let r = c.post(at(&t, "echo")).body(body.clone()).send().await.unwrap();
        assert_eq!(r.text().await.unwrap(), body.len().to_string());

        let (mut ws, _) =
            tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}{BASE}/{t}/ws")).await.unwrap();
        ws.send(Tg::text("ping")).await.unwrap();
        let m = ws.next().await.unwrap().unwrap();
        assert_eq!(m.into_text().unwrap().as_str(), "echo ping");

        // Turned off: the link stops working.
        z.pretend_stopped();
        let r = c.get(at(&t, "hello")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn declares_every_method_it_answers() {
        let broker = crate::mqtt_broker::Broker::new(crate::mqtt_broker::MqttOptions {
            password: "a-long-password".into(),
            ..crate::mqtt_broker::MqttOptions::default()
        });
        let d = tempfile::tempdir().unwrap();
        let z = Zwave::new(d.path(), broker, crate::mqtt_broker::MqttOptions::default());
        let r = routes(z);
        assert_eq!(r.len(), 11);
        assert!(r.iter().all(|s| s.need == Need::Public && s.hidden));
        let ops: std::collections::HashSet<_> = r.iter().map(|s| s.operation_id.clone()).collect();
        assert_eq!(ops.len(), r.len());
    }
}
