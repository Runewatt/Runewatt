//! The plugin: one controller stack in a [`Task`], driven by a timer.
//!
//! Setup is a service call with the device's QR text or manual pairing
//! code. The plugin browses `_matterc._udp` for the commissionable device
//! the code names, commissions it with production attestation, and adds a
//! light entity for each On/Off endpoint. Light states are read every
//! [`POLL`]; subscriptions are not implemented yet.
use crate::attest::Trust;
use crate::controller::{Controller, Description};
use crate::fabric::{Fabric, PluginStore};
use crate::net::{self, MatterUdp};
use crate::paa::PRODUCTION_PAAS;
use crate::resolve;
use crate::rng::{self, HostRng};
use crate::setup::SetupCode;
use crate::worker::{self, Command, Mailbox, Outcome};
use rs_matter::Matter;
use rs_matter::crypto::{CanonPkcSecretKeyRef, Crypto, default_crypto};
use rs_matter::dm::devices::test::{TEST_DEV_ATT, TEST_DEV_COMM, TEST_DEV_DET};
use rs_matter::transport::network::NoNetwork;
use rs_matter::utils::futures::{Either3, select3};
use rs_matter::utils::init::InitMaybeUninit;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::task::Task;
use runewatt_plugin_sdk::udp_ipv6::{self, Inbox, Limits, MdnsService, UdpSocket};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// The service domain, spelled from the plugin id.
pub const DOMAIN: &str = "dev_runewatt_matter_native";
const COMMISSIONABLE: &str = "_matterc._udp.local.";
const OPERATIONAL: &str = "_matter._tcp.local.";
const DRIVE: Duration = Duration::from_millis(100);
const POLL: Duration = Duration::from_secs(30);
/// Polls of the stack per drive tick.
const POLLS_PER_TICK: usize = 64;
const BROWSE: Duration = Duration::from_millis(1500);
/// How long an operational browse answers lookups before it is repeated.
const BROWSE_FRESH_MS: u64 = 10_000;

struct Light {
    node: u64,
    endpoint: u16,
    dimmable: bool,
    entity: Entity,
}

pub struct MatterNative {
    inbox: Rc<Inbox<UdpSocket>>,
    task: Task<()>,
    mailbox: Rc<Mailbox>,
    fabric_id: u64,
    /// Complete nodes, read from the fabric record and kept current.
    nodes: BTreeSet<u64>,
    described: BTreeSet<u64>,
    /// By entity id.
    lights: BTreeMap<String, Light>,
    last_commission: Option<String>,
}

/// The controller's own stack. It never opens a commissioning window or
/// serves a data model, so the device-side details it is built with (rs-matter's
/// test values) are never sent to anyone.
fn stack() -> &'static Matter<'static> {
    let slot: &'static mut core::mem::MaybeUninit<Matter<'static>> =
        Box::leak(Box::new(core::mem::MaybeUninit::uninit()));
    slot.init_with(Matter::init(&TEST_DEV_DET, TEST_DEV_COMM, &TEST_DEV_ATT, 0))
}

/// RustCrypto with the host's random source. The singleton key would sign
/// device attestation, which a controller never does; it is random.
fn crypto() -> &'static impl Crypto {
    let key: &'static mut [u8; 32] = Box::leak(Box::new([0; 32]));
    rng::fill(key);
    Box::leak(Box::new(default_crypto(HostRng, CanonPkcSecretKeyRef::new(key))))
}

/// Answers operational lookups from a host browse, repeated at most every
/// [`BROWSE_FRESH_MS`] (the host also limits discovery per minute).
fn lookup() -> impl Fn(&str) -> Option<udp_ipv6::Endpoint> {
    let cache: RefCell<(Option<u64>, Vec<MdnsService>)> = RefCell::default();
    move |name| {
        if let Some(found) = resolve::from_browse(name, &cache.borrow().1) {
            return Some(found);
        }
        let now = timers::now_ms();
        if cache.borrow().0.is_some_and(|at| now.saturating_sub(at) < BROWSE_FRESH_MS) {
            return None;
        }
        match udp_ipv6::browse_mdns(OPERATIONAL, BROWSE) {
            Ok(found) => *cache.borrow_mut() = (Some(now), found),
            Err(e) => {
                debug!("operational browse failed: {e}");
                cache.borrow_mut().0 = Some(now);
            }
        }
        resolve::from_browse(name, &cache.borrow().1)
    }
}

