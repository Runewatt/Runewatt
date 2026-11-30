//! The LAN agent: Runewatt's network edge in its own process (docs/lan-deployment.md, option C).
//!
//!     runewatt-lan-agent --config /etc/runewatt/lan-agent.toml --socket /run/runewatt-agent/agent.sock
//!
//! `--socket` also takes `tcp://<ip>:<port>`. `runewatt-lan-agent --ping <socket>` checks that an
//! agent answers there (run it where Runewatt runs).

use runewatt_lan::agent::{Agent, AgentAddr, AgentNet, Ceiling, Listener};
use runewatt_lan::{LiveNet, Network};
use std::sync::Arc;

const USAGE: &str = "usage: runewatt-lan-agent --config <lan-agent.toml> --socket <path | tcp://ip:port>
       runewatt-lan-agent --ping <path | tcp://ip:port>";

fn main() {
    if let Err(e) = run() {
        eprintln!("runewatt-lan-agent: {e}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let (mut config, mut socket) = (None, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config" => config = args.next(),
            "--socket" => socket = args.next(),
            "--ping" => {
                let addr = AgentAddr::parse(&args.next().ok_or(USAGE)?)?;
                let ip = AgentNet::new(addr.clone(), "ping").ping().map_err(|e| e.to_string())?;
                let at = ip.map(|ip| format!(" (its LAN address: {ip})")).unwrap_or_default();
                println!("the LAN agent at {addr} answers{at}");
                return Ok(());
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => return Err(format!("{other}?\n{USAGE}")),
        }
    }
    let (Some(config), Some(socket)) = (config, socket) else { return Err(USAGE.into()) };
    let text = std::fs::read_to_string(&config).map_err(|e| format!("{config}: {e}"))?;
    let ceiling = Ceiling::parse(&text).map_err(|e| format!("{config}: {e}"))?;
    let addr = AgentAddr::parse(&socket)?;
    let listener = Listener::bind(&addr).map_err(|e| format!("can't listen on {addr}: {e}"))?;
    eprintln!("runewatt-lan-agent: listening on {addr}");
    let advertise_ip = ceiling.advertise_ip;
    let agent = Agent::new(ceiling, Arc::new(move || Box::new(LiveNet { advertise_ip }) as Box<dyn Network>))
        .with_log(|m| eprintln!("runewatt-lan-agent: {m}"));
    Arc::new(agent).serve(listener).map_err(|e| format!("{addr}: {e}"))
}
