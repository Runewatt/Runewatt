//! The controller's fabric: its certificate authority, its own operational
//! identity, and the nodes it has commissioned, kept as one record in private
//! plugin storage.
//!
//! The record is written whole under a single key, so a crash leaves either
//! the old record or the new one. A node id is reserved (and the record
//! saved) before any certificate for it is issued, so ids are never reused,
//! even if commissioning stops half way. A record that cannot be read is an
//! error, never a reason to make a new fabric: that would orphan every
//! device commissioned so far.
//!
//! The root key signs the intermediate (ICAC) once and is then discarded, as
//! the rs-matter commissioning tests do; the ICAC key signs node certificates.
use core::num::NonZeroU8;
use rs_matter::Matter;
use rs_matter::cert::MAX_CERT_TLV_AND_ASN1_LEN;
use rs_matter::cert::r#gen::VALID_FOREVER;
use rs_matter::crypto::{
    CanonAeadKey, CanonAeadKeyRef, CanonPkcSecretKey, CanonPkcSecretKeyRef, Crypto, Rng as _, SecretKey,
    SigningSecretKey,
};
use rs_matter::error::Error;
use rs_matter::onboard::cac::{IcacGenerator, RcacGenerator};
use rs_matter::onboard::noc::NocGenerator;
use runewatt_plugin_sdk::serde_json;
use serde::{Deserialize, Serialize};

/// The storage key of the record.
pub const STORAGE_KEY: &str = "fabric";
/// The record format this code writes and reads.
pub const FORMAT: u32 = 1;
/// The vendor id the controller reports as fabric administrator: 0xFFF1 is a
/// test vendor id. A real one needs CSA membership; devices accept any.
pub const ADMIN_VENDOR_ID: u16 = 0xFFF1;
/// The controller's own node id; commissioned nodes count up from 2.
pub const CONTROLLER_NODE_ID: u64 = 1;

/// Private storage, a single key.
pub trait Store {
    fn load(&self) -> Result<Option<Vec<u8>>, String>;
    fn save(&self, record: &[u8]) -> Result<(), String>;
}

/// Plugin storage.
pub struct PluginStore;

impl Store for PluginStore {
    fn load(&self) -> Result<Option<Vec<u8>>, String> {
        runewatt_plugin_sdk::storage::get(STORAGE_KEY).map_err(|e| e.to_string())
    }
    fn save(&self, record: &[u8]) -> Result<(), String> {
        runewatt_plugin_sdk::storage::set(STORAGE_KEY, record).map_err(|e| e.to_string())
    }
}

/// A commissioned node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub node_id: u64,
    pub vendor_id: u16,
    pub product_id: u16,
    /// Set once CommissioningComplete succeeded over CASE. A node without it
    /// may hold our certificate (its fail-safe expiry removes it again).
    #[serde(default)]
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fabric {
    pub format: u32,
    pub fabric_id: u64,
    #[serde(with = "hex")]
    pub rcac: Vec<u8>,
    #[serde(with = "hex")]
    pub icac: Vec<u8>,
    #[serde(with = "hex")]
    pub icac_key: Vec<u8>,
    #[serde(with = "hex")]
    pub controller_key: Vec<u8>,
    #[serde(with = "hex")]
    pub controller_noc: Vec<u8>,
    #[serde(with = "hex")]
    pub ipk: Vec<u8>,
    /// The next node id to hand out. Only ever grows.
    pub next_node_id: u64,
    pub nodes: Vec<Node>,
}

#[derive(Debug)]
pub enum LoadError {
    /// Storage refused the read: retry later, do not replace the record.
    Storage(String),
    /// The record is there but unreadable, or from a newer format.
    Unreadable(String),
}

impl core::fmt::Display for LoadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Storage(e) => write!(f, "could not read the fabric record: {e}"),
            Self::Unreadable(e) => write!(f, "the fabric record is unreadable: {e}"),
        }
    }
}

