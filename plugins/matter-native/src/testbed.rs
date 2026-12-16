//! Native test bed: the controller against rs-matter's own on/off light,
//! an independent device implementation, over an in-memory scoped IPv6 link.
//!
//! The device is built as rs-matter 0.5.1 builds it in
//! `tests/commissioning.rs` and `examples/src/bin/onoff_light.rs`
//! (Apache-2.0, Project CHIP Authors): root endpoint plus endpoint 1 with
//! Descriptor and On/Off coupled to Level Control as in
//! `tests/unreadable_persistence.rs`, its test attestation credentials,
//! passcode 20202021. Both stacks use this crate's network adapter and clock, and one
//! `Task` runs them, so the test exercises the same polling the plugin does.
use crate::net::{Datagrams, MatterUdp};
use crate::time;
use rs_matter::Matter;
use rs_matter::crypto::{Crypto, test_only_crypto};
use rs_matter::dm::clusters::app::level_control::{self, LevelControlHooks, test::TestLevelControlDeviceLogic};
use rs_matter::dm::clusters::app::on_off::{self, OnOffHooks, test::TestOnOffDeviceLogic};
use rs_matter::dm::clusters::desc::{self, ClusterHandler as _};
use rs_matter::dm::devices::DEV_TYPE_ON_OFF_LIGHT;
use rs_matter::dm::devices::test::{TEST_DEV_ATT, TEST_DEV_COMM, TEST_DEV_DET};
use rs_matter::dm::{Async, DataModel, Dataver, Endpoint as DmEndpoint, Node, endpoints};
use rs_matter::error::Error;
use rs_matter::im::subscriptions::DEFAULT_MAX_SUBSCRIPTIONS;
use rs_matter::im::{InteractionModel, InteractionModelState};
use rs_matter::persist::DummyKvBlobStore;
use rs_matter::respond::DefaultResponder;
use rs_matter::sc::pase::MAX_COMM_WINDOW_TIMEOUT_SECS;
use rs_matter::transport::MatterBuffers;
use rs_matter::transport::network::NoNetwork;
use rs_matter::utils::futures::{Coalesce, select4};
use rs_matter::utils::init::InitMaybeUninit;
use rs_matter::{clusters, devices, root_endpoint};
use runewatt_plugin_sdk::task::Task;
use runewatt_plugin_sdk::udp_ipv6::{Datagram, Endpoint, Inbox, Limits, Receive};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// Queued datagrams per bound `(address, port)`.
type Queues = HashMap<(String, u16), VecDeque<Datagram>>;

/// A link: one queue per bound endpoint. Datagrams to nobody are lost.
#[derive(Clone, Default)]
pub struct Link(Rc<RefCell<Queues>>);

impl Link {
    pub fn socket(&self, me: Endpoint) -> Socket {
        self.0.borrow_mut().entry((me.address.clone(), me.port)).or_default();
        Socket { link: self.clone(), me }
    }
    pub fn in_flight(&self) -> usize {
        self.0.borrow().values().map(VecDeque::len).sum()
    }
}

pub struct Socket {
    link: Link,
    me: Endpoint,
}

impl Receive for Socket {
    fn try_receive(&self, _max: u32) -> runewatt_plugin_sdk::Result<Option<Datagram>> {
        Ok(self.link.0.borrow_mut().get_mut(&(self.me.address.clone(), self.me.port)).and_then(VecDeque::pop_front))
    }
}

impl Datagrams for Socket {
    fn send(&self, to: &Endpoint, data: &[u8]) -> runewatt_plugin_sdk::Result<()> {
        // Link-local without the interface would not route on a real host.
        assert!(!to.address.starts_with("fe80") || to.scope_id == self.me.scope_id, "scope lost: {to:?}");
        if let Some(q) = self.link.0.borrow_mut().get_mut(&(to.address.clone(), to.port)) {
            q.push_back(Datagram { source: self.me.clone(), data: data.to_vec() });
        }
        Ok(())
    }
}

pub fn udp(link: &Link, me: Endpoint) -> MatterUdp<Socket> {
    MatterUdp::new(Rc::new(Inbox::new(link.socket(me), Limits::default())))
}

pub fn leak<T>(v: T) -> &'static T {
    Box::leak(Box::new(v))
}

pub fn new_matter(port: u16) -> &'static Matter<'static> {
    let slot: &'static mut core::mem::MaybeUninit<Matter<'static>> =
        Box::leak(Box::new(core::mem::MaybeUninit::uninit()));
    slot.init_with(Matter::init(&TEST_DEV_DET, TEST_DEV_COMM, &TEST_DEV_ATT, port))
}

