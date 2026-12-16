//! Commissioning and operating devices over rs-matter.
//!
//! Commissioning follows the Matter Core specification, section 5.5
//! (Commissioning Flows), with the steps of rs-matter-onboard's
//! `Commissioner` (Apache-2.0, Project CHIP Authors): arm the fail-safe, then
//! CSR, AddTrustedRootCertificate, AddNOC, and CommissioningComplete over
//! CASE. rs-matter 0.5.1 leaves device attestation as a placeholder in that
//! flow (it can only be skipped or fail), so the flow is reimplemented here
//! with full attestation ([`crate::attest`]) between the fail-safe and the
//! CSR, and the CSR's signature checked against the attested DAC.
use crate::attest::{self, Attested, Evidence, Refused, Trust};
use crate::fabric::{ADMIN_VENDOR_ID, CONTROLLER_NODE_ID, Fabric, Node, Store};
use core::cell::RefCell;
use core::fmt;
use core::num::NonZeroU8;
use rs_matter::Matter;
use rs_matter::cert::MAX_CERT_TLV_AND_ASN1_LEN;
use rs_matter::cert::r#gen::VALID_FOREVER;
use rs_matter::crypto::{Crypto, Rng as _};
use rs_matter::dm::clusters::decl::basic_information::BasicInformationClient;
use rs_matter::dm::clusters::decl::descriptor::DescriptorClient;
use rs_matter::dm::clusters::decl::general_commissioning::{CommissioningErrorEnum, GeneralCommissioningClient};
use rs_matter::dm::clusters::decl::level_control::{LevelControlClient, OptionsBitmap};
use rs_matter::dm::clusters::decl::on_off::OnOffClient;
use rs_matter::dm::clusters::decl::operational_credentials::{
    CertificateChainTypeEnum, NodeOperationalCertStatusEnum, OperationalCredentialsClient,
};
use rs_matter::error::{Error, ErrorCode};
use rs_matter::onboard::noc::NocGenerator;
use rs_matter::sc::ExchangeInitiator as _;
use rs_matter::tlv::{FromTLV, Nullable, OctetStr, TLVElement};
use rs_matter::transport::exchange::Exchange;
use rs_matter::transport::network::Address;
use rs_matter::transport::session::SessionMode;

const ROOT: u16 = 0;
const ON_OFF: u32 = 0x0006;
const LEVEL_CONTROL: u32 = 0x0008;
/// Fail-safe for the whole PASE part, as the CHIP SDK's commissioner uses.
const FAIL_SAFE_SECS: u16 = 60;

/// Where commissioning stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Pase,
    ArmFailSafe,
    ReadIds,
    Attestation,
    ReserveNodeId,
    Csr,
    AddRoot,
    AddNoc,
    Case,
    Complete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommissionError {
    /// The device answered with an error, or did not answer.
    Device { step: Step, error: String },
    /// The device failed attestation and was not commissioned.
    Refused(Refused),
    /// Private storage refused a write; nothing was issued.
    Storage(String),
}

impl fmt::Display for CommissionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Device { step, error } => write!(f, "commissioning failed at {step:?}: {error}"),
            Self::Refused(r) => write!(f, "device refused: {r}"),
            Self::Storage(e) => write!(f, "could not save the fabric: {e}"),
        }
    }
}

fn at(step: Step) -> impl Fn(Error) -> CommissionError {
    move |e| CommissionError::Device { step, error: e.to_string() }
}

/// The controller's side of one fabric, on one rs-matter stack.
pub struct Controller<'m, C: Crypto> {
    pub matter: &'m Matter<'m>,
    pub crypto: C,
    pub fab_idx: NonZeroU8,
    pub fabric: RefCell<Fabric>,
    store: Box<dyn Store>,
    trust: Trust<'static>,
}

impl<'m, C: Crypto> Controller<'m, C> {
    /// Install a loaded fabric into the stack.
    pub fn new(
        matter: &'m Matter<'m>,
        crypto: C,
        fabric: Fabric,
        store: Box<dyn Store>,
        trust: Trust<'static>,
    ) -> Result<Self, Error> {
        let fab_idx = fabric.install(matter, &crypto)?;
        Ok(Self { matter, crypto, fab_idx, fabric: RefCell::new(fabric), store, trust })
    }