impl Fabric {
    /// A new fabric with a random id, root, intermediate, controller identity
    /// and IPK.
    pub fn create<C: Crypto>(crypto: &C) -> Result<Self, Error> {
        let mut id = [0u8; 8];
        crypto.rand()?.fill_bytes(&mut id);
        // Fabric id 0 is reserved.
        let fabric_id = u64::from_be_bytes(id).max(1);

        let mut rcac_buf = [0u8; MAX_CERT_TLV_AND_ASN1_LEN];
        let mut rcac_gen = RcacGenerator::new(&mut rcac_buf);
        let (rcac_key, rcac) = rcac_gen.generate(crypto, fabric_id, VALID_FOREVER)?;
        let mut icac_buf = [0u8; MAX_CERT_TLV_AND_ASN1_LEN];
        let mut icac_gen = IcacGenerator::new(&mut icac_buf);
        let (icac_key, icac) = icac_gen.generate(crypto, rcac_key.reference(), rcac, VALID_FOREVER)?;
        drop(rcac_key);

        let controller = crypto.generate_secret_key()?;
        let mut csr_buf = [0u8; 256];
        let csr = controller.csr(&mut csr_buf)?;
        let mut controller_key = CanonPkcSecretKey::new();
        controller.write_canon(&mut controller_key)?;
        let mut noc_buf = [0u8; MAX_CERT_TLV_AND_ASN1_LEN];
        let mut noc_gen = NocGenerator::create(icac_key.reference(), rcac, icac, &mut noc_buf)?;
        let noc = noc_gen.generate(crypto, csr, CONTROLLER_NODE_ID, &[], VALID_FOREVER)?.to_vec();

        let mut ipk = CanonAeadKey::new();
        crypto.rand()?.fill_bytes(ipk.access_mut());

        Ok(Self {
            format: FORMAT,
            fabric_id,
            rcac: rcac.to_vec(),
            icac: icac.to_vec(),
            icac_key: icac_key.access().to_vec(),
            controller_key: controller_key.access().to_vec(),
            controller_noc: noc,
            ipk: ipk.access().to_vec(),
            next_node_id: CONTROLLER_NODE_ID + 1,
            nodes: Vec::new(),
        })
    }

    pub fn decode(record: &[u8]) -> Result<Self, LoadError> {
        let fabric: Self = serde_json::from_slice(record).map_err(|e| LoadError::Unreadable(e.to_string()))?;
        if fabric.format != FORMAT {
            return Err(LoadError::Unreadable(format!("format {} is not {FORMAT}", fabric.format)));
        }
        if fabric.icac_key.len() != 32 || fabric.controller_key.len() != 32 || fabric.ipk.len() != 16 {
            return Err(LoadError::Unreadable("key lengths".into()));
        }
        Ok(fabric)
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("a fabric always serializes")
    }

    /// The stored fabric, or a new one saved before it is returned.
    pub fn load_or_create<C: Crypto>(store: &dyn Store, crypto: &C) -> Result<Self, LoadError> {
        match store.load().map_err(LoadError::Storage)? {
            Some(record) => Self::decode(&record),
            None => {
                let fabric = Self::create(crypto).map_err(|e| LoadError::Unreadable(e.to_string()))?;
                store.save(&fabric.encode()).map_err(LoadError::Storage)?;
                Ok(fabric)
            }
        }
    }

    pub fn save(&self, store: &dyn Store) -> Result<(), String> {
        store.save(&self.encode())
    }

    /// Reserve a node id and save, before anything is issued for it.
    pub fn reserve_node_id(&mut self, store: &dyn Store) -> Result<u64, String> {
        let id = self.next_node_id;
        self.next_node_id += 1;
        if let Err(e) = self.save(store) {
            self.next_node_id = id;
            return Err(e);
        }
        Ok(id)
    }

    /// Record a node (replacing one with the same id) and save.
    pub fn put_node(&mut self, node: Node, store: &dyn Store) -> Result<(), String> {
        self.nodes.retain(|n| n.node_id != node.node_id);
        self.nodes.push(node);
        self.save(store)
    }

    /// Install the controller's identity into a Matter stack, returning the
    /// fabric index operational sessions use.
    pub fn install<C: Crypto>(&self, matter: &Matter<'_>, crypto: &C) -> Result<NonZeroU8, Error> {
        let key: &[u8; 32] =
            self.controller_key.as_slice().try_into().map_err(|_| rs_matter::error::ErrorCode::InvalidData)?;
        let ipk: &[u8; 16] = self.ipk.as_slice().try_into().map_err(|_| rs_matter::error::ErrorCode::InvalidData)?;
        matter.with_state(|state| {
            state
                .fabrics
                .add(
                    crypto,
                    CanonPkcSecretKeyRef::new(key),
                    &self.rcac,
                    &self.controller_noc,
                    &self.icac,
                    Some(CanonAeadKeyRef::new(ipk)),
                    ADMIN_VENDOR_ID,
                    CONTROLLER_NODE_ID,
                )
                .map(|f| f.fab_idx())
        })
    }

