//! Review 4 (v0.4 gate), data services, finding M3.
//! Belongs in: crates/runewatt-server/tests/review4_mqtt_preauth_hold.rs
//! Opens TCP sockets on 127.0.0.1 only. Takes about 15 s.
//!
//! PROOF: passes while the bug reproduces.
//!
//! Before CONNECT is accepted, the broker (a) has no cap on connections (MAX_CLIENTS is only
//! checked inside `connect`), (b) buffers a packet body up to MAX_PACKET (16 MiB) per
//! connection, and (c) restarts the 10 s CONNECT_WITHIN deadline on every read (`heard` is reset
//! for any bytes). So an unauthenticated client on the LAN can hold any number of connections,
//! each with up to 16 MiB buffered (32 MiB at the moment the body is copied), by sending one byte
//! every few seconds.

use runewatt_server::mqtt_broker::{Broker, MAX_CLIENTS, MqttOptions};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unauthenticated_connections_outlive_connect_within_and_exceed_max_clients() {
    let broker = Broker::new(MqttOptions { password: "a-long-made-up-password".into(), ..Default::default() });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(broker.clone().serve(listener));

    // CONNECT fixed header announcing a 16 MiB - 1 body (0xFF 0xFF 0xFF 0x07), then 64 KiB of it.
    let n = MAX_CLIENTS + 44;
    let mut socks = Vec::new();
    for _ in 0..n {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(&[0x10, 0xFF, 0xFF, 0xFF, 0x07]).await.unwrap();
        s.write_all(&vec![0u8; 64 * 1024]).await.unwrap();
        socks.push(s);
    }

    // 15 s, longer than CONNECT_WITHIN (10 s): one byte per socket every 4 s keeps them all open.
    for _ in 0..4 {
        tokio::time::sleep(Duration::from_secs(4)).await;
        for s in &mut socks {
            s.write_all(&[0]).await.expect("still open");
        }
    }

    // None was closed by the broker: a read finds nothing to read (no EOF, no CONNACK refusal).
    let mut open = 0;
    for s in &mut socks {
        let mut b = [0u8; 4];
        match tokio::time::timeout(Duration::from_millis(20), s.read(&mut b)).await {
            Err(_) => open += 1,           // nothing yet: still open
            Ok(Ok(0)) | Ok(Err(_)) => {}   // closed
            Ok(Ok(_)) => {}                // the broker answered (it shouldn't have)
        }
    }
    assert_eq!(open, n, "all {n} unauthenticated connections are held past 15 s, more than MAX_CLIENTS ({MAX_CLIENTS})");
    assert_eq!(broker.clients(), 0, "none of them ever signed in");
}
