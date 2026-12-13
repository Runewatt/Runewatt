use crate::{
    Identity,
    transport::{self, V2},
};
use runewatt_plugin_sdk::{
    prelude::*,
    udp::UdpSocket,
    udp_discovery::{self, MulticastReceiver},
};
use std::collections::{BTreeSet, VecDeque};
use xtool_protocol::{discovery as wire, rpc::ReadPath};

struct Scan {
    tx: UdpSocket,
    receivers: Vec<MulticastReceiver>,
    id: u32,
    until: u64,
    seen: BTreeSet<String>,
    pending: VecDeque<wire::Candidate>,
}
#[derive(Default)]
pub struct Discovery {
    scan: Option<Scan>,
    retry_at: u64,
    expires_at: Option<u64>,
    pub choices: Vec<Value>,
    pub candidates: Vec<Value>,
    pub detail: String,
}
impl Discovery {
    pub fn start(&mut self) -> Result<()> {
        if timers::now_ms() < self.retry_at {
            bail!("Wait one minute between discovery scans");
        }
        self.scan = None;
        self.choices.clear();
        self.candidates.clear();
        self.expires_at = Some(timers::now_ms().saturating_add(600_000));
        let ip = udp_discovery::local_address()?;
        let tx = UdpSocket::open()?;
        let mut random = [0; 20];
        getrandom::fill(&mut random).map_err(|_| Error::msg("Could not create discovery nonce"))?;
        let id = (u32::from_le_bytes(random[..4].try_into().unwrap()) & 0x7fffffff).max(1);
        let legacy = transport::protocol(wire::legacy_request(&ip, tx.local_port(), id))?;
        let v2 = transport::protocol(wire::request(id, random[4..].try_into().unwrap()))?;
        let mut receivers = vec![];
        let mut groups = vec![];
        for (group, port) in wire::GROUPS {
            if let Ok(receiver) = MulticastReceiver::open(group, port) {
                receivers.push(receiver);
                groups.push((group, port));
            }
        }
        self.retry_at = timers::now_ms().saturating_add(60_000);
        let mut sent = 0;
        if tx.broadcast(20000, &legacy).is_ok() {
            sent += 1;
        }
        if tx.multicast("224.0.1.77", 20000, &legacy).is_ok() {
            sent += 1;
        }
        for (group, port) in groups {
            if tx.multicast(group, port, &v2).is_ok() {
                sent += 1;
            }
        }
        if sent == 0 {
            bail!("Discovery could not send probes. Check its permissions or enter the cutter address in Settings");
        }
        self.detail = if sent == 5 {
            "Looking for cutters…".into()
        } else {
            "Looking for cutters; some discovery paths are unavailable. You can also enter the cutter address in Settings.".into()
        };
        self.scan = Some(Scan {
            tx,
            receivers,
            id,
            until: timers::now_ms().saturating_add(5000),
            seen: BTreeSet::new(),
            pending: VecDeque::new(),
        });
        Ok(())
    }
    /// One bounded datagram drain and at most one live identity probe per timer callback.
    pub fn tick(&mut self) -> Result<()> {
        if self.expires_at.is_some_and(|deadline| timers::now_ms() >= deadline) {
            self.scan = None;
            self.expires_at = None;
            self.choices.clear();
            self.candidates.clear();
            self.detail =
                "Discovery results expired. Choose Find cutters to scan again, or enter an address manually.".into();
        }
        let Some(scan) = self.scan.as_mut() else {
            return Ok(());
        };
        if timers::now_ms() < scan.until {
            for _ in 0..16 {
                let mut packets = vec![];
                if let Some(d) = scan.tx.receive((wire::MAX_PACKET + 1) as u32, Duration::ZERO)? {
                    packets.push((d.address, d.data, false));
                }
                for receiver in &scan.receivers {
                    if let Some(d) = receiver.receive((wire::MAX_PACKET + 1) as u32, Duration::ZERO)? {
                        packets.push((d.address, d.data, true));
                    }
                }
                if packets.is_empty() {
                    break;
                }
                for (host, data, v2) in packets {
                    if scan.seen.len() >= 8 {
                        break;
                    }
                    if let Ok(candidate) = wire::response(&data, &host, scan.id, v2)
                        && scan.seen.insert(host)
                    {
                        scan.pending.push_back(candidate);
                    }
                }
            }
        }
        if let Some(candidate) = scan.pending.pop_front() {
            // No token, pairing handshake, config mutation or machine command during discovery.
            let result = if candidate.v2 {
                V2::connect(&candidate.host).and_then(|mut v| v.read(ReadPath::MachineInfo))
            } else {
                transport::rest(&candidate.host, ReadPath::MachineInfo.legacy())
            };
            match result {
                Ok(value) if Identity::parse(&value).is_ok_and(|i|candidate.serial.as_ref().is_none_or(|s|s==&i.serial))=> {
                    let identity=Identity::parse(&value)?;
                    self.choices.push(json!({"value":candidate.host,"label":format!("xTool {} — {}",identity.model,identity.serial),
                        "description":"Model and serial confirmed by a live read. Save this address to connect."}));
                }
                Ok(_)=>self.candidates.push(json!({"host":candidate.host,"identity_confirmed":false,"reason":"Live identity did not match a supported cutter and its announced serial; ignored."})),
                Err(_)=> {
                    self.choices.push(json!({"value":candidate.host,"label":format!("Possible xTool ({})",candidate.host),
                        "description":"Network announcement only; identity is checked when connecting after any required pairing."}));
                    self.candidates.push(json!({"host":candidate.host,"identity_confirmed":false,"reason":"Identity could not be read. Test the connection; newer firmware may require pairing."}));
                }
            }
        }
        if timers::now_ms() >= scan.until && scan.pending.is_empty() {
            self.scan = None;
            self.detail = if self.choices.is_empty() {
                "No cutter identity confirmed. Check power and the local network, or enter its address in Settings and test the connection.".into()
            } else {
                "Choose a cutter address in Settings, save, then test the connection. Pair only if requested.".into()
            };
        }
        Ok(())
    }
    pub fn enrich(&self, mut attributes: Value) -> Value {
        if !self.detail.is_empty() {
            let existing = attributes["error"].as_str().unwrap_or("");
            attributes["error"] =
                json!(if existing.is_empty() { self.detail.clone() } else { format!("{existing} {}", self.detail) });
            attributes["discovery_status"] = json!(self.detail);
            attributes["discovery_candidates"] = json!(self.candidates);
            attributes["config_choices"] = json!({"host":self.choices});
        }
        attributes
    }
}
