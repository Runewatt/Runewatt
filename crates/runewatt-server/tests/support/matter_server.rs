//! A loopback Matter WebSocket fixture exposed through the host's local-service transport.
//! Capability checks still apply; no LAN address or external Matter installation is needed.

use futures::{SinkExt, StreamExt};
use runewatt_lan::{LanError, LocalService, Stream};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

pub struct Fixture {
    pub service: Arc<Endpoint>,
    pub commands: Arc<Mutex<Vec<String>>>,
    pub result: Arc<Mutex<Value>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub async fn start() -> Fixture {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let service = Arc::new(Endpoint(listener.local_addr().unwrap()));
    let commands = Arc::new(Mutex::new(vec![]));
    let result = Arc::new(Mutex::new(json!([])));
    let (log, response) = (commands.clone(), result.clone());
    let task = tokio::spawn(async move {
        let mut sessions = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((tcp, _)) = accepted else { break };
                    let (log, response) = (log.clone(), response.clone());
                    sessions.spawn(async move {
                        let Ok(mut ws) = tokio_tungstenite::accept_async(tcp).await else { return };
                        let info = json!({"schema_version":15,"min_supported_schema_version":11,
                            "compressed_fabric_id":123,"sdk_version":"fixture"});
                        if ws.send(Message::Text(info.to_string().into())).await.is_err() { return; }
                        while let Some(Ok(message)) = ws.next().await {
                            let Message::Text(text) = message else { continue };
                            let Ok(request) = serde_json::from_str::<Value>(&text) else { break };
                            let command = request["command"].as_str().unwrap_or("");
                            log.lock().unwrap().push(command.into());
                            if command == "get_nodes" && *response.lock().unwrap() == json!({"ping_only":true}) {
                                // A responsive socket with no API result must still time out.
                                for _ in 0..300 {
                                    if ws.send(Message::Ping(vec![1].into())).await.is_err() { return; }
                                    tokio::time::sleep(Duration::from_millis(20)).await;
                                }
                                continue;
                            }
                            let reply = if matches!(command, "start_listening" | "get_nodes") {
                                json!({"message_id":request["message_id"],"result":response.lock().unwrap().clone()})
                            } else {
                                json!({"message_id":request["message_id"],"error_code":9,"details":"Unexpected command"})
                            };
                            if ws.send(Message::Text(reply.to_string().into())).await.is_err() { break; }
                        }
                    });
                }
                _ = sessions.join_next(), if !sessions.is_empty() => {}
            }
        }
    });
    Fixture { service, commands, result, task }
}

pub struct Endpoint(SocketAddr);

impl LocalService for Endpoint {
    fn named(&self, host: &str) -> bool {
        host == "matter-fixture"
    }
    fn serves(&self, host: &str, port: u16) -> bool {
        self.named(host) && port == 5580
    }
    fn connect(&self, _: &str) -> Result<Box<dyn Stream>, LanError> {
        let tcp = TcpStream::connect(self.0).map_err(io_error)?;
        tcp.set_write_timeout(Some(Duration::from_secs(2))).map_err(io_error)?;
        Ok(Box::new(Pipe(tcp)))
    }
}

fn io_error(error: std::io::Error) -> LanError {
    LanError::Unavailable(error.to_string())
}

struct Pipe(TcpStream);

impl Stream for Pipe {
    fn write(&mut self, data: &[u8]) -> Result<(), LanError> {
        self.0.set_nonblocking(false).map_err(io_error)?;
        self.0.write_all(data).map_err(io_error)
    }
    fn read(&mut self, max: usize, timeout: Duration) -> Result<Vec<u8>, LanError> {
        self.0.set_nonblocking(timeout.is_zero()).map_err(io_error)?;
        self.0.set_read_timeout((!timeout.is_zero()).then_some(timeout)).map_err(io_error)?;
        let mut bytes = vec![0; max];
        match self.0.read(&mut bytes) {
            Ok(0) => Err(LanError::Unavailable("Matter fixture disconnected".into())),
            Ok(n) => {
                bytes.truncate(n);
                Ok(bytes)
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(vec![]),
            Err(e) => Err(io_error(e)),
        }
    }
}
