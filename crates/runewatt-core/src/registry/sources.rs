//! One device that several integrations provide. Runewatt joins two integrations' devices when
//! the MAC address behind the LAN address one of them gave matches the other's (the MAC comes
//! from this machine's own neighbor table, see the plugin bridge), separates them again when
//! the owner says they aren't the same, and shows one integration's entities on a joined
//! device if the owner prefers it (the others are hidden, not removed).
//!
//! The rules, in order: a child device (one with a parent, such as a light behind a hub) never
//! gets a learned MAC; two devices of the same integration never join (when two of them map to
//! one MAC it's a hub and what hangs off it, so neither keeps it); devices the owner separated
//! never join again; and a device with a lock, alarm, camera or other sensitive entity never
//! joins another, so a device-targeted call can't reach an integration it didn't come from.

use super::device::{DeviceEntry, LearnedMac, normalize_mac};
use super::entity::HIDDEN_BY_SOURCE;
use super::{MAX_DEVICE_IDENTIFIERS, Registries, RegistryError, random_id};

/// What [`Registries::learn_mac`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacOutcome {
    /// Nothing: a child device, or it had this MAC already.
    Unchanged,
    /// Added to the device's connections.
    Attached,
    /// The device was joined with the one that had the MAC; this is the device now.
    Joined(String),
    /// Only noted: another of the integration's devices is at the same address, or the device
    /// that has the MAC can't be joined.
    Noted,
}

impl Registries {
    /// The integrations providing a device, each with how many of its entities are on it:
    /// the ones whose identifiers it holds first, then any other whose entities point at it.
    pub fn sources(&self, device_id: &str) -> Vec<(String, usize)> {
        let Some(d) = self.devices.get(device_id) else { return vec![] };
        let mut out: Vec<(String, usize)> = d.platforms().into_iter().map(|p| (p, 0)).collect();
        for e in self.entities.entities_for_device(&d.id) {
            match out.iter_mut().find(|(p, _)| *p == e.platform) {
                Some((_, n)) => *n += 1,
                None => out.push((e.platform.clone(), 1)),
            }
        }
        out
    }

    fn carries_sensitive(&self, device_id: &str, sensitive: &dyn Fn(&str) -> bool) -> bool {
        self.entities.entities_for_device(device_id).iter().any(|e| sensitive(e.entity_id.domain()))
    }

    /// `platform`'s device `device_id` is at a LAN address whose MAC is `mac`: note it, add it
    /// to the device's connections, or join the device with another integration's device that
    /// has it, by the rules in this module's docs. `sensitive` says which entity domains keep a
    /// device from joining.
    pub fn learn_mac(
        &self,
        device_id: &str,
        platform: &str,
        mac: &str,
        sensitive: &dyn Fn(&str) -> bool,
    ) -> Result<MacOutcome, RegistryError> {
        let mac = normalize_mac(mac).ok_or_else(|| RegistryError::Invalid(format!("{mac:?} isn't a MAC address")))?;
        let dev = self.devices.get(device_id).ok_or_else(|| RegistryError::NotFound(format!("device {device_id}")))?;
        let device_id = dev.id.as_str();
        if !dev.platforms().iter().any(|p| p == platform) {
            return Err(RegistryError::Invalid(format!("device {device_id} isn't one of {platform}'s")));
        }
        if dev.parent_device_id.is_some() {
            return Ok(MacOutcome::Unchanged);
        }
        let all = self.devices.list();
        let mine = |d: &DeviceEntry| d.identifiers.iter().any(|(dom, _)| dom == platform);
        let siblings: Vec<&DeviceEntry> = all
            .iter()
            .filter(|d| d.id != dev.id && mine(d))
            .filter(|d| d.has_mac(&mac) || d.learned_macs.iter().any(|l| l.platform == platform && l.mac == mac))
            .collect();
        if !siblings.is_empty() {
            for s in siblings {
                self.detach(&s.id, platform)?;
            }
            self.note(device_id, platform, &mac)?;
            return Ok(MacOutcome::Noted);
        }
        let own = dev.learned_macs.iter().find(|l| l.platform == platform).cloned();
        if let Some(o) = &own {
            if o.mac == mac && o.attached && dev.has_mac(&mac) {
                return Ok(MacOutcome::Unchanged);
            }
            // The address now answers with another MAC (DHCP gave it to something else, or the
            // device was replaced). A joined device stays as it is; a lone one follows.
            if o.mac != mac && dev.platforms().len() > 1 {
                return Ok(MacOutcome::Unchanged);
            }
            if o.mac != mac && o.attached {
                self.detach(device_id, platform)?;
            }
        }
        let Some(holder) = all.iter().find(|d| d.id != dev.id && d.has_mac(&mac)) else {
            let mut attached = false;
            self.devices.edit(device_id, |d| {
                attached = d.has_mac(&mac) || d.connections.len() < MAX_DEVICE_IDENTIFIERS;
                if attached && !d.has_mac(&mac) {
                    d.connections.push(("mac".into(), mac.clone()));
                }
                set_record(d, platform, &mac, attached);
                true
            })?;
            return Ok(if attached { MacOutcome::Attached } else { MacOutcome::Noted });
        };
        let (dp, hp) = (dev.platforms(), holder.platforms());
        let blocked = holder.parent_device_id.is_some()
            || holder.kept_apart.iter().any(|p| dp.contains(p))
            || dev.kept_apart.iter().any(|p| hp.contains(p))
            || self.carries_sensitive(&holder.id, sensitive)
            || self.carries_sensitive(&dev.id, sensitive);
        if blocked {
            self.note(device_id, platform, &mac)?;
            return Ok(MacOutcome::Noted);
        }
        // The older device stays, so the id automations know is the one that was there first.
        let (keep, gone) =
            if holder.created_at <= dev.created_at { (&holder.id, &dev.id) } else { (&dev.id, &holder.id) };
        self.devices.edit(device_id, |d| {
            set_record(d, platform, &mac, true);
            true
        })?;
        if self.devices.absorb(keep, gone).is_err() {
            self.note(device_id, platform, &mac)?;
            return Ok(MacOutcome::Noted);
        }
        self.entities.move_device(gone, keep, None);
        self.apply_preferred_source(keep);
        Ok(MacOutcome::Joined(keep.clone()))
    }

