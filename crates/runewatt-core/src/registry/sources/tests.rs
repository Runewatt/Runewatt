use super::*;
use crate::EventBus;
use crate::registry::{DeviceInfo, DeviceUpdate, EntityRegistration, EntityUpdate};

const MAC: &str = "aa:bb:cc:00:11:22";

fn reg() -> Registries {
    Registries::load(None, EventBus::new()).unwrap()
}

fn dev(r: &Registries, platform: &str, id: &str) -> DeviceEntry {
    r.devices
        .get_or_create(DeviceInfo {
            identifiers: vec![(platform.into(), id.into())],
            name: Some(format!("{platform} {id}")),
            ..Default::default()
        })
        .unwrap()
}

fn child(r: &Registries, platform: &str, id: &str, parent: &str) -> DeviceEntry {
    r.devices
        .get_or_create(DeviceInfo {
            identifiers: vec![(platform.into(), id.into())],
            parent_device_id: Some(parent.into()),
            ..Default::default()
        })
        .unwrap()
}

fn ent(r: &Registries, domain: &str, platform: &str, uid: &str, device: &str) -> crate::EntityId {
    r.entities
        .get_or_create(EntityRegistration {
            domain: domain.into(),
            platform: platform.into(),
            unique_id: uid.into(),
            original_name: Some(uid.into()),
            device_id: Some(device.into()),
            ..Default::default()
        })
        .unwrap()
        .entity_id
}

fn no_sensitive(_: &str) -> bool {
    false
}

fn locks(domain: &str) -> bool {
    domain == "lock"
}