impl MatterNative {
    fn light_attributes(&self, light: &Light, level: Option<u8>) -> Value {
        let mode = if light.dimmable { "brightness" } else { "onoff" };
        let mut a = json!({ "supported_color_modes": [mode], "color_mode": mode, "matter_node_id": light.node, "matter_endpoint": light.endpoint });
        if let Some(level) = level {
            a["brightness"] = json!(worker::brightness(level));
        }
        a
    }

    fn add_lights(&mut self, node: u64, d: &Description) -> Result<()> {
        let fallback = format!("Matter node {node}");
        let name = [&d.node_label, &d.product_name].into_iter().find(|s| !s.trim().is_empty()).unwrap_or(&fallback);
        let mut device = DeviceInfo::new(format!("matter:{:016X}-{node:016X}", self.fabric_id), name);
        if !d.vendor_name.is_empty() {
            device = device.manufacturer(&d.vendor_name);
        }
        if !d.product_name.is_empty() {
            device = device.model(&d.product_name);
        }
        if !d.serial_number.is_empty() {
            device = device.serial_number(&d.serial_number);
        }
        for l in &d.lights {
            let unique = format!("{:016X}-{node:016X}-{}", self.fabric_id, l.endpoint);
            if self.lights.values().any(|x| x.node == node && x.endpoint == l.endpoint) {
                continue;
            }
            let mut desc = EntityDescription::new("light", unique).device(&device);
            if d.lights.len() > 1 {
                desc = desc.name(format!("{name} {}", l.endpoint));
            }
            let mode = if l.dimmable { "brightness" } else { "onoff" };
            let entity = Entity::register(desc, "unknown", json!({ "supported_color_modes": [mode] }))?;
            self.mailbox.send(Command::Refresh { node, endpoint: l.endpoint, dimmable: l.dimmable });
            self.lights.insert(entity.id.clone(), Light { node, endpoint: l.endpoint, dimmable: l.dimmable, entity });
        }
        Ok(())
    }

    fn apply(&mut self, outcome: Outcome) -> Result<()> {
        match outcome {
            Outcome::Commissioned(node) => {
                info!(
                    "commissioned Matter node {} (vendor {:#06x}, product {:#06x})",
                    node.node_id, node.vendor_id, node.product_id
                );
                self.nodes.insert(node.node_id);
                self.last_commission = Some(format!("commissioned node {}", node.node_id));
            }
            Outcome::CommissionFailed(e) => {
                warn!("Matter commissioning failed: {e}");
                self.last_commission = Some(e);
            }
            Outcome::Described(node, d) => {
                self.described.insert(node);
                self.add_lights(node, &d)?;
            }
            Outcome::Light { node, endpoint, on, level } => {
                let Some(id) = self
                    .lights
                    .iter()
                    .find(|(_, l)| l.node == node && l.endpoint == endpoint)
                    .map(|(id, _)| id.clone())
                else {
                    return Ok(());
                };
                let attrs = self.light_attributes(&self.lights[&id], level);
                self.lights.get_mut(&id).unwrap().entity.set(if on { "on" } else { "off" }, attrs)?;
            }
            Outcome::Unreachable { node, error } => {
                debug!("Matter node {node} did not answer: {error}");
                for l in self.lights.values_mut().filter(|l| l.node == node) {
                    l.entity.unavailable()?;
                }
            }
        }
        Ok(())
    }

    fn poll(&mut self) {
        for &node in self.nodes.difference(&self.described) {
            self.mailbox.send(Command::Describe(node));
        }
        for l in self.lights.values() {
            self.mailbox.send(Command::Refresh { node: l.node, endpoint: l.endpoint, dimmable: l.dimmable });
        }
    }

    fn commission(&mut self, call: &ServiceCall) -> Result<Value> {
        let code = call.str("code").ok_or_else(|| Error::invalid("code is required"))?;
        let code =
            SetupCode::parse(code).ok_or_else(|| Error::invalid("not a Matter QR code or manual pairing code"))?;
        let found = udp_ipv6::browse_mdns(COMMISSIONABLE, Duration::from_secs(3))?;
        let peer = match code.candidates(&found).as_slice() {
            [] => return Err(Error::invalid("no device with an open commissioning window matches this code")),
            [one] => one.clone(),
            _ => return Err(Error::invalid("several devices match this manual code; use the QR code instead")),
        };
        let addr = net::address(&peer).ok_or_else(|| Error::invalid("the device's address is not IPv6"))?;
        if !self.mailbox.send(Command::Commission { peer: addr, passcode: code.passcode }) {
            return Err(Error::invalid("busy; try again shortly"));
        }
        self.last_commission = Some("commissioning".into());
        Ok(json!({ "started": true }))
    }