    /// Record `mac` for `platform` on a device without attaching it (taking off one it had).
    fn note(&self, device_id: &str, platform: &str, mac: &str) -> Result<(), RegistryError> {
        if self
            .devices
            .get(device_id)
            .is_some_and(|d| d.learned_macs.iter().any(|l| l.platform == platform && l.attached))
        {
            self.detach(device_id, platform)?;
        }
        self.devices.edit(device_id, |d| {
            let same = d.learned_macs.iter().any(|l| l.platform == platform && l.mac == mac && !l.attached);
            set_record(d, platform, mac, false);
            !same
        })?;
        Ok(())
    }

    /// Undo what `platform`'s learned MAC did to a device: separate its part if the device was
    /// joined, else take the MAC off it. Its record stays, noted.
    fn detach(&self, device_id: &str, platform: &str) -> Result<(), RegistryError> {
        let Some(d) = self.devices.get(device_id) else { return Ok(()) };
        if !d.learned_macs.iter().any(|l| l.platform == platform && l.attached) {
            return Ok(());
        }
        if d.platforms().len() > 1 {
            self.split(device_id, platform, false)?;
            return Ok(());
        }
        self.devices.edit(device_id, |d| {
            unlearn(d, platform);
            true
        })?;
        Ok(())
    }

    /// The owner says `platform`'s part of a joined device is a device of its own: it gets its
    /// own device again (with the id it had before it was joined, if that's free) and its
    /// entities, and the two are never joined by MAC again. Returns the separated device.
    pub fn separate_source(&self, device_id: &str, platform: &str) -> Result<DeviceEntry, RegistryError> {
        self.split(device_id, platform, true)
    }