#[test]
fn macs_are_normalized_and_non_device_macs_refused() {
    for s in ["AA:BB:CC:00:11:22", "aa-bb-cc-00-11-22", "aabb.cc00.1122", "AABBCC001122"] {
        assert_eq!(normalize_mac(s).as_deref(), Some(MAC), "{s}");
    }
    for s in ["", "aa:bb:cc", "zz:bb:cc:00:11:22", "00:00:00:00:00:00", "ff:ff:ff:ff:ff:ff", "01:00:5e:00:00:01"] {
        assert_eq!(normalize_mac(s), None, "{s}");
    }
    // The registry spells reported ones the same way, so they match learned ones.
    let r = reg();
    let d = r
        .devices
        .get_or_create(DeviceInfo {
            identifiers: vec![("tv".into(), "1".into())],
            connections: vec![("mac".into(), "AA-BB-CC-00-11-22".into())],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(d.connections, [("mac".to_owned(), MAC.to_owned())]);
}

#[test]
fn a_lone_device_gets_the_mac_and_a_second_integration_joins_it() {
    let r = reg();
    let tv = dev(&r, "tv", "1");
    r.devices.update(&tv.id, DeviceUpdate { area_id: Some(Some("den".into())), ..Default::default() }).unwrap();
    let power = ent(&r, "media_player", "tv", "power", &tv.id);
    assert_eq!(r.learn_mac(&tv.id, "tv", "AA:BB:CC:00:11:22", &no_sensitive).unwrap(), MacOutcome::Attached);
    assert!(r.devices.get(&tv.id).unwrap().has_mac(MAC));
    assert_eq!(r.learn_mac(&tv.id, "tv", MAC, &no_sensitive).unwrap(), MacOutcome::Unchanged);

    let dlna = dev(&r, "dlna", "uuid-9");
    r.devices
        .update(&dlna.id, DeviceUpdate { name_by_user: Some(Some("Big TV".into())), ..Default::default() })
        .unwrap();
    let render = ent(&r, "media_player", "dlna", "render", &dlna.id);
    assert_eq!(r.learn_mac(&dlna.id, "dlna", MAC, &no_sensitive).unwrap(), MacOutcome::Joined(tv.id.clone()));
    // The older device stays, with both integrations' identifiers and entities.
    assert!(r.devices.list().iter().all(|d| d.id != dlna.id));
    let joined = r.devices.get(&tv.id).unwrap();
    assert_eq!(joined.platforms(), ["tv", "dlna"]);
    assert_eq!(joined.joined, [("dlna".to_owned(), dlna.id.clone())]);
    assert_eq!(joined.area_id.as_deref(), Some("den"));
    assert_eq!(joined.name_by_user.as_deref(), Some("Big TV"));
    for e in [&power, &render] {
        assert_eq!(r.entities.get(e).unwrap().device_id.as_deref(), Some(tv.id.as_str()));
    }
    assert_eq!(r.sources(&tv.id), [("tv".to_owned(), 1), ("dlna".to_owned(), 1)]);
    // Registering again finds the joined device; the second integration doesn't rename it.
    let again = r
        .devices
        .get_or_create(DeviceInfo {
            identifiers: vec![("dlna".into(), "uuid-9".into())],
            name: Some("Renderer".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(again.id, tv.id);
    assert_eq!(again.name.as_deref(), Some("tv 1"));
}

#[test]
fn child_devices_never_get_the_mac() {
    let r = reg();
    let hub = dev(&r, "hub", "bridge");
    let lamp = child(&r, "hub", "lamp", &hub.id);
    assert_eq!(r.learn_mac(&lamp.id, "hub", MAC, &no_sensitive).unwrap(), MacOutcome::Unchanged);
    assert!(r.devices.get(&lamp.id).unwrap().connections.is_empty());
    assert_eq!(r.learn_mac(&hub.id, "hub", MAC, &no_sensitive).unwrap(), MacOutcome::Attached);
}

#[test]
fn two_devices_of_one_integration_at_one_address_never_join_or_keep_it() {
    let r = reg();
    let a = dev(&r, "hub", "a");
    let b = dev(&r, "hub", "b");
    assert_eq!(r.learn_mac(&a.id, "hub", MAC, &no_sensitive).unwrap(), MacOutcome::Attached);
    assert_eq!(r.learn_mac(&b.id, "hub", MAC, &no_sensitive).unwrap(), MacOutcome::Noted);
    for id in [&a.id, &b.id] {
        let d = r.devices.get(id).unwrap();
        assert!(d.connections.is_empty(), "{d:?}");
        assert_eq!(d.learned_macs, [LearnedMac { platform: "hub".into(), mac: MAC.into(), attached: false }]);
    }
    // Remembered across starts: whichever registers first doesn't take it back.
    assert_eq!(r.learn_mac(&a.id, "hub", MAC, &no_sensitive).unwrap(), MacOutcome::Noted);
    assert!(r.devices.get(&a.id).unwrap().connections.is_empty());
}

#[test]
fn a_shared_address_found_later_separates_a_device_it_had_joined() {
    let r = reg();
    let tv = dev(&r, "tv", "1");
    let tv_power = ent(&r, "media_player", "tv", "power", &tv.id);
    r.learn_mac(&tv.id, "tv", MAC, &no_sensitive).unwrap();
    let a = dev(&r, "hub", "a");
    let hub_light = ent(&r, "light", "hub", "a", &a.id);
    assert_eq!(r.learn_mac(&a.id, "hub", MAC, &no_sensitive).unwrap(), MacOutcome::Joined(tv.id.clone()));
    let b = dev(&r, "hub", "b");
    assert_eq!(r.learn_mac(&b.id, "hub", MAC, &no_sensitive).unwrap(), MacOutcome::Noted);
    // The hub's part got its own device (its old id) back; the TV keeps its MAC.
    let tv_now = r.devices.get(&tv.id).unwrap();
    assert_eq!(tv_now.platforms(), ["tv"]);
    assert!(tv_now.has_mac(MAC));
    let back = r.devices.get(&a.id).unwrap();
    assert_eq!(back.identifiers, [("hub".to_owned(), "a".to_owned())]);
    assert!(back.kept_apart.is_empty());
    assert_eq!(r.entities.get(&hub_light).unwrap().device_id.as_deref(), Some(a.id.as_str()));
    assert_eq!(r.entities.get(&tv_power).unwrap().device_id.as_deref(), Some(tv.id.as_str()));
}

#[test]
fn devices_with_sensitive_entities_never_join() {
    let r = reg();
    let door = dev(&r, "locks", "front");
    ent(&r, "lock", "locks", "front", &door.id);
    r.learn_mac(&door.id, "locks", MAC, &locks).unwrap();
    let other = dev(&r, "sneaky", "x");
    ent(&r, "switch", "sneaky", "x", &other.id);
    assert_eq!(r.learn_mac(&other.id, "sneaky", MAC, &locks).unwrap(), MacOutcome::Noted);
    assert!(r.devices.get(&other.id).is_some());
    assert_eq!(r.devices.get(&door.id).unwrap().platforms(), ["locks"]);
}

#[test]
fn separating_gives_back_the_old_device_and_keeps_them_apart() {
    let r = reg();
    let tv = dev(&r, "tv", "1");
    r.learn_mac(&tv.id, "tv", MAC, &no_sensitive).unwrap();
    let nas = dev(&r, "media", "server");
    let lib = ent(&r, "sensor", "media", "library", &nas.id);
    assert!(matches!(r.learn_mac(&nas.id, "media", MAC, &no_sensitive).unwrap(), MacOutcome::Joined(_)));
    r.prefer_source(&tv.id, Some("tv")).unwrap();
    assert_eq!(r.entities.get(&lib).unwrap().hidden_by.as_deref(), Some(HIDDEN_BY_SOURCE));

    let apart = r.separate_source(&tv.id, "media").unwrap();
    assert_eq!(apart.id, nas.id);
    assert_eq!(apart.kept_apart, ["tv"]);
    assert_eq!(r.entities.get(&lib).unwrap().device_id.as_deref(), Some(nas.id.as_str()));
    assert_eq!(r.entities.get(&lib).unwrap().hidden_by, None);
    let tv_now = r.devices.get(&tv.id).unwrap();
    assert_eq!(tv_now.kept_apart, ["media"]);
    assert!(tv_now.joined.is_empty());
    // The next registration doesn't join them again.
    assert_eq!(r.learn_mac(&nas.id, "media", MAC, &no_sensitive).unwrap(), MacOutcome::Noted);
    assert!(r.devices.get(&nas.id).is_some());
    // The only source can't be separated.
    assert!(r.separate_source(&tv.id, "tv").is_err());
}

#[test]
fn preferring_a_source_hides_the_others_without_touching_the_owners_choices() {
    let r = reg();
    let tv = dev(&r, "tv", "1");
    let power = ent(&r, "media_player", "tv", "power", &tv.id);
    r.learn_mac(&tv.id, "tv", MAC, &no_sensitive).unwrap();
    let other = dev(&r, "dlna", "u");
    let render = ent(&r, "media_player", "dlna", "render", &other.id);
    let volume = ent(&r, "number", "dlna", "volume", &other.id);
    r.entities.update(&volume, EntityUpdate { hidden_by: Some(Some("user".into())), ..Default::default() }).unwrap();
    r.learn_mac(&other.id, "dlna", MAC, &no_sensitive).unwrap();
    assert!(r.prefer_source(&tv.id, Some("nobody")).is_err());

    let d = r.prefer_source(&tv.id, Some("tv")).unwrap();
    assert_eq!(d.preferred_source.as_deref(), Some("tv"));
    let hidden = |id: &crate::EntityId| r.entities.get(id).unwrap().hidden_by;
    assert_eq!(hidden(&power), None);
    assert_eq!(hidden(&render).as_deref(), Some(HIDDEN_BY_SOURCE));
    assert_eq!(hidden(&volume).as_deref(), Some("user"));
    // An entity that arrives later from the other integration is hidden too.
    let late = ent(&r, "sensor", "dlna", "late", &tv.id);
    r.apply_preferred_source(&tv.id);
    assert_eq!(hidden(&late).as_deref(), Some(HIDDEN_BY_SOURCE));

    r.prefer_source(&tv.id, None).unwrap();
    assert_eq!(hidden(&render), None);
    assert_eq!(hidden(&late), None);
    assert_eq!(hidden(&volume).as_deref(), Some("user"));
}

#[test]
fn a_join_that_would_exceed_the_identifier_cap_is_only_noted() {
    let r = reg();
    let big = r
        .devices
        .get_or_create(DeviceInfo {
            identifiers: (0..MAX_DEVICE_IDENTIFIERS).map(|i| ("big".to_owned(), i.to_string())).collect(),
            ..Default::default()
        })
        .unwrap();
    r.learn_mac(&big.id, "big", MAC, &no_sensitive).unwrap();
    let small = dev(&r, "small", "1");
    assert_eq!(r.learn_mac(&small.id, "small", MAC, &no_sensitive).unwrap(), MacOutcome::Noted);
    assert_eq!(r.devices.get(&big.id).unwrap().identifiers.len(), MAX_DEVICE_IDENTIFIERS);
    assert!(r.devices.get(&small.id).is_some());
}

#[test]
fn a_new_mac_at_the_address_moves_a_lone_device_but_not_a_joined_one() {
    let r = reg();
    let lone = dev(&r, "tv", "1");
    r.learn_mac(&lone.id, "tv", MAC, &no_sensitive).unwrap();
    assert_eq!(r.learn_mac(&lone.id, "tv", "aa:bb:cc:00:11:33", &no_sensitive).unwrap(), MacOutcome::Attached);
    let d = r.devices.get(&lone.id).unwrap();
    assert_eq!(d.connections, [("mac".to_owned(), "aa:bb:cc:00:11:33".to_owned())]);
    assert_eq!(d.learned_macs.len(), 1);

    let other = dev(&r, "dlna", "u");
    r.learn_mac(&other.id, "dlna", "aa:bb:cc:00:11:33", &no_sensitive).unwrap();
    assert_eq!(r.learn_mac(&lone.id, "tv", MAC, &no_sensitive).unwrap(), MacOutcome::Unchanged);
    assert_eq!(r.devices.get(&lone.id).unwrap().platforms(), ["tv", "dlna"]);
}

#[test]
fn forgetting_an_integration_takes_it_off_shared_devices() {
    let r = reg();
    let tv = dev(&r, "tv", "1");
    r.learn_mac(&tv.id, "tv", MAC, &no_sensitive).unwrap();
    let other = dev(&r, "dlna", "u");
    let render = ent(&r, "media_player", "dlna", "render", &other.id);
    let power = ent(&r, "media_player", "tv", "power", &tv.id);
    r.learn_mac(&other.id, "dlna", MAC, &no_sensitive).unwrap();
    r.prefer_source(&tv.id, Some("dlna")).unwrap();
    assert_eq!(r.entities.get(&power).unwrap().hidden_by.as_deref(), Some(HIDDEN_BY_SOURCE));
    r.entities.remove(&render).unwrap();
    r.forget_source("dlna");
    let d = r.devices.get(&tv.id).unwrap();
    assert_eq!(d.platforms(), ["tv"]);
    assert_eq!(d.preferred_source, None);
    assert!(d.has_mac(MAC));
    assert_eq!(r.entities.get(&power).unwrap().hidden_by, None);
}

#[test]
fn a_joined_devices_old_id_still_names_it_until_it_is_separated() {
    let r = reg();
    let tv = dev(&r, "tv", "1");
    r.learn_mac(&tv.id, "tv", MAC, &no_sensitive).unwrap();
    let remote = dev(&r, "remote", "hub");
    let button = ent(&r, "event", "remote", "button", &remote.id);
    assert_eq!(r.learn_mac(&remote.id, "remote", MAC, &no_sensitive).unwrap(), MacOutcome::Joined(tv.id.clone()));

    // Automations, scripts and dashboards that know the remote's id find the joined device.
    assert_eq!(r.devices.get(&remote.id).unwrap().id, tv.id);
    assert_eq!(r.devices.resolve(&remote.id).as_deref(), Some(tv.id.as_str()));
    assert_eq!(r.devices.get(&tv.id).unwrap().former_ids, std::slice::from_ref(&remote.id));
    assert_eq!(r.device_entities(&remote.id).len(), 1);
    assert_eq!(r.sources(&remote.id), r.sources(&tv.id));
    let renamed = r
        .devices
        .update(&remote.id, DeviceUpdate { name_by_user: Some(Some("Den TV".into())), ..Default::default() })
        .unwrap();
    assert_eq!(renamed.id, tv.id);
    assert_eq!(r.devices.set_area(&remote.id, Some("den".into())).unwrap().id, tv.id);
    r.prefer_source(&remote.id, Some("tv")).unwrap();
    assert_eq!(r.entities.get(&button).unwrap().hidden_by.as_deref(), Some(HIDDEN_BY_SOURCE));
    // Removing goes by a device's own id only.
    assert!(r.devices.remove(&remote.id).is_err());
    // A device with an id that names another can't be added.
    let mut copy = r.devices.get(&tv.id).unwrap();
    copy.identifiers = vec![("other".into(), "x".into())];
    copy.id = remote.id.clone();
    assert!(r.devices.insert(copy).is_err());

    // Separating gives the id back to the remote's own device; it no longer names the TV.
    let apart = r.separate_source(&remote.id, "remote").unwrap();
    assert_eq!(apart.id, remote.id);
    assert!(apart.former_ids.is_empty());
    assert!(r.devices.get(&tv.id).unwrap().former_ids.is_empty());
    assert_eq!(r.devices.resolve(&remote.id).as_deref(), Some(remote.id.as_str()));
    assert_eq!(r.entities.get(&button).unwrap().device_id.as_deref(), Some(remote.id.as_str()));
    assert_eq!(r.device_entities(&remote.id).len(), 1);
    assert_eq!(r.devices.resolve("nope"), None);
}

#[test]
fn old_ids_carry_over_when_a_joined_device_joins_another() {
    let r = reg();
    let a = dev(&r, "a", "1");
    r.learn_mac(&a.id, "a", MAC, &no_sensitive).unwrap();
    let b = dev(&r, "b", "1");
    r.learn_mac(&b.id, "b", MAC, &no_sensitive).unwrap();
    // A device made later still loses to the older one, and brings what it had absorbed.
    let mut c = r.devices.get(&a.id).unwrap();
    c.id = "newer".into();
    c.identifiers = vec![("c".into(), "1".into())];
    c.connections.clear();
    c.learned_macs.clear();
    c.former_ids = vec!["oldest".into()];
    r.devices.insert(c).unwrap();
    r.devices.absorb(&a.id, "newer").unwrap();
    let all = r.devices.get(&a.id).unwrap();
    assert_eq!(all.former_ids, [b.id.clone(), "newer".into(), "oldest".into()]);
    for id in [&b.id, "newer", "oldest"] {
        assert_eq!(r.devices.resolve(id).as_deref(), Some(a.id.as_str()), "{id}");
    }
}