    /// Commission the device at `peer` with its setup passcode. `now_unix`
    /// is the wall-clock time the certificate chain is checked against.
    pub async fn commission(&self, peer: Address, passcode: u32, now_unix: u64) -> Result<Node, CommissionError> {
        let pase = Exchange::establish_pase(self.matter, &self.crypto, peer, passcode).await.map_err(at(Step::Pase))?;
        let result = self.over_pase(pase, now_unix).await;
        if result.is_err() {
            // Tell the device to roll back now rather than at fail-safe expiry.
            let _ = self.arm_fail_safe(pase, 0).await;
        }
        self.end_pase(pase);
        result
    }

    async fn over_pase(&self, pase: u32, now_unix: u64) -> Result<Node, CommissionError> {
        self.arm_fail_safe(pase, FAIL_SAFE_SECS).await.map_err(at(Step::ArmFailSafe))?;

        let vendor_id =
            self.pase_exchange(pase)?.basic_information().vendor_id_read(ROOT).await.map_err(at(Step::ReadIds))?;
        let product_id =
            self.pase_exchange(pase)?.basic_information().product_id_read(ROOT).await.map_err(at(Step::ReadIds))?;

        let challenge = self.att_challenge(pase).map_err(at(Step::Attestation))?;
        let attested = self.attest(pase, &challenge, vendor_id, product_id, now_unix).await?;

        let node_id = {
            let mut fabric = self.fabric.borrow_mut();
            fabric.reserve_node_id(&*self.store).map_err(CommissionError::Storage)?
        };

        let noc = self.csr_and_noc(pase, &challenge, &attested, node_id).await?;

        let (rcac, icac, ipk) = {
            let fabric = self.fabric.borrow();
            (fabric.rcac.clone(), fabric.icac.clone(), fabric.ipk.clone())
        };
        self.pase_exchange(pase)?
            .operational_credentials()
            .add_trusted_root_certificate(ROOT, |req| req.root_ca_certificate(OctetStr::new(&rcac))?.end())
            .await
            .map_err(at(Step::AddRoot))?;
        self.add_noc(pase, &noc, &icac, &ipk).await.map_err(at(Step::AddNoc))?;

        let mut node = Node { node_id, vendor_id, product_id, complete: false };
        self.fabric.borrow_mut().put_node(node.clone(), &*self.store).map_err(CommissionError::Storage)?;

        // Phase 2: the device is now on our fabric; finish over CASE.
        let exchange =
            Exchange::initiate(self.matter, &self.crypto, self.fab_idx, node_id).await.map_err(at(Step::Case))?;
        let handle = exchange.general_commissioning().commissioning_complete(ROOT).await.map_err(at(Step::Complete))?;
        let code = handle.response().and_then(|r| r.error_code().map_err(Into::into)).map_err(at(Step::Complete))?;
        handle.complete().await.map_err(at(Step::Complete))?;
        if code != CommissioningErrorEnum::OK {
            return Err(CommissionError::Device { step: Step::Complete, error: format!("{code:?}") });
        }

        node.complete = true;
        self.fabric.borrow_mut().put_node(node.clone(), &*self.store).map_err(CommissionError::Storage)?;
        Ok(node)
    }