const NODE: Node<'static> = Node {
    endpoints: &[
        root_endpoint!(eth),
        DmEndpoint::new(
            1,
            devices!(DEV_TYPE_ON_OFF_LIGHT),
            clusters!(desc::DescHandler::CLUSTER, TestOnOffDeviceLogic::CLUSTER, TestLevelControlDeviceLogic::CLUSTER),
        ),
    ],
};

fn data_model<'a, OH: OnOffHooks, LH: LevelControlHooks>(
    matter: &'a Matter<'a>,
    mut rand: impl rand_core::Rng + Copy,
    on_off: &'a on_off::OnOffHandler<'a, OH, LH>,
    level: &'a level_control::LevelControlHandler<'a, LH, OH>,
) -> impl DataModel + 'a {
    (
        NODE,
        endpoints::EthSysHandlerBuilder::new()
            .build(matter, rand)
            .chain(
                |e, c| e == 1 && c == desc::DescHandler::CLUSTER.id,
                Async(desc::DescHandler::new(Dataver::new_rand(&mut rand)).adapt()),
            )
            .chain(|e, c| e == 1 && c == TestOnOffDeviceLogic::CLUSTER.id, Async(on_off::HandlerAdaptor(on_off)))
            .chain(
                |e, c| e == 1 && c == TestLevelControlDeviceLogic::CLUSTER.id,
                Async(level_control::HandlerAdaptor(level)),
            ),
    )
}

/// The device: its stack and the future that runs it, with a commissioning
/// window open.
pub fn device(
    link: &Link,
    me: Endpoint,
) -> (&'static Matter<'static>, MatterUdp<Socket>, impl Future<Output = Result<(), Error>> + use<>) {
    let matter = new_matter(me.port);
    let crypto = leak(test_only_crypto());
    let mut rand = crypto.rand().unwrap();
    let buffers: &'static MatterBuffers = {
        let slot: &'static mut core::mem::MaybeUninit<MatterBuffers> =
            Box::leak(Box::new(core::mem::MaybeUninit::uninit()));
        slot.init_with(MatterBuffers::init())
    };
    let state = leak(InteractionModelState::<DEFAULT_MAX_SUBSCRIPTIONS, 0>::new());
    let on_off = leak(on_off::OnOffHandler::new(
        Dataver::new_rand(&mut rand),
        1,
        rs_matter::persist::VENDOR_KEYS_START + 0x10,
        TestOnOffDeviceLogic::new(false),
    ));
    let level = leak(level_control::LevelControlHandler::new(
        Dataver::new_rand(&mut rand),
        1,
        rs_matter::persist::VENDOR_KEYS_START + 0x11,
        TestLevelControlDeviceLogic::new(),
    ));
    on_off.init(Some(level));
    level.init(Some(on_off));
    let kv = leak(matter.kv(DummyKvBlobStore));
    let dm = leak(InteractionModel::new(matter, crypto, buffers, data_model(matter, rand, on_off, level), kv, state));
    matter.open_basic_comm_window(MAX_COMM_WINDOW_TIMEOUT_SECS, crypto, &()).unwrap();
    let responder = leak(DefaultResponder::new(dm));
    let net = udp(link, me);
    let handle = net.clone();
    let fut = async move {
        select4(
            matter.run(crypto, net.clone(), net.clone(), NoNetwork),
            responder.run::<4, 4>(),
            dm.run(),
            core::future::pending::<Result<(), Error>>(),
        )
        .coalesce()
        .await
    };
    (matter, handle, fut)
}

/// Run `task` to completion as the plugin would: pump every inbox, poll with
/// a budget, and move the clock to the next timer only when nothing is in
/// flight. Panics past `limit_ms` of virtual time.
pub fn drive<T>(task: &mut Task<T>, link: &Link, pumps: &[&dyn Fn()], limit_ms: u64) -> T {
    let start = time::now_ms();
    for _ in 0..1_000_000 {
        for pump in pumps {
            pump();
        }
        if let Some(done) = task.run(1_000) {
            return done;
        }
        if link.in_flight() > 0 {
            continue;
        }
        let now = time::now_ms();
        let next = time::take_next_deadline().unwrap_or(now + 10);
        time::advance(next.saturating_sub(now).max(1));
        assert!(time::now_ms() - start < limit_ms, "still running after {limit_ms} ms of virtual time");
    }
    panic!("the task never settled");
}

/// Run `f` on a thread with room for rs-matter's futures in debug builds.
pub fn big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(64 << 20).spawn(f).unwrap().join().unwrap();
}

pub fn ep(address: &str, port: u16) -> Endpoint {
    Endpoint { address: address.into(), port, scope_id: 7 }
}

pub fn pump<S: Datagrams>(udp: &MatterUdp<S>) -> impl Fn() + '_ {
    move || {
        udp.inbox().pump().unwrap();
    }
}
