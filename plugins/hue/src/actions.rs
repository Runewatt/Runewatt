//! Discovered button and rotary actions; snapshots establish a baseline but never fire events.
use super::*;

const BUTTONS: &[&str] =
    &["initial_press", "repeat", "short_release", "long_press", "long_release", "double_short_release"];
pub struct Action {
    pub entity: Entity,
    pub attrs: Value,
    pub baseline: Option<i64>,
}
pub fn time(value: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?).ok().map(|t| t.timestamp_millis())
}
fn report(v: &Value) -> Option<&Value> {
    match v["type"].as_str()? {
        "button" => v.pointer("/button/button_report"),
        "relative_rotary" => v.pointer("/relative_rotary/rotary_report"),
        _ => None,
    }
    .filter(|v| !v.is_null())
}
pub fn supported(kind: &str) -> bool {
    matches!(kind, "button" | "relative_rotary")
}

pub fn definition(v: &Value) -> Result<(String, String, Vec<String>)> {
    if v["type"] == "button" {
        let control =
            v["metadata"]["control_id"].as_u64().filter(|n| *n <= 255).ok_or("Invalid Hue button control ID")?;
        let events = match v.pointer("/button/event_values").and_then(Value::as_array) {
            Some(events) => {
                events.iter().filter_map(Value::as_str).filter(|s| BUTTONS.contains(s)).map(String::from).collect()
            }
            None => BUTTONS.iter().map(|s| (*s).into()).collect(),
        };
        Ok((format!("Button {control}"), format!("button_{control}"), events))
    } else {
        Ok((
            "Dial".into(),
            "rotary".into(),
            vec![
                "start_clock_wise".into(),
                "repeat_clock_wise".into(),
                "start_counter_clock_wise".into(),
                "repeat_counter_clock_wise".into(),
            ],
        ))
    }
}

pub fn observation(patch: &Value) -> Option<(String, Option<i64>, Value)> {
    let modern = report(patch);
    if patch["type"] == "button" {
        let event = match modern {
            Some(r) => r.get("event"),
            None => patch.pointer("/button/last_event"),
        }?
        .as_str()?;
        if !BUTTONS.contains(&event) {
            return None;
        }
        let stamp = modern.and_then(|r| time(&r["updated"]));
        if modern.is_some() && stamp.is_none() {
            return None;
        }
        Some((event.into(), stamp, json!({})))
    } else if patch["type"] == "relative_rotary" {
        let event = modern.or_else(|| patch.pointer("/relative_rotary/last_event"))?;
        let action = event["action"].as_str().filter(|s| matches!(*s, "start" | "repeat"))?;
        let direction =
            event["rotation"]["direction"].as_str().filter(|s| matches!(*s, "clock_wise" | "counter_clock_wise"))?;
        let steps = event["rotation"]["steps"].as_u64().filter(|n| *n <= 32767)?;
        let duration = event["rotation"]["duration"].as_u64().filter(|n| *n <= 65534)?;
        let stamp = modern.and_then(|r| time(&r["updated"]));
        if modern.is_some() && stamp.is_none() {
            return None;
        }
        Some((format!("{action}_{direction}"), stamp, json!({"steps":steps,"duration":duration,"direction":direction})))
    } else {
        None
    }
}

