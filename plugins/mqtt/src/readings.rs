//! Field revisions distinguish a fresh report from an unchanged cached value.
use std::{collections::BTreeMap, ops::Deref};

#[derive(Clone)]
pub struct Readings {
    values: BTreeMap<String, String>,
    revisions: BTreeMap<String, u64>,
    next_revision: u64,
    instance: u64,
    epoch: u64,
}

impl Readings {
    pub fn new(instance: u64) -> Self {
        Self { values: BTreeMap::new(), revisions: BTreeMap::new(), next_revision: 0, instance, epoch: 0 }
    }

    pub fn same_lifetime(&self, before: &Self) -> bool {
        (self.instance, self.epoch) == (before.instance, before.epoch)
    }

    pub fn unchanged(&self, role: &str, before: &Self) -> bool {
        self.same_lifetime(before) && self.revisions.get(role) == before.revisions.get(role)
    }

    /// Record evidence even when the reading (or its derived marker) is unchanged.
    pub fn touch(&mut self, role: &str) {
        self.next_revision = self.next_revision.wrapping_add(1);
        self.revisions.insert(role.into(), self.next_revision);
    }

    pub fn insert(&mut self, role: String, value: String) -> Option<String> {
        self.touch(&role);
        self.values.insert(role, value)
    }

    pub fn remove(&mut self, role: &str) -> Option<String> {
        self.touch(role);
        self.values.remove(role)
    }

    pub fn extend(&mut self, values: BTreeMap<String, String>) {
        for (role, value) in values {
            self.insert(role, value);
        }
    }

    pub fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.values.clear();
        self.revisions.clear();
    }
}

// Immutable map access keeps renderers and command planners simple. Deliberately
// no DerefMut: every write must participate in report ordering.
impl Deref for Readings {
    type Target = BTreeMap<String, String>;
    fn deref(&self) -> &Self::Target {
        &self.values
    }
}