    fn pase_exchange(&self, pase: u32) -> Result<Exchange<'m>, CommissionError> {
        Exchange::initiate_for_session(self.matter.transport(), &self.crypto, pase).map_err(at(Step::Pase))
    }

    fn att_challenge(&self, pase: u32) -> Result<[u8; 16], Error> {
        self.matter.with_state(|state| {
            let sess = state.sessions.get(pase).ok_or(ErrorCode::NoSession)?;
            let challenge = sess.get_att_challenge().ok_or(ErrorCode::InvalidState)?;
            Ok(*challenge.access())
        })
    }

    fn end_pase(&self, pase: u32) {
        self.matter.with_state(|state| {
            state.sessions.expire_where(|sess| {
                sess.id() == pase && matches!(sess.get_session_mode(), SessionMode::Pase { .. }) && !sess.is_expired()
            });
        });
    }

    async fn arm_fail_safe(&self, pase: u32, secs: u16) -> Result<(), Error> {
        let exchange = Exchange::initiate_for_session(self.matter.transport(), &self.crypto, pase)?;
        let handle = exchange
            .general_commissioning()
            .arm_fail_safe(ROOT, |req| req.expiry_length_seconds(secs)?.breadcrumb(0)?.end())
            .await?;
        let code = handle.response()?.error_code()?;
        handle.complete().await?;
        if code != CommissioningErrorEnum::OK {
            return Err(ErrorCode::Failure.into());
        }
        Ok(())
    }

    async fn certificate(&self, pase: u32, kind: CertificateChainTypeEnum) -> Result<Vec<u8>, Error> {
        let handle = Exchange::initiate_for_session(self.matter.transport(), &self.crypto, pase)?
            .operational_credentials()
            .certificate_chain_request(ROOT, |req| req.certificate_type(kind)?.end())
            .await?;
        let cert = handle.response()?.certificate()?.0.to_vec();
        handle.complete().await?;
        Ok(cert)
    }

    async fn attest(
        &self,
        pase: u32,
        challenge: &[u8; 16],
        vendor_id: u16,
        product_id: u16,
        now_unix: u64,
    ) -> Result<Attested, CommissionError> {
        let fail = at(Step::Attestation);
        let mut nonce = [0u8; 32];
        self.crypto.rand().map_err(&fail)?.fill_bytes(&mut nonce);
        let handle = self
            .pase_exchange(pase)?
            .operational_credentials()
            .attestation_request(ROOT, |req| req.attestation_nonce(OctetStr::new(&nonce))?.end())
            .await
            .map_err(&fail)?;
        let (elements, signature) = {
            let resp = handle.response().map_err(&fail)?;
            let elements = resp.attestation_elements().map_err(|e| fail(e.into()))?.0.to_vec();
            let signature = resp.attestation_signature().map_err(|e| fail(e.into()))?.0.to_vec();
            (elements, signature)
        };
        handle.complete().await.map_err(&fail)?;
        let dac = self.certificate(pase, CertificateChainTypeEnum::DACCertificate).await.map_err(&fail)?;
        let pai = self.certificate(pase, CertificateChainTypeEnum::PAICertificate).await.map_err(&fail)?;

        attest::verify(
            &self.crypto,
            &self.trust,
            &Evidence {
                dac: &dac,
                pai: &pai,
                elements: &elements,
                signature: &signature,
                nonce: &nonce,
                challenge,
                vendor_id,
                product_id,
                now_unix,
            },
        )
        .map_err(CommissionError::Refused)
    }

    async fn csr_and_noc(
        &self,
        pase: u32,
        challenge: &[u8; 16],
        attested: &Attested,
        node_id: u64,
    ) -> Result<Vec<u8>, CommissionError> {
        let fail = at(Step::Csr);
        let mut nonce = [0u8; 32];
        self.crypto.rand().map_err(&fail)?.fill_bytes(&mut nonce);
        let handle = self
            .pase_exchange(pase)?
            .operational_credentials()
            .csr_request(ROOT, |req| req.csr_nonce(OctetStr::new(&nonce))?.is_for_update_noc(None)?.end())
            .await
            .map_err(&fail)?;
        let (elements, signature) = {
            let resp = handle.response().map_err(&fail)?;
            let elements = resp.nocsr_elements().map_err(|e| fail(e.into()))?.0.to_vec();
            let signature = resp.attestation_signature().map_err(|e| fail(e.into()))?.0.to_vec();
            (elements, signature)
        };
        handle.complete().await.map_err(&fail)?;

        attest::verify_csr_signature(&self.crypto, attested, &elements, challenge, &signature)
            .map_err(CommissionError::Refused)?;
        // NOCSRElements: { 1: csr, 2: CSRNonce, ... } (Core spec 11.18.5.6).
        let root = TLVElement::new(&elements).structure().map_err(|e| fail(e.into()))?;
        let csr = root.ctx(1).and_then(|e| OctetStr::from_tlv(&e)).map_err(|e| fail(e.into()))?.0;
        let echo = root.ctx(2).and_then(|e| OctetStr::from_tlv(&e)).map_err(|e| fail(e.into()))?.0;
        if echo != nonce {
            return Err(CommissionError::Refused(Refused::NonceMismatch));
        }

        let fabric = self.fabric.borrow();
        let mut buf = [0u8; MAX_CERT_TLV_AND_ASN1_LEN];
        let mut generator =
            NocGenerator::create(fabric.icac_key(), &fabric.rcac, &fabric.icac, &mut buf).map_err(&fail)?;
        // The NOC generator checks the CSR's own signature.
        let noc = generator.generate(&self.crypto, csr, node_id, &[], VALID_FOREVER).map_err(&fail)?;
        Ok(noc.to_vec())
    }

    async fn add_noc(&self, pase: u32, noc: &[u8], icac: &[u8], ipk: &[u8]) -> Result<(), Error> {
        let handle = Exchange::initiate_for_session(self.matter.transport(), &self.crypto, pase)?
            .operational_credentials()
            .add_noc(ROOT, |req| {
                req.noc_value(OctetStr::new(noc))?
                    .icac_value(Some(OctetStr::new(icac)))?
                    .ipk_value(OctetStr::new(ipk))?
                    .case_admin_subject(CONTROLLER_NODE_ID)?
                    .admin_vendor_id(ADMIN_VENDOR_ID)?
                    .end()
            })
            .await?;
        let status = handle.response()?.status_code()?;
        handle.complete().await?;
        if status != NodeOperationalCertStatusEnum::OK {
            return Err(ErrorCode::Failure.into());
        }
        Ok(())
    }

    /// A CASE exchange to a commissioned node.
    pub async fn exchange(&self, node_id: u64) -> Result<Exchange<'m>, Error> {
        Exchange::initiate(self.matter, &self.crypto, self.fab_idx, node_id).await
    }

    pub async fn read_on_off(&self, node_id: u64, endpoint: u16) -> Result<bool, Error> {
        self.exchange(node_id).await?.on_off().on_off_read(endpoint).await
    }

    pub async fn set_on_off(&self, node_id: u64, endpoint: u16, on: bool) -> Result<(), Error> {
        let exchange = self.exchange(node_id).await?;
        if on { exchange.on_off().on(endpoint).await } else { exchange.on_off().off(endpoint).await }
    }

    /// CurrentLevel, `None` when the device reports it as null.
    pub async fn read_level(&self, node_id: u64, endpoint: u16) -> Result<Option<u8>, Error> {
        Ok(self.exchange(node_id).await?.level_control().current_level_read(endpoint).await?.into_option())
    }

    /// MoveToLevelWithOnOff, immediately: level 0 or the minimum turns the
    /// light off, anything else on (Application Cluster spec 1.6.7).
    pub async fn set_level(&self, node_id: u64, endpoint: u16, level: u8) -> Result<(), Error> {
        let exchange = self.exchange(node_id).await?;
        exchange
            .level_control()
            .move_to_level_with_on_off(endpoint, |req| {
                req.level(level)?
                    .transition_time(Nullable::some(0))?
                    .options_mask(OptionsBitmap::empty())?
                    .options_override(OptionsBitmap::empty())?
                    .end()
            })
            .await
    }

    /// Basic Information and the endpoints with On/Off, from the Descriptor
    /// of every endpoint the root lists.
    pub async fn describe(&self, node_id: u64) -> Result<Description, Error> {
        let text = |r: Result<rs_matter::tlv::Utf8Str<'_>, Error>| r.map(str::to_owned).unwrap_or_default();
        let mut d = Description {
            vendor_name: self.exchange(node_id).await?.basic_information().vendor_name_read_with(ROOT, text).await?,
            product_name: self.exchange(node_id).await?.basic_information().product_name_read_with(ROOT, text).await?,
            node_label: self.exchange(node_id).await?.basic_information().node_label_read_with(ROOT, text).await?,
            serial_number: self
                .exchange(node_id)
                .await?
                .basic_information()
                .serial_number_read_with(ROOT, text)
                .await?,
            lights: vec![],
        };
        let parts: Vec<u16> = self
            .exchange(node_id)
            .await?
            .descriptor()
            .parts_list_read_with(ROOT, |r| r.map(|a| a.iter().filter_map(Result::ok).collect()))
            .await??;
        for endpoint in parts {
            let servers: Vec<u32> = self
                .exchange(node_id)
                .await?
                .descriptor()
                .server_list_read_with(endpoint, |r| r.map(|a| a.iter().filter_map(Result::ok).collect()))
                .await??;
            if servers.contains(&ON_OFF) {
                d.lights.push(Light { endpoint, dimmable: servers.contains(&LEVEL_CONTROL) });
            }
        }
        Ok(d)
    }
}