impl Hue {
    pub fn apply_actions(&mut self, snapshot: &inventory::Snapshot, offline: bool) -> Result<()> {
        let mut live = BTreeSet::new();
        for id in &snapshot.actions {
            live.insert(id.clone());
            let raw = &snapshot.resources[id];
            let (name, subtype, types) = definition(raw)?;
            let description = snapshot.description(raw, &name);
            let definitions: Vec<_> =
                types.iter().map(|t| json!({"domain":"hue","type":t,"subtype":subtype})).collect();
            let mut attrs = self.actions.get(id).map(|a| a.attrs.clone()).unwrap_or(json!({}));
            attrs["device_triggers"] = json!(definitions);
            attrs["event_types"] = json!(types);
            attrs["subtype"] = json!(subtype);
            let fingerprint = json!([description, name, definitions]);
            let prior = self.actions.get(id);
            let baseline = prior.and_then(|a| a.baseline).max(self.watermarks.get(id).copied()).max(
                observation(raw)
                    .and_then(|(_, stamp, _)| stamp)
                    .filter(|t| *t <= timers::now_ms().saturating_add(30_000).min(i64::MAX as u64) as i64),
            );
            let unavailable = offline
                || self.stream.is_none()
                || !snapshot.owner_reachable(raw.pointer("/owner/rid").and_then(Value::as_str));
            let state = if unavailable {
                "unavailable"
            } else {
                prior.and_then(|a| a.entity.state()).filter(|s| *s != "unavailable").unwrap_or("unknown")
            }
            .to_owned();
            if self.descriptions.get(id) != Some(&fingerprint) || prior.is_none() {
                let entity = Entity::register(
                    EntityDescription::new("event", id)
                        .name(&name)
                        .device_class("button")
                        .device(&inventory::device(&description)),
                    &state,
                    attrs.clone(),
                )?;
                self.actions.insert(id.clone(), Action { entity, attrs, baseline });
                self.descriptions.insert(id.clone(), fingerprint);
            } else if let Some(a) = self.actions.get_mut(id) {
                a.entity.set(&state, attrs.clone())?;
                a.attrs = attrs;
                a.baseline = baseline;
            }
        }
        let removed: Vec<_> = self.actions.keys().filter(|id| !live.contains(*id)).cloned().collect();
        for id in removed {
            if let Some(a) = self.actions.remove(&id) {
                runewatt_plugin_sdk::entity::remove(&a.entity.id)?;
            }
            self.descriptions.remove(&id);
        }
        Ok(())
    }

