//! Explicit MotionAware writes. Identity-bound choices are checked against a
//! fresh full inventory before sending one command; saves only change the draft.
use super::*;

#[derive(Clone, Default, Deserialize)]
pub struct Draft {
    #[serde(default)]
    motion_name: String,
    #[serde(default)]
    motion_group: String,
    #[serde(default)]
    motion_area: String,
    #[serde(default)]
    motion_participants: Vec<String>,
}

fn parts<'a>(value: &'a str, bridge: &str, count: usize) -> Result<Vec<&'a str>> {
    let fields: Vec<_> = value.split(':').collect();
    ensure!(
        fields.len() == count && fields[0] == bridge,
        "Choose the resource from this bridge's current MotionAware list."
    );
    for field in &fields {
        inventory::id(&json!(field))?;
    }
    Ok(fields)
}
fn label(resource: &Value) -> String {
    resource["name"]
        .as_str()
        .or_else(|| resource["metadata"]["name"].as_str())
        .unwrap_or("Hue resource")
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect()
}
fn resource<'a>(snapshot: &'a inventory::Snapshot, id: &str, kind: &str) -> Result<&'a Value> {
    snapshot
        .resources
        .get(id)
        .filter(|v| v["type"] == kind)
        .ok_or_else(|| Error::msg("The chosen Hue resource is missing or changed type. Refresh the choices."))
}
fn owner<'a>(snapshot: &'a inventory::Snapshot, candidate: &Value) -> Result<&'a Value> {
    ensure!(candidate["owner"]["rtype"] == "device", "The candidate has no device owner.");
    let id = inventory::id(&candidate["owner"]["rid"])?;
    let device = resource(snapshot, id, "device")?;
    ensure!(
        snapshot.resources.values().any(|r| r["type"] == "light" && r["owner"]["rid"] == id),
        "The candidate is not owned by a light device."
    );
    ensure!(snapshot.owner_reachable(Some(id)), "A selected MotionAware light is disconnected.");
    Ok(device)
}
fn member(snapshot: &inventory::Snapshot, group: &Value, device: &str) -> bool {
    group["children"].as_array().is_some_and(|children| {
        children.iter().any(|child| {
            (child["rtype"] == "device" && child["rid"] == device)
                || (child["rtype"] == "light"
                    && child["rid"]
                        .as_str()
                        .and_then(|id| snapshot.resources.get(id))
                        .is_some_and(|light| light["type"] == "light" && light["owner"]["rid"] == device))
        })
    })
}

pub fn choices(snapshot: &inventory::Snapshot) -> Value {
    let mut groups = Vec::new();
    let mut areas = Vec::new();
    let mut candidates = Vec::new();
    for (id, value) in &snapshot.resources {
        match value["type"].as_str().unwrap_or("") {
            kind @ ("room" | "zone") if groups.len() < 64 => {
                groups.push(
                    json!({"value":format!("{}:{id}:{kind}",snapshot.bridge),"label":label(value),"description":kind}),
                );
            }
            "motion_area_configuration" if areas.len() < 64 => {
                let kind = value["group"]["rtype"].as_str().unwrap_or("");
                if matches!(kind, "room" | "zone")
                    && let Ok(group) = inventory::id(&value["group"]["rid"])
                {
                    areas.push(json!({"value":format!("{}:{id}:{kind}:{group}",snapshot.bridge),"label":label(value),"description":motion_areas::health(value)}));
                }
            }
            "motion_area_candidate" if candidates.len() < 64 => {
                if let Ok(device) = owner(snapshot, value) {
                    candidates.push(json!({"value":format!("{}:{id}:{}",snapshot.bridge,device["id"].as_str().unwrap()),"label":label(device),"description":"MotionAware participant"}));
                }
            }
            _ => {}
        }
    }
    json!({"motion_group":groups,"motion_area":areas,"motion_participants":candidates})
}

fn has_reference(value: &Value, id: &str) -> bool {
    match value {
        Value::Object(fields) => value["rid"] == id || fields.values().any(|v| has_reference(v, id)),
        Value::Array(values) => values.iter().any(|v| has_reference(v, id)),
        _ => false,
    }
}