/// What a commissioned node says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Description {
    pub vendor_name: String,
    pub product_name: String,
    pub node_label: String,
    pub serial_number: String,
    pub lights: Vec<Light>,
}

/// An endpoint with the On/Off cluster; `dimmable` when it also has Level Control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Light {
    pub endpoint: u16,
    pub dimmable: bool,
}

#[cfg(test)]
mod e2e {
    use super::*;
    use crate::attest::tests::{NOW, TEST_PAAS};
    use crate::fabric::tests::MemStore;
    use crate::net::{MatterUdp, address};
    use crate::testbed::{Link, Socket, big_stack, device, drive, ep, leak, new_matter, pump, udp};
    use rs_matter::crypto::test_only_crypto;
    use rs_matter::transport::network::NoNetwork;
    use rs_matter::utils::futures::{Either, select};
    use runewatt_plugin_sdk::task::Task;
    use std::cell::RefCell;
    use std::pin::Pin;
    use std::rc::Rc;

    const PASSCODE: u32 = 20202021;
    const DEVELOPMENT: Trust<'static> = Trust { paas: TEST_PAAS, development: true };

    /// Storage shared between "restarts".
    #[derive(Clone, Default)]
    struct Shared(Rc<MemStore>);
    impl Store for Shared {
        fn load(&self) -> Result<Option<Vec<u8>>, String> {
            self.0.load()
        }
        fn save(&self, record: &[u8]) -> Result<(), String> {
            self.0.save(record)
        }
    }