    fn split(&self, device_id: &str, platform: &str, keep_apart: bool) -> Result<DeviceEntry, RegistryError> {
        let d = self.devices.get(device_id).ok_or_else(|| RegistryError::NotFound(format!("device {device_id}")))?;
        let device_id = d.id.as_str();
        let ids: Vec<(String, String)> = d.identifiers.iter().filter(|(dom, _)| dom == platform).cloned().collect();
        if ids.is_empty() {
            return Err(RegistryError::Invalid(format!("{platform} doesn't provide device {device_id}")));
        }
        let rest: Vec<String> = d.platforms().into_iter().filter(|p| p != platform).collect();
        if rest.is_empty() {
            return Err(RegistryError::Invalid(format!("{platform} is the only integration providing {device_id}")));
        }
        let old = d.joined.iter().find(|(p, _)| p == platform).map(|(_, old)| old.clone());
        // Free, or only naming this device (as one joined into it).
        let free = |old: &String| self.devices.resolve(old).is_none_or(|now| now == device_id);
        let id = old.clone().filter(free).unwrap_or_else(random_id);
        let learned: Vec<LearnedMac> = d
            .learned_macs
            .iter()
            .filter(|l| l.platform == platform)
            .map(|l| LearnedMac { attached: false, ..l.clone() })
            .collect();
        self.devices.edit(device_id, |d| {
            unlearn(d, platform);
            d.learned_macs.retain(|l| l.platform != platform);
            d.identifiers.retain(|(dom, _)| dom != platform);
            d.joined.retain(|(p, _)| p != platform);
            // The old id names the separated device again, not this one.
            d.former_ids.retain(|x| Some(x) != old.as_ref());
            if keep_apart && !d.kept_apart.iter().any(|p| p == platform) {
                d.kept_apart.push(platform.to_owned());
            }
            if d.preferred_source.as_deref() == Some(platform) {
                d.preferred_source = None;
            }
            true
        })?;
        let new = DeviceEntry {
            id,
            identifiers: ids,
            connections: vec![],
            learned_macs: learned,
            joined: vec![],
            former_ids: vec![],
            preferred_source: None,
            kept_apart: if keep_apart { rest } else { vec![] },
            name_by_user: None,
            labels: vec![],
            config_entry_id: None,
            config_subentry_id: None,
            config_entries: vec![],
            primary_config_entry: None,
            parent_device_id: None,
            via_device_id: None,
            ..d.clone()
        };
        let new = self.devices.insert(new)?;
        for e in self.entities.move_device(device_id, &new.id, Some(platform)) {
            self.entities.set_source_hidden(&e, false);
        }
        self.apply_preferred_source(device_id);
        Ok(new)
    }

    /// Show only `platform`'s entities on a device (the others' are hidden with
    /// `hidden_by: "source"`), or, with `None`, all of them again.
    pub fn prefer_source(&self, device_id: &str, platform: Option<&str>) -> Result<DeviceEntry, RegistryError> {
        if let Some(p) = platform
            && !self.sources(device_id).iter().any(|(x, _)| x == p)
        {
            return Err(RegistryError::Invalid(format!("{p} doesn't provide device {device_id}")));
        }
        let d = self.devices.edit(device_id, |d| {
            let changed = d.preferred_source.as_deref() != platform;
            d.preferred_source = platform.map(str::to_owned);
            changed
        })?;
        self.apply_preferred_source(&d.id);
        Ok(d)
    }

    /// Hide or show a device's entities by its preferred source (after it changes, or when an
    /// entity joins the device).
    pub fn apply_preferred_source(&self, device_id: &str) {
        let Some(d) = self.devices.get(device_id) else { return };
        for e in self.entities.entities_for_device(&d.id) {
            let hide = d.preferred_source.as_deref().is_some_and(|p| p != e.platform);
            if hide != (e.hidden_by.as_deref() == Some(HIDDEN_BY_SOURCE)) {
                self.entities.set_source_hidden(&e.entity_id, hide);
            }
        }
    }

    /// An integration is gone (uninstalled): take it off the devices it shared with others.
    /// (Devices only it provided are removed by whoever removes its entities.)
    pub fn forget_source(&self, platform: &str) {
        for d in self.devices.list() {
            let shared = d.platforms().iter().any(|p| p != platform);
            let mentions = d.identifiers.iter().any(|(dom, _)| dom == platform)
                || d.kept_apart.iter().any(|p| p == platform)
                || d.preferred_source.as_deref() == Some(platform);
            if !shared || !mentions {
                continue;
            }
            let _ = self.devices.edit(&d.id, |d| {
                unlearn(d, platform);
                d.learned_macs.retain(|l| l.platform != platform);
                d.identifiers.retain(|(dom, _)| dom != platform);
                d.joined.retain(|(p, _)| p != platform);
                d.kept_apart.retain(|p| p != platform);
                if d.preferred_source.as_deref() == Some(platform) {
                    d.preferred_source = None;
                }
                true
            });
            self.apply_preferred_source(&d.id);
        }
    }
}

fn set_record(d: &mut DeviceEntry, platform: &str, mac: &str, attached: bool) {
    d.learned_macs.retain(|l| l.platform != platform);
    d.learned_macs.push(LearnedMac { platform: platform.to_owned(), mac: mac.to_owned(), attached });
}

/// Mark `platform`'s learned MAC as not attached, and take it out of the connections unless
/// another integration's attached one is the same.
fn unlearn(d: &mut DeviceEntry, platform: &str) {
    let Some(l) = d.learned_macs.iter_mut().find(|l| l.platform == platform && l.attached) else { return };
    l.attached = false;
    let mac = l.mac.clone();
    if !d.learned_macs.iter().any(|l| l.attached && l.mac == mac) {
        d.connections.retain(|(k, v)| !(k == "mac" && *v == mac));
    }
}

#[cfg(test)]
mod tests;
