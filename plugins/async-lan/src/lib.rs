//! EXPERIMENTAL fixture: async LAN (`runewatt:lan@0.2.0-draft`) from a draft plugin.
//!
//! - `run` opens the `control` listener and serves each client in its own task: every
//!   line `X` gets `ok X` back and bumps `sensor.async_lan_lines`.
//! - `async_lan.ask` (`{"line": "..."}`) sends a line to the device at `{config.host}:4998`
//!   and returns its reply.
//! - `async_lan.port` returns the listener's port.
//!
//! The point: a server task waiting on a quiet client doesn't block `ask` (another LAN
//! call) or anything else in the plugin.
use runewatt_plugin_sdk_experimental::prelude::*;
use std::rc::Rc;

struct AsyncLan {
    host: String,
    port: Rc<Cell<u16>>,
    lines: Rc<Cell<u64>>,
    sensor: Rc<str>,
}

const WAIT: Duration = Duration::from_secs(5);

async fn serve(conn: lan::TcpConn, lines: Rc<Cell<u64>>, sensor: Rc<str>) {
    loop {
        match conn.read_line(1024, WAIT).await {
            Ok(line) => {
                if conn.write(format!("ok {line}\n").as_bytes()).await.is_err() {
                    return;
                }
                lines.set(lines.get() + 1);
                let _ = entities::update(&sensor, &lines.get().to_string(), &json!({}));
            }
            // A quiet client: keep waiting.
            Err(e) if e.is_timeout() => {}
            Err(_) => return,
        }
    }
}

impl AsyncPlugin for AsyncLan {
    async fn init(config: Config) -> Result<Self> {
        let host = config.str("host").ok_or_else(|| Error::invalid("host is required"))?.to_string();
        let sensor =
            entities::register(&EntityDescription::new("sensor", "lines").name("Async LAN lines"), "0", &json!({}))?;
        services::register("async_lan", "ask")?;
        services::register("async_lan", "port")?;
        Ok(AsyncLan { host, port: Rc::default(), lines: Rc::default(), sensor: sensor.into() })
    }

    async fn run(&self) -> Result<()> {
        let server = lan::Server::open("control")?;
        self.port.set(server.port());
        info!("listening on {}", server.port());
        loop {
            if let Some((conn, peer)) = server.accept(WAIT).await? {
                info!("client {peer}");
                spawn(serve(conn, self.lines.clone(), self.sensor.clone()));
            }
        }
    }

    async fn on_service_call(&self, call: ServiceCall) -> Result<Option<Value>> {
        match call.service.as_str() {
            "port" => Ok(Some(json!(self.port.get()))),
            "ask" => {
                let line = call.data.get("line").and_then(Value::as_str).unwrap_or("PING");
                let conn = lan::TcpConn::connect(&self.host, 4998, Duration::from_secs(2)).await?;
                conn.write(format!("{line}\n").as_bytes()).await?;
                let reply = conn.read_line(1024, Duration::from_secs(2)).await?;
                Ok(Some(json!({ "reply": reply })))
            }
            _ => Err(call.unsupported()),
        }
    }
}

export_async_plugin!(AsyncLan);