    type DeviceFuture = Pin<Box<dyn Future<Output = Result<(), Error>>>>;

    /// rs-matter's light on a link, kept running across controller lives.
    struct Bench {
        link: Link,
        device_ep: runewatt_plugin_sdk::udp_ipv6::Endpoint,
        device_matter: &'static Matter<'static>,
        device_udp: MatterUdp<Socket>,
        device: Rc<RefCell<Option<DeviceFuture>>>,
        store: Shared,
        next_port: u16,
    }

    impl Bench {
        fn new() -> Self {
            let link = Link::default();
            let device_ep = ep("fe80::d", 5540);
            let (device_matter, device_udp, fut) = device(&link, device_ep.clone());
            let device: DeviceFuture = Box::pin(fut);
            Self {
                link,
                device_ep,
                device_matter,
                device_udp,
                device: Rc::new(RefCell::new(Some(device))),
                store: Shared::default(),
                next_port: 5541,
            }
        }

        /// One controller life: a fresh stack loaded from the store, running
        /// `flow` beside the device until it returns.
        fn life<C: Crypto + 'static, T: 'static>(
            &mut self,
            crypto: &'static C,
            trust: Trust<'static>,
            flow: impl AsyncFnOnce(&'static Controller<'static, &'static C>) -> T + 'static,
        ) -> T {
            let ctl_udp = udp(&self.link, ep("fe80::c", self.next_port));
            self.next_port += 1;
            let matter = new_matter(0);
            let fabric = Fabric::load_or_create(&self.store, &crypto).unwrap();
            let ctl = leak(Controller::new(matter, crypto, fabric, Box::new(self.store.clone()), trust).unwrap());
            let lookup = self.device_ep.clone();
            let net = ctl_udp.clone();
            let controller = async move {
                let resolver = crate::resolve::serve(matter, move |_| Some(lookup.clone()));
                match select(select(matter.run(crypto, net.clone(), net, NoNetwork), resolver), flow(ctl)).await {
                    Either::First(e) => panic!("controller stack ended: {e:?}"),
                    Either::Second(out) => out,
                }
            };
            let slot = self.device.clone();
            let mut task = Task::new(async move {
                let mut dev = slot.borrow_mut().take().unwrap();
                let out = match select(&mut dev, controller).await {
                    Either::First(e) => panic!("device ended: {e:?}"),
                    Either::Second(out) => out,
                };
                *slot.borrow_mut() = Some(dev);
                out
            });
            drive(&mut task, &self.link, &[&pump(&self.device_udp), &pump(&ctl_udp)], 300_000)
        }

        fn device_fabrics(&self) -> usize {
            self.device_matter.with_state(|s| s.fabrics.iter().count())
        }
    }