    /// The ICAC signing key, for a [`NocGenerator`].
    pub fn icac_key(&self) -> CanonPkcSecretKeyRef<'_> {
        CanonPkcSecretKeyRef::new(self.icac_key.as_slice().try_into().expect("checked on decode and create"))
    }
}

mod hex {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        if !s.len().is_multiple_of(2) {
            return Err(serde::de::Error::custom("odd hex length"));
        }
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(s.get(i..i + 2).unwrap_or("x"), 16).map_err(serde::de::Error::custom))
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rs_matter::crypto::test_only_crypto;
    use std::cell::{Cell, RefCell};

    /// In-memory storage that can be told to fail.
    #[derive(Default)]
    pub struct MemStore {
        pub record: RefCell<Option<Vec<u8>>>,
        pub fail_reads: Cell<bool>,
        pub fail_writes: Cell<bool>,
        pub writes: Cell<u32>,
    }

    impl Store for MemStore {
        fn load(&self) -> Result<Option<Vec<u8>>, String> {
            if self.fail_reads.get() {
                return Err("busy".into());
            }
            Ok(self.record.borrow().clone())
        }
        fn save(&self, record: &[u8]) -> Result<(), String> {
            if self.fail_writes.get() {
                return Err("full".into());
            }
            self.writes.set(self.writes.get() + 1);
            *self.record.borrow_mut() = Some(record.to_vec());
            Ok(())
        }
    }

    #[test]
    fn a_fabric_is_created_once_and_read_back_identically() {
        let store = MemStore::default();
        let crypto = test_only_crypto();
        let first = Fabric::load_or_create(&store, &crypto).unwrap();
        assert_eq!(store.writes.get(), 1, "saved before use");
        let again = Fabric::load_or_create(&store, &crypto).unwrap();
        assert_eq!(first, again);
        assert_eq!(store.writes.get(), 1, "loading does not rewrite");
    }

    #[test]
    fn an_unreadable_record_is_never_replaced() {
        let store = MemStore::default();
        let crypto = test_only_crypto();
        store.fail_reads.set(true);
        assert!(matches!(Fabric::load_or_create(&store, &crypto), Err(LoadError::Storage(_))));
        store.fail_reads.set(false);
        *store.record.borrow_mut() = Some(b"{\"format\":1,".to_vec());
        assert!(matches!(Fabric::load_or_create(&store, &crypto), Err(LoadError::Unreadable(_))));
        let mut newer = Fabric::create(&crypto).unwrap();
        newer.format = 2;
        *store.record.borrow_mut() = Some(newer.encode());
        assert!(matches!(Fabric::load_or_create(&store, &crypto), Err(LoadError::Unreadable(_))));
        assert_eq!(store.writes.get(), 0, "nothing overwrote the record");
    }

    #[test]
    fn node_ids_are_reserved_durably_and_never_reused() {
        let store = MemStore::default();
        let crypto = test_only_crypto();
        let mut fabric = Fabric::load_or_create(&store, &crypto).unwrap();
        let a = fabric.reserve_node_id(&store).unwrap();
        // "Restart" without recording the node: the id stays used.
        let mut fabric = Fabric::load_or_create(&store, &crypto).unwrap();
        let b = fabric.reserve_node_id(&store).unwrap();
        assert_eq!((a, b), (2, 3));
        store.fail_writes.set(true);
        assert!(fabric.reserve_node_id(&store).is_err());
        assert_eq!(fabric.next_node_id, 4, "an unsaved reservation is not handed out");
    }

    #[test]
    fn the_stored_identity_installs_into_a_fresh_stack() {
        use rs_matter::dm::devices::test::{TEST_DEV_ATT, TEST_DEV_COMM, TEST_DEV_DET};
        use rs_matter::utils::init::InitMaybeUninit;
        let crypto = test_only_crypto();
        let fabric = Fabric::create(&crypto).unwrap();
        let decoded = Fabric::decode(&fabric.encode()).unwrap();
        let mut slot = Box::new(core::mem::MaybeUninit::<Matter>::uninit());
        let matter = slot.init_with(Matter::init(&TEST_DEV_DET, TEST_DEV_COMM, &TEST_DEV_ATT, 0));
        let idx = decoded.install(matter, &crypto).unwrap();
        matter.with_state(|s| {
            let f = s.fabrics.fabric(idx).unwrap();
            assert_eq!(f.fabric_id(), fabric.fabric_id);
            assert_eq!(f.node_id(), CONTROLLER_NODE_ID);
        });
    }
}