impl Hue {
    pub fn manage_motion(&mut self, action: &str) -> Result<Value> {
        ensure!(
            timers::now_ms() >= self.retry_at,
            "The Hue Bridge is recovering. Wait for the connection check before trying again."
        );
        self.refresh()?;
        let snapshot = inventory::Snapshot::parse(self.resources.values().cloned().collect())?;
        let draft = self.motion_draft.clone();
        let creating = action == "create_motion_area";
        let deleting = action == "delete_motion_area";
        let (target, group) = if creating {
            let selected = parts(&draft.motion_group, &snapshot.bridge, 3)?;
            ensure!(matches!(selected[2], "room" | "zone"), "Choose a room or zone.");
            (None, resource(&snapshot, selected[1], selected[2])?)
        } else {
            let selected = parts(&draft.motion_area, &snapshot.bridge, 4)?;
            let area = resource(&snapshot, selected[1], "motion_area_configuration")?;
            ensure!(
                area["group"]["rtype"] == selected[2] && area["group"]["rid"] == selected[3],
                "The area changed rooms or zones. Choose it again before editing or deleting it."
            );
            ensure!(matches!(selected[2], "room" | "zone"), "The area has no valid room or zone.");
            (Some(area), resource(&snapshot, selected[3], selected[2])?)
        };
        let mut body = json!({});
        if !deleting {
            if creating || !draft.motion_name.is_empty() {
                ensure!(
                    !draft.motion_name.trim().is_empty()
                        && draft.motion_name.chars().count() <= 32
                        && !draft.motion_name.chars().any(char::is_control),
                    "Use a motion area name of 1 to 32 characters."
                );
                body["name"] = json!(draft.motion_name);
            }
            if creating || !draft.motion_participants.is_empty() {
                ensure!(
                    (3..=4).contains(&draft.motion_participants.len()),
                    "Select three or four distinct MotionAware lights."
                );
                let mut devices = BTreeSet::new();
                let mut participants = Vec::new();
                for selected in &draft.motion_participants {
                    let selected = parts(selected, &snapshot.bridge, 3)?;
                    let candidate = resource(&snapshot, selected[1], "motion_area_candidate")?;
                    let device = owner(&snapshot, candidate)?;
                    ensure!(
                        device["id"] == selected[2],
                        "A MotionAware candidate changed owner. Choose the light again."
                    );
                    ensure!(devices.insert(selected[2]), "Each participant must be a different light device.");
                    ensure!(
                        member(&snapshot, group, selected[2]),
                        "All selected lights must belong to the chosen room or zone."
                    );
                    participants.push(json!({"resource":{"rid":selected[1],"rtype":"motion_area_candidate"}}));
                }
                body["participants"] = json!(participants);
            }
            ensure!(
                body.as_object().is_some_and(|o| !o.is_empty()),
                "Enter a new name or select replacement participants."
            );
        }
        let path = if let Some(target) = target {
            let id = inventory::id(&target["id"])?;
            if deleting {
                ensure!(
                    !snapshot
                        .resources
                        .values()
                        .any(|r| r["type"] == "behavior_instance" && has_reference(&r["configuration"], id)),
                    "Remove Hue automations that use this motion area before deleting it."
                );
            }
            format!("/clip/v2/resource/motion_area_configuration/{id}")
        } else {
            ensure!(
                snapshot.resources.values().filter(|r| r["type"] == "motion_area_configuration").count() < 4,
                "The bridge already has four MotionAware areas."
            );
            ensure!(
                !snapshot.resources.values().any(|r| r["type"] == "motion_area_configuration"
                    && r["name"] == body["name"]
                    && r["group"]["rid"] == group["id"]),
                "A motion area with this name already exists in that room or zone. Choose Update area instead."
            );
            body["group"] = json!({"rid":group["id"],"rtype":group["type"]});
            body["enabled"] = json!(true);
            "/clip/v2/resource/motion_area_configuration".into()
        };
        let method = if creating {
            "POST"
        } else if deleting {
            "DELETE"
        } else {
            "PUT"
        };
        let result = self.motion_write(method, &path, &body);
        // Commands are never retried. Reconcile even errors: a partial response
        // or disconnected reply may still have changed bridge state.
        self.stream = None;
        let refreshed = self.refresh();
        match result {
            Ok(id) => {
                ensure!(
                    !creating || !snapshot.resources.contains_key(&id),
                    "The bridge acknowledged an existing resource instead of a new motion area. Refresh its inventory before retrying."
                );
                if refreshed.is_err() {
                    bail!(
                        "The bridge acknowledged the area change, but its inventory could not be refreshed. Test the connection before another action."
                    );
                }
                let reported = self.resources.get(&id);
                ensure!(
                    if deleting {
                        reported.is_none()
                    } else {
                        reported.is_some_and(|r| r["type"] == "motion_area_configuration")
                    },
                    "The bridge acknowledged the change, but has not reported the expected area inventory yet. Test the connection before another action."
                );
                let mut attrs = refreshed.unwrap();
                attrs["error"] = json!(if deleting {
                    "Motion area deleted."
                } else {
                    "Motion area saved. Enable its convenience or security motion control to start calibration; leave the area empty during calibration."
                });
                self.status.set("connected", attrs)?;
                Ok(json!({"resource_id":id,"operation":action}))
            }
            Err(error) => {
                let message = self.safe_error(&error.to_string());
                let state = self.status.state().unwrap_or("unavailable").to_owned();
                let mut attrs = refreshed.unwrap_or(json!({}));
                attrs["error"] = json!(message);
                self.status.set(&state, attrs)?;
                Err(error)
            }
        }
    }
    fn motion_write(&self, method: &str, path: &str, body: &Value) -> Result<String> {
        let key = self.key.as_deref().ok_or("Pair the Hue Bridge first.")?;
        let mut request = Request::new(method, self.url(path)).header("hue-application-key", key);
        if method != "DELETE" {
            request = request.json(body)?;
        }
        let response = request.send_lan(Trust::TrustOnFirstUse).map_err(|_| {
            Error::msg("The area change could not be confirmed. Refresh the bridge inventory before retrying.")
        })?;
        self.check_status(response.status)?;
        let env: Envelope<Value> = response.json().map_err(|_| {
            Error::msg("The bridge returned an invalid area response. Refresh its inventory before retrying.")
        })?;
        ensure!(
            env.errors.is_empty(),
            "The bridge rejected all or part of the area change. Refresh its inventory before retrying."
        );
        let matches: Vec<_> = env.data.iter().filter(|v| v["rtype"] == "motion_area_configuration").collect();
        ensure!(matches.len() == 1, "The bridge did not acknowledge the motion area change.");
        let id = inventory::id(&matches[0]["rid"])?.to_owned();
        ensure!(
            method == "POST" || path.rsplit('/').next() == Some(&id),
            "The bridge acknowledged a different motion area."
        );
        Ok(id)
    }
}