    /// Commission rs-matter's on/off light, switch it, restart the controller
    /// from storage alone and reach the light again over CASE.
    #[test]
    fn commission_operate_and_survive_a_restart() {
        big_stack(|| {
            let _clock = crate::time::clock_lock();
            let mut bench = Bench::new();
            let device = address(&bench.device_ep).unwrap();
            let node = bench.life(leak(test_only_crypto()), DEVELOPMENT, async move |ctl| {
                let node = ctl.commission(device, PASSCODE, NOW).await.expect("commissioning");
                assert!(!ctl.read_on_off(node.node_id, 1).await.unwrap());
                ctl.set_on_off(node.node_id, 1, true).await.unwrap();
                assert!(ctl.read_on_off(node.node_id, 1).await.unwrap());
                node
            });
            assert!(node.complete);
            assert_eq!((node.vendor_id, node.product_id), (0xFFF1, 0x8001));
            assert_eq!(bench.device_fabrics(), 1, "the light joined one fabric");

            // Second life: a fresh stack and nothing but the stored record.
            let stored = Fabric::decode(&bench.store.load().unwrap().unwrap()).unwrap();
            assert_eq!(stored.nodes, vec![node.clone()]);
            let node_id = node.node_id;
            let on =
                bench.life(leak(test_only_crypto()), DEVELOPMENT, async move |ctl| ctl.read_on_off(node_id, 1).await);
            assert!(on.unwrap(), "the light kept its state and answered the restarted controller");
        });
    }

    /// The light describes itself through Basic Information and its
    /// Descriptors, and its level follows MoveToLevelWithOnOff.
    #[test]
    fn describe_and_dim_the_light() {
        big_stack(|| {
            let _clock = crate::time::clock_lock();
            let mut bench = Bench::new();
            let device = address(&bench.device_ep).unwrap();
            let (description, levels, on) = bench.life(leak(test_only_crypto()), DEVELOPMENT, async move |ctl| {
                let node = ctl.commission(device, PASSCODE, NOW).await.expect("commissioning");
                let description = ctl.describe(node.node_id).await.unwrap();
                let before = ctl.read_level(node.node_id, 1).await.unwrap();
                ctl.set_level(node.node_id, 1, 128).await.unwrap();
                let after = ctl.read_level(node.node_id, 1).await.unwrap();
                let on = ctl.read_on_off(node.node_id, 1).await.unwrap();
                (description, (before, after), on)
            });
            let dev = &rs_matter::dm::devices::test::TEST_DEV_DET;
            assert_eq!(description.vendor_name, dev.vendor_name);
            assert_eq!(description.product_name, dev.product_name);
            assert_eq!(description.serial_number, dev.serial_no);
            assert_eq!(description.lights, vec![Light { endpoint: 1, dimmable: true }]);
            assert_eq!(levels, (Some(1), Some(128)));
            assert!(on, "moving to a level above the minimum turns the light on");
        });
    }