    fn control(&mut self, call: &ServiceCall) -> Result<()> {
        for id in &call.entity_ids {
            let Some(l) = self.lights.get(id) else { continue };
            let on = match call.service.as_str() {
                "turn_on" => true,
                "turn_off" => false,
                "toggle" => l.entity.state() != Some("on"),
                _ => return Err(call.unsupported()),
            };
            let brightness = call.f64("brightness").or_else(|| call.f64("brightness_pct").map(|p| p * 2.55));
            let command = match brightness {
                Some(b) if on && l.dimmable && b >= 1.0 => Command::Dim {
                    node: l.node,
                    endpoint: l.endpoint,
                    level: worker::level(b.min(255.0).round() as u8),
                },
                _ => Command::Switch { node: l.node, endpoint: l.endpoint, on, dimmable: l.dimmable },
            };
            if !self.mailbox.send(command) {
                return Err(Error::invalid("busy; try again shortly"));
            }
        }
        Ok(())
    }
}

impl Plugin for MatterNative {
    fn init(_: Config) -> Result<Self> {
        for name in ["commission", "status"] {
            services::ServiceDef::new(DOMAIN, name).response(services::ResponseSupport::Optional).register()?;
        }
        let crypto = crypto();
        // An unreadable record stops the plugin rather than being replaced.
        let fabric = Fabric::load_or_create(&PluginStore, crypto).map_err(|e| Error::invalid(e.to_string()))?;
        let fabric_id = fabric.fabric_id;
        let nodes = fabric.nodes.iter().filter(|n| n.complete).map(|n| n.node_id).collect();
        let matter = stack();
        let trust = Trust { paas: PRODUCTION_PAAS, development: false };
        let ctl: &'static Controller<'static, _> = Box::leak(Box::new(
            Controller::new(matter, crypto, fabric, Box::new(PluginStore), trust)
                .map_err(|e| Error::invalid(e.to_string()))?,
        ));
        let inbox = Rc::new(Inbox::new(UdpSocket::open(0)?, Limits::default()));
        let udp = MatterUdp::new(inbox.clone());
        let mailbox = Rc::new(Mailbox::default());
        let mb = mailbox.clone();
        let task = Task::new(async move {
            let unix = || timers::now_ms() / 1000;
            if let Either3::First(Err(e)) = select3(
                matter.run(crypto, udp.clone(), udp, NoNetwork),
                resolve::serve(matter, lookup()),
                worker::work(ctl, &mb, unix),
            )
            .await
            {
                error!("the Matter stack stopped: {e}");
            }
        });
        timers::every("drive", DRIVE)?;
        timers::every("poll", POLL)?;
        let mut this = Self {
            inbox,
            task,
            mailbox,
            fabric_id,
            nodes,
            described: BTreeSet::new(),
            lights: BTreeMap::new(),
            last_commission: None,
        };
        this.poll();
        Ok(this)
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is(DOMAIN, "commission") {
            return self.commission(&call).map(Some);
        }
        if call.is(DOMAIN, "status") {
            return Ok(Some(json!({
                "fabric_id": format!("{:016X}", self.fabric_id),
                "nodes": self.nodes,
                "lights": self.lights.keys().collect::<Vec<_>>(),
                "pending": self.mailbox.pending(),
                "last_commission": self.last_commission,
            })));
        }
        self.control(&call)?;
        Ok(None)
    }

    fn on_timer(&mut self, timer: &str) -> Result<()> {
        if timer == "poll" {
            self.poll();
        }
        self.inbox.pump()?;
        self.task.run(POLLS_PER_TICK);
        let mut first_err = None;
        for outcome in self.mailbox.take_outcomes() {
            if let Err(e) = self.apply(outcome) {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }
}

export_plugin!(MatterNative);

#[cfg(test)]
mod tests {
    /// The stack fits the default 32 MiB plugin memory with room to spare
    /// (size as built for the test target; the worker future is checked in
    /// the controller's end-to-end test).
    #[test]
    fn the_stack_fits_plugin_memory() {
        let matter = core::mem::size_of::<rs_matter::Matter<'static>>();
        assert!(matter < 4 << 20);
    }
}