    pub fn event_tick(&mut self) -> Result<()> {
        if self.status.state() != Some("connected") || timers::now_ms() < self.stream_retry_at {
            return Ok(());
        }
        let result: Result<()> = (|| {
            // Some bridges send no keepalive. Renew immediately; only failures back off.
            if self.stream.as_ref().is_some_and(stream::Stream::is_quiet) {
                self.stream = None;
            }
            if self.stream.is_none() {
                self.stream =
                    Some(stream::Stream::open(&self.host, self.key.as_deref().ok_or("Pair the Hue Bridge")?)?);
                self.stream_error = None;
                // Baseline after opening: cached reports cannot become button presses.
                self.refresh()?;
            }
            let messages = self.stream.as_mut().ok_or("Hue stream is unavailable")?.read()?;
            if !messages.is_empty() {
                self.receive_events(messages)?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.stream = None;
            self.stream_retry_at = timers::now_ms().saturating_add(30_000);
            self.stream_error = Some(self.safe_error(&e.to_string()));
            // Keep normal polling usable if push permission is declined or the stream fails.
            let _ = self.refresh();
        }
        Ok(())
    }

    fn receive_events(&mut self, messages: Vec<String>) -> Result<()> {
        let mut resources = self.resources.clone();
        let mut seen = self.seen.clone();
        let mut baselines: BTreeMap<_, _> = self.actions.iter().map(|(id, a)| (id.clone(), a.baseline)).collect();
        let mut pending = Vec::new();
        let mut structural = false;
        let opened = self.stream.as_ref().map(|s| s.opened / 1000 * 1000).unwrap_or(u64::MAX);
        let mut count = 0;
        for message in messages {
            let events: Vec<Value> = runewatt_plugin_sdk::serde_json::from_str(&message)?;
            for event in events {
                count += 1;
                if count > 128 {
                    bail!("Hue event batch exceeds 128 envelopes");
                }
                let eid = inventory::id(&event["id"])?;
                if seen.iter().any(|id| id == eid) {
                    continue;
                }
                let created = time(&event["creationtime"]).ok_or("Hue event has no valid timestamp")?;
                let kind = event["type"].as_str().ok_or("Hue event has no type")?;
                if !matches!(kind, "add" | "update" | "delete") {
                    bail!("Unknown Hue event type");
                }
                let data = event["data"].as_array().ok_or("Hue event has no resource list")?;
                for patch in data {
                    let id = inventory::id(&patch["id"])?;
                    let resource_type = inventory::id(&patch["type"])?;
                    match kind {
                        "delete" => {
                            resources.remove(id);
                            structural = true;
                        }
                        "add" => {
                            resources.insert(id.into(), patch.clone());
                            structural = true;
                        }
                        _ => {
                            let old =
                                resources.get_mut(id).ok_or("Hue updated an unknown resource; refreshing inventory")?;
                            if old["type"] != resource_type {
                                bail!("Hue changed a resource type");
                            }
                            merge(old, patch);
                            // Only live updates, never snapshots/add events, may fire an action.
                            if created >= opened.min(i64::MAX as u64) as i64
                                && created >= timers::now_ms().saturating_sub(30_000).min(i64::MAX as u64) as i64
                                && created <= timers::now_ms().saturating_add(30_000).min(i64::MAX as u64) as i64
                                && let Some((action, stamp, extra)) = observation(patch)
                                && stamp.is_none_or(|t| {
                                    t >= opened.min(i64::MAX as u64) as i64
                                        && t <= timers::now_ms().saturating_add(30_000).min(i64::MAX as u64) as i64
                                })
                                && stamp.is_none_or(|t| baselines.get(id).copied().flatten().is_none_or(|b| t > b))
                            {
                                if let Some(stamp) = stamp {
                                    baselines.insert(id.into(), Some(stamp));
                                }
                                pending.push((id.to_owned(), action, extra, created));
                            }
                        }
                    }
                }
                if resources.len() > 4096 {
                    bail!("Hue inventory exceeds 4096 entries");
                }
                seen.push_back(eid.into());
                if seen.len() > 256 {
                    seen.pop_front();
                }
            }
        }
        // Validate the complete merged result before changing any entity or firing anything.
        let snapshot = inventory::Snapshot::parse(resources.values().cloned().collect())?;
        self.apply_snapshot(&snapshot, false)?;
        for (id, baseline) in baselines {
            if let Some(action) = self.actions.get_mut(&id) {
                action.baseline = action.baseline.max(baseline);
            }
        }
        self.resources = resources;
        self.seen = seen;
        if structural {
            self.save_snapshot()?;
        }
        // Store before firing so restarting after an interrupted callback never replays it.
        if !pending.is_empty() {
            storage::set_json("seen-events", &self.seen)?;
            self.watermarks = self.actions.iter().filter_map(|(id, a)| a.baseline.map(|t| (id.clone(), t))).collect();
            storage::set_json("action-watermarks", &self.watermarks)?;
        }
        for (id, action, extra, created) in pending {
            let Some(a) = self.actions.get_mut(&id) else { continue };
            if a.entity.state() == Some("unavailable")
                || !a.attrs["event_types"].as_array().is_some_and(|ts| ts.iter().any(|t| t == &action))
            {
                continue;
            }
            let stamp =
                chrono::DateTime::from_timestamp_millis(created).ok_or("Invalid Hue event timestamp")?.to_rfc3339();
            a.attrs["event_type"] = json!(action);
            a.attrs["rotation"] = extra.clone();
            a.entity.set(&stamp, a.attrs.clone())?;
            let event = json!({"device_trigger":true,"domain":"hue","entity_id":a.entity.id,"type":action,"subtype":a.attrs["subtype"],"resource_id":id,"rotation":extra});
            runewatt_plugin_sdk::events::fire("hue_bridge_event", &event)?;
        }
        Ok(())
    }
}

fn merge(dst: &mut Value, patch: &Value) {
    match (dst, patch) {
        (Value::Object(dst), Value::Object(patch)) => {
            for (key, value) in patch {
                merge(dst.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
        (dst, patch) => *dst = patch.clone(),
    }
}