    /// The plugin's command loop over the same light: commission from a
    /// mailbox, describe, dim, switch off, and a wrong passcode as an outcome.
    #[test]
    fn the_worker_turns_commands_into_outcomes() {
        use crate::worker::{Command, Mailbox, Outcome, work};
        big_stack(|| {
            let _clock = crate::time::clock_lock();
            let mut bench = Bench::new();
            let peer = address(&bench.device_ep).unwrap();
            let seen = bench.life(leak(test_only_crypto()), DEVELOPMENT, async move |ctl| {
                let mb = Mailbox::default();
                let next = || {
                    core::future::poll_fn(|_| {
                        let mut o = mb.take_outcomes();
                        if o.is_empty() { core::task::Poll::Pending } else { core::task::Poll::Ready(o.remove(0)) }
                    })
                };
                let script = async {
                    let mut seen = vec![];
                    mb.send(Command::Commission { peer, passcode: PASSCODE });
                    seen.push(next().await);
                    seen.push(next().await);
                    mb.send(Command::Dim { node: 2, endpoint: 1, level: 200 });
                    seen.push(next().await);
                    mb.send(Command::Switch { node: 2, endpoint: 1, on: false, dimmable: true });
                    seen.push(next().await);
                    mb.send(Command::Commission { peer, passcode: PASSCODE + 1 });
                    seen.push(next().await);
                    seen
                };
                let worker = work(ctl, &mb, || NOW);
                // Held in the plugin's Task on the heap, polled from a small Wasm stack.
                let size = core::mem::size_of_val(&worker);
                assert!(size < 1 << 20, "worker future is {size} bytes");
                match select(worker, script).await {
                    Either::First(never) => never,
                    Either::Second(seen) => seen,
                }
            });
            assert!(matches!(&seen[0], Outcome::Commissioned(n) if n.node_id == 2 && n.complete), "{:?}", seen[0]);
            assert!(
                matches!(&seen[1], Outcome::Described(2, d) if d.lights == [Light { endpoint: 1, dimmable: true }])
            );
            assert_eq!(seen[2], Outcome::Light { node: 2, endpoint: 1, on: true, level: Some(200) });
            assert_eq!(seen[3], Outcome::Light { node: 2, endpoint: 1, on: false, level: Some(200) });
            assert!(matches!(&seen[4], Outcome::CommissionFailed(e) if e.contains("Pase")), "{:?}", seen[4]);
        });
    }

    /// A device that never answers fails at PASE once retransmissions end,
    /// well inside the plugin harness's two virtual minutes.
    #[test]
    fn a_silent_device_fails_at_pase_in_bounded_time() {
        big_stack(|| {
            let _clock = crate::time::clock_lock();
            let mut bench = Bench::new();
            let silent = address(&ep("fe80::5", 5550)).unwrap();
            let start = crate::time::now_ms();
            let failed = bench.life(leak(test_only_crypto()), DEVELOPMENT, async move |ctl| {
                ctl.commission(silent, PASSCODE, NOW).await
            });
            let took = crate::time::now_ms() - start;
            assert!(matches!(failed, Err(CommissionError::Device { step: Step::Pase, .. })), "{failed:?}");
            assert!(took < 60_000, "gave up after {took} ms");
        });
    }

    /// Without the test roots (production trust) the same light is refused
    /// after PASE: it gets no certificate, no node id is spent, and it can
    /// still be commissioned by a controller that does trust it.
    #[test]
    fn an_untrusted_device_is_refused_and_left_unchanged() {
        big_stack(|| {
            let _clock = crate::time::clock_lock();
            let mut bench = Bench::new();
            let device = address(&bench.device_ep).unwrap();
            let production = Trust { paas: &[], development: false };
            let refused = bench.life(leak(test_only_crypto()), production, async move |ctl| {
                ctl.commission(device, PASSCODE, NOW).await
            });
            assert_eq!(refused, Err(CommissionError::Refused(Refused::UntrustedRoot)));
            assert_eq!(bench.device_fabrics(), 0);
            let stored = Fabric::decode(&bench.store.load().unwrap().unwrap()).unwrap();
            assert_eq!((stored.next_node_id, stored.nodes.len()), (2, 0), "no node id spent");

            let wrong = bench.life(leak(test_only_crypto()), DEVELOPMENT, async move |ctl| {
                ctl.commission(device, PASSCODE + 1, NOW).await
            });
            assert!(matches!(wrong, Err(CommissionError::Device { step: Step::Pase, .. })), "{wrong:?}");

            let node = bench
                .life(leak(test_only_crypto()), DEVELOPMENT, async move |ctl| {
                    ctl.commission(device, PASSCODE, NOW).await
                })
                .unwrap();
            assert_eq!(node.node_id, 2);
            assert_eq!(bench.device_fabrics(), 1);
        });
    }
}
