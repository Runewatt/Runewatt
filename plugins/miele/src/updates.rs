//! Push recovery and reported cycle transitions. First/recovered snapshots are
//! baselines, never historical completions to replay.
use super::*;
use runewatt_plugin_sdk::http_stream::Response;
impl Monitor {
    pub(super) fn record_cycles(&mut self, ids: &BTreeSet<String>) -> Result<()> {
        self.cycles.retain(|id, _| self.inventory.contains_key(id));
        for id in ids {
            if !self.cfg.device_ids.is_empty() && !self.cfg.device_ids.contains(id) {
                self.cycles.remove(id);
                continue;
            }
            let raw = self.inventory[id]["state"]["status"]["value_raw"].as_i64();
            let previous = self.cycles.remove(id);
            if let Some(status) = raw.filter(|s| (1..=15).contains(s)) {
                // Pause does not cancel an already observed running cycle.
                // A paused initial snapshot alone does not infer a past run.
                self.cycles.insert(id.clone(), if status == 6 && previous == Some(5) { 5 } else { status });
                if previous == Some(5) && status == 7 {
                    events::fire(
                        "miele_cycle_completed",
                        &json!({"device_id":id,"entity_id":self.entities.get(&(id.clone(),"status")).map(|e| &e.id),"source":"Miele cloud","status_raw":7}),
                    )?;
                }
            }
        }
        Ok(())
    }
    fn stream_failed(&mut self) -> Result<()> {
        self.stream = None;
        self.unavailable()?;
        self.stream_failures = self.stream_failures.saturating_add(1);
        self.stream_retry = timers::now_ms()
            .saturating_add((5_000 * (1u64 << self.stream_failures.saturating_sub(1).min(6))).min(300_000));
        // A successful fallback poll is a new baseline after this gap.
        self.poll()
    }
    fn open_stream(&mut self) -> Result<()> {
        if self.tokens.as_ref().is_some_and(|t| timers::now_ms().saturating_add(30_000) >= t.expires) {
            self.refresh()?;
        }
        let Some(tokens) = &self.tokens else { return Ok(()) };
        let response = Response::open(
            "https://api.mcs3.miele.com/v1/devices/all/events?language=en",
            &[
                ("Authorization".into(), format!("Bearer {}", tokens.access)),
                ("Accept".into(), "text/event-stream".into()),
                ("Accept-Encoding".into(), "identity".into()),
                ("User-Agent".into(), "Runewatt-Miele/0.1".into()),
            ],
            Duration::from_secs(5),
        )
        .map_err(|_| Error::msg("Miele live updates could not connect; polling remains available."))?;
        let head = response.head();
        if head.status == 401 && !self.stream_refreshed {
            self.stream_refreshed = true;
            drop(response);
            self.refresh()?;
            bail!("Miele live authorization was refreshed.");
        }
        if matches!(head.status, 401 | 403) {
            self.auth_lost()?;
            bail!("Miele live authorization was rejected. Start sign-in again.");
        }
        if matches!(head.status, 429 | 503) {
            self.defer(&runewatt_plugin_sdk::http::Response {
                status: head.status,
                headers: head.headers,
                body: vec![],
            });
            self.unavailable()?;
            self.status("unavailable", "Miele live updates are busy or rate limited. Monitoring will retry.")?;
            bail!("Miele live updates are busy or rate limited.");
        }
        let content_type = head
            .headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.split(';').next().unwrap_or("").trim());
        ensure!(
            head.status == 200 && content_type.is_some_and(|v| v.eq_ignore_ascii_case("text/event-stream")),
            "Miele did not return live updates; polling remains available."
        );
        self.stream = Some(stream::Stream {
            response,
            parser: stream::Parser::default(),
            heartbeat: timers::now_ms(),
            first: BTreeSet::new(),
        });
        Ok(())
    }
    fn receive_stream(&mut self) -> Result<()> {
        for _ in 0..4 {
            let Some(stream) = self.stream.as_mut() else { return Ok(()) };
            ensure!(timers::now_ms().saturating_sub(stream.heartbeat) < 90_000, "Miele live heartbeat expired");
            let bytes = stream
                .response
                .read(8192, Duration::from_millis(1))
                .map_err(|_| Error::msg("Miele live updates disconnected"))?
                .ok_or("Miele live updates ended")?;
            if bytes.is_empty() {
                break;
            }
            let messages = stream.parser.feed(&bytes)?;
            for (kind, data) in messages {
                if matches!(kind.as_str(), "ping" | "PING" | "actions" | "ACTION") {
                    self.stream.as_mut().unwrap().heartbeat = timers::now_ms();
                    continue;
                }
                if !matches!(kind.as_str(), "devices" | "IDENT") {
                    continue;
                }
                let devices: BTreeMap<String, Value> = runewatt_plugin_sdk::serde_json::from_str(&data)
                    .map_err(|_| Error::msg("Miele sent invalid live device data"))?;
                ensure!(
                    devices.len() <= 100
                        && devices.iter().all(|(id, d)| !id.is_empty()
                            && id.len() <= 128
                            && d["ident"].is_object()
                            && d["state"].is_object()),
                    "Miele sent incomplete live device data"
                );
                let ids: BTreeSet<_> = devices.keys().cloned().collect();
                ensure!(
                    self.inventory.keys().chain(devices.keys()).collect::<BTreeSet<_>>().len() <= 100,
                    "Miele live inventory exceeds its limit"
                );
                for id in &ids {
                    if self.stream.as_mut().unwrap().first.insert(id.clone()) {
                        self.cycles.remove(id);
                        // A new stream's initial IDENT is not a live transition.
                        for ((device, _), entity) in &mut self.entities {
                            if device == id {
                                entity.unavailable()?;
                            }
                        }
                    }
                }
                // IDENT may contain only the changed appliance. Absent devices
                // are retained; authoritative polling reconciles removals.
                self.inventory.extend(devices);
                self.fresh_devices.extend(ids.iter().cloned());
                self.publish(true)?;
                self.record_cycles(&ids)?;
                storage::set_json("inventory", &self.inventory)?;
                self.stream.as_mut().unwrap().heartbeat = timers::now_ms();
                self.stream_failures = 0;
                self.stream_refreshed = false;
                if self.cfg.device_ids.iter().all(|id| self.inventory.contains_key(id)) {
                    self.status(
                        "connected",
                        "Receiving live Miele appliance reports. Polling remains available for recovery.",
                    )?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn stream_tick(&mut self) -> Result<()> {
        if self.tokens.is_none() || timers::now_ms() < self.retry_at {
            return Ok(());
        }
        if self.stream.is_some()
            && self.tokens.as_ref().is_some_and(|t| timers::now_ms().saturating_add(30_000) >= t.expires)
        {
            self.stream = None;
            self.unavailable()?;
            self.stream_retry = 0;
        }
        if self.stream.is_none() {
            if timers::now_ms() < self.stream_retry {
                return Ok(());
            }
            if self.open_stream().is_err() {
                // Unavailable/unsupported stream transport must never stop polling.
                self.stream_failures = self.stream_failures.saturating_add(1);
                self.stream_retry = timers::now_ms()
                    .saturating_add((5_000 * (1u64 << self.stream_failures.saturating_sub(1).min(6))).min(300_000));
                return Ok(());
            }
        }
        if self.receive_stream().is_err() {
            self.stream_failed()?;
        }
        Ok(())
    }
}
