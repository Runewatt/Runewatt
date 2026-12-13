//! Account-scoped authorization, named system discovery and recoverable shared setup.
use super::*;
use std::collections::BTreeSet;
impl Cfg {
    fn binding(&self) -> String {
        let mut mac = Hmac::<Sha1>::new_from_slice(SIGNING_KEY.as_bytes()).expect("hmac key");
        mac.update(json!([self.email.trim().to_ascii_lowercase(), self.password]).to_string().as_bytes());
        mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
    }
}
impl Pool {
    pub(super) fn public_text(&self, text: &str, max: usize) -> String {
        let mut result = text.to_owned();
        for secret in [
            &self.cfg.password,
            &self.auth.id_token,
            &self.auth.refresh_token,
            &self.auth.session_id,
            API_KEY,
            SIGNING_KEY,
        ] {
            if !secret.is_empty() {
                result = result.replace(secret, "[redacted]");
            }
        }
        result.chars().filter(|c| !c.is_control()).take(max).collect()
    }
    fn status(&mut self, state: &str, detail: &str) -> Result<()> {
        self.status.set(state, json!({"error":detail,"config_choices":{"serial":self.choices}}))?;
        Ok(())
    }
    fn unavailable(&mut self) -> Result<()> {
        self.ready = false;
        self.online = false;
        for e in self.entities.values_mut() {
            e.unavailable()?;
        }
        Ok(())
    }
    fn auth_lost(&mut self) -> Result<()> {
        self.blocked = true;
        self.auth = Auth::default();
        self.choices.clear();
        storage::delete("auth").map_err(|_| Error::msg("Could not remove expired iAqualink authorization."))
    }
    fn send(&mut self, request: Request) -> Result<Response> {
        let r = request.timeout(Duration::from_secs(30)).send().map_err(|e| {
            if e.to_string().contains("denied") {
                self.blocked = true;
                Error::msg("Allow network:http in plugin permissions, then test the connection.")
            } else {
                Error::msg("Could not reach iAqualink. Monitoring will retry automatically.")
            }
        })?;
        if r.body.len() > 1_048_576 {
            bail!("iAqualink returned an oversized response");
        }
        Ok(r)
    }
    fn data(r: Response) -> Result<Value> {
        if r.status == 429 {
            bail!("iAqualink is rate limited. Wait before testing again.");
        }
        if !r.ok() {
            bail!("iAqualink returned an unsuccessful response. Monitoring will retry automatically.");
        }
        r.json().map_err(|_| Error::msg("iAqualink returned invalid data."))
    }
    fn accept(&mut self, r: Response, refresh: bool) -> Result<()> {
        let value = Self::data(r)?;
        let l: LoginResp = runewatt_plugin_sdk::serde_json::from_value(value)
            .map_err(|_| Error::msg("iAqualink returned invalid authorization data."))?;
        let user_id = match l.id {
            Value::String(s) => s,
            Value::Number(n) if n.is_u64() => n.to_string(),
            _ => bail!("iAqualink returned an invalid account identity."),
        };
        let valid = |s: &str, max| !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control);
        if !valid(&user_id, 128) || !valid(&l.session_id, 512) || !valid(&l.oauth.id_token, 16384) {
            bail!("iAqualink returned incomplete authorization data.");
        }
        if refresh && user_id != self.auth.user_id {
            self.auth_lost()?;
            bail!("The refreshed iAqualink account changed. Test connection to sign in again.");
        }
        let refresh_token = l
            .oauth
            .refresh_token
            .unwrap_or_else(|| if refresh { self.auth.refresh_token.clone() } else { String::new() });
        if refresh_token.len() > 16384 || refresh_token.chars().any(char::is_control) {
            bail!("iAqualink returned invalid authorization data.");
        }
        let auth = Auth {
            binding: self.cfg.binding(),
            session_id: l.session_id,
            user_id,
            id_token: l.oauth.id_token,
            refresh_token,
        };
        storage::set_json("auth", &auth).map_err(|_| Error::msg("Could not save iAqualink authorization."))?;
        self.auth = auth;
        Ok(())
    }
    fn login(&mut self) -> Result<()> {
        if self.cfg.email.trim().is_empty() || self.cfg.password.is_empty() {
            self.blocked = true;
            bail!("Enter your iAqualink account email and password in Settings, then save.");
        }
        let r = self.send(
            Request::post(LOGIN_URL)
                .header("user-agent", UA)
                .json(&json!({"api_key":API_KEY,"email":self.cfg.email.trim(),"password":self.cfg.password}))?,
        )?;
        if matches!(r.status, 400 | 401 | 403) {
            self.auth_lost()?;
            bail!("iAqualink rejected the account email/password. Correct Settings, then test connection.");
        }
        self.accept(r, false)
    }
    fn reauth(&mut self) -> Result<()> {
        if !self.auth.refresh_token.is_empty() {
            let r = self.send(
                Request::post(REFRESH_URL)
                    .header("user-agent", UA)
                    .json(&json!({"email":self.cfg.email.trim(),"refresh_token":self.auth.refresh_token}))?,
            )?;
            if r.ok() {
                return self.accept(r, true);
            }
            if !matches!(r.status, 401 | 403) {
                Self::data(r)?;
                unreachable!();
            }
        }
        self.login()
    }
    fn signature(user_id: &str, ts: &str) -> String {
        let mut mac = Hmac::<Sha1>::new_from_slice(SIGNING_KEY.as_bytes()).expect("hmac key");
        mac.update(format!("{user_id},{ts}").as_bytes());
        mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
    }
    fn systems(&mut self) -> Result<Vec<Value>> {
        if self.auth.id_token.is_empty() {
            self.login()?;
        }
        for attempt in 0..2 {
            let ts = (timers::now_ms() / 1000).to_string();
            let r = self.send(
                Request::get(DEVICES_URL)
                    .query("user_id", &self.auth.user_id)
                    .query("signature", Self::signature(&self.auth.user_id, &ts))
                    .query("timestamp", ts)
                    .header("user-agent", UA)
                    .header("api_key", API_KEY)
                    .bearer(&self.auth.id_token),
            )?;
            if matches!(r.status, 401 | 403) {
                if attempt == 0 {
                    self.reauth()?;
                    continue;
                }
                self.auth_lost()?;
                bail!("iAqualink rejected the refreshed account. Test connection to sign in again.");
            }
            let v = Self::data(r)?;
            let list = v.as_array().filter(|v| v.len() <= 100).ok_or("iAqualink returned an invalid system list.")?;
            let mut seen = BTreeSet::new();
            for s in list {
                let serial = s["serial_number"]
                    .as_str()
                    .filter(|v| !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
                    .ok_or("iAqualink returned an invalid system identifier.")?;
                if self.public_text(serial, 128) != serial || !seen.insert(serial) {
                    bail!("iAqualink returned ambiguous system identifiers.");
                }
                if s["device_type"]
                    .as_str()
                    .is_none_or(|v| v.is_empty() || v.len() > 64 || v.chars().any(char::is_control))
                {
                    bail!("iAqualink returned an invalid system type.");
                }
            }
            return Ok(list.clone());
        }
        unreachable!()
    }
    pub(super) fn session(&mut self, command: &str, extra: &[(&str, String)]) -> Result<Value> {
        for attempt in 0..2 {
            let mut req = Request::get(SESSION_URL)
                .query("actionID", "command")
                .query("command", command)
                .query("serial", &self.serial)
                .query("sessionID", &self.auth.session_id);
            for (k, v) in extra {
                req = req.query(k, v);
            }
            let r = self.send(req.header("user-agent", UA).header("api_key", API_KEY).bearer(&self.auth.id_token))?;
            if matches!(r.status, 401 | 403) {
                if attempt == 0 {
                    self.reauth()?;
                    continue;
                }
                self.auth_lost()?;
                bail!("iAqualink rejected system access. Test connection to sign in again.");
            }
            return Self::data(r);
        }
        unreachable!()
    }
    fn sync(&mut self) -> Result<()> {
        self.ready = false;
        let systems = self.systems()?;
        self.choices.clear();
        let mut bytes = 2; // JSON array brackets; reserve a separator for each choice.
        for s in systems.iter().filter(|s| s["device_type"] == "iaqua").take(64) {
            let serial = s["serial_number"].as_str().unwrap();
            let mut label =
                self.public_text(s["name"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or(serial), 160);
            if label.trim().is_empty() {
                label = serial.into();
            }
            let model = s["model"].as_str().filter(|v| !v.trim().is_empty()).unwrap_or("iaqua");
            let choice = json!({"value":serial,"label":label,"description":self.public_text(model,160)});
            bytes += choice.to_string().len() + 1;
            if bytes > 8192 {
                break;
            }
            self.choices.push(choice);
        }
        let supported: Vec<_> = systems.iter().filter(|s| s["device_type"] == "iaqua").collect();
        let selected = if let Some(want) = self.cfg.serial.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            match systems.iter().find(|s| s["serial_number"] == want) {
                Some(s) if s["device_type"] == "iaqua" => Some(s),
                Some(_) => {
                    self.unavailable()?;
                    return self.status("needs_setup","The selected system type is not supported. Choose an iAqua controller; eXO, i2d and robots use different protocols.");
                }
                None => {
                    self.unavailable()?;
                    return self.status("needs_setup","The saved system serial was not returned for this account. Choose a listed system or correct the serial, then save.");
                }
            }
        } else if supported.len() == 1 && (self.serial.is_empty() || supported[0]["serial_number"] == self.serial) {
            Some(supported[0])
        } else {
            None
        };
        let Some(sys) = selected else {
            self.unavailable()?;
            return self.status("needs_setup",if supported.is_empty(){"No supported iAqua controllers were returned. Check the account in the iAqualink app; eXO, i2d and robot models are not supported."}else{"Choose a named system in Settings (or enter its serial), then save. No system is selected automatically when there are several."});
        };
        let serial = sys["serial_number"].as_str().unwrap();
        if self.serial != serial {
            self.unavailable()?;
            self.entities.clear();
            self.home.clear();
            self.aux.clear();
            self.serial = serial.into();
        }
        self.name = self.public_text(sys["name"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or("Pool"), 160);
        self.dev =
            DeviceInfo::new(format!("iaqualink:{}", self.serial), &self.name).manufacturer("Jandy").model("iAqualink");
        self.refresh()?;
        let mut keep = vec![self.status.id.clone()];
        keep.extend(self.entities.values().map(|e| e.id.clone()));
        if self.online {
            runewatt_plugin_sdk::inventory::reconcile(&keep)?;
        }
        self.failures = 0;
        self.retry_at = 0;
        self.ready = self.online;
        self.status(
            if self.online { "connected" } else { "unavailable" },
            if self.online {
                "Connected to the selected iAqualink system. Selection changes require saving Settings."
            } else {
                "The selected iAqualink system reports offline. Monitoring will retry automatically."
            },
        )
    }
    fn failed(&mut self, e: &Error) -> Result<()> {
        self.unavailable()?;
        if !self.blocked {
            self.failures = self.failures.saturating_add(1);
            self.retry_at = timers::now_ms().saturating_add(30_000 * (1u64 << self.failures.min(6)));
        }
        self.status(if self.blocked { "needs_setup" } else { "unavailable" }, &e.to_string())
    }
    pub(super) fn poll(&mut self, explicit: bool) -> Result<()> {
        if !explicit && (self.blocked || timers::now_ms() < self.retry_at) {
            return Ok(());
        }
        if explicit {
            if timers::now_ms() < self.retry_at {
                bail!("iAqualink is backing off after an error. Wait before testing again.");
            }
            self.blocked = false;
        }
        match self.sync() {
            Ok(()) => Ok(()),
            Err(e) => {
                self.failed(&e)?;
                if explicit { Err(e) } else { Ok(()) }
            }
        }
    }
    pub(super) fn start(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        ServiceDef::new("iaqualink", "test_connection")
            .description(
                "Sign in, discover named systems and refresh the saved selection without sending control commands.",
            )
            .response(ResponseSupport::Optional)
            .register()?;
        let status = Entity::register(
            EntityDescription::new("sensor", "connection").name("iAqualink connection").diagnostic(),
            "needs_setup",
            json!({"error":"Enter account credentials in Settings, then save."}),
        )?;
        let auth =
            storage::get_json::<Auth>("auth").ok().flatten().filter(|a| a.binding == cfg.binding()).unwrap_or_default();
        if auth.id_token.is_empty() {
            storage::delete("auth")?;
        }
        timers::every("poll", Duration::from_secs(cfg.poll_seconds.clamp(15, 3600)))?;
        let mut me = Self {
            cfg,
            auth,
            serial: String::new(),
            name: String::new(),
            dev: DeviceInfo::new("iaqualink:unselected", "Pool"),
            home: BTreeMap::new(),
            aux: vec![],
            unit: "°F",
            entities: BTreeMap::new(),
            online: false,
            status,
            choices: vec![],
            retry_at: 0,
            failures: 0,
            blocked: false,
            ready: false,
            seen: BTreeSet::new(),
        };
        me.poll(false)?;
        Ok(me)
    }
    pub(super) fn configure(&mut self, config: Config) -> Result<()> {
        let cfg: Cfg = config.de()?;
        let credentials = cfg.binding() != self.cfg.binding();
        let selection = cfg.serial != self.cfg.serial;
        self.cfg = cfg;
        if credentials || selection {
            self.unavailable()?;
            self.serial.clear();
            self.entities.clear();
            self.home.clear();
            self.aux.clear();
            self.choices.clear();
            self.retry_at = 0;
            self.failures = 0;
        }
        if credentials {
            self.auth = Auth::default();
            storage::delete("auth")?;
            self.blocked = false;
        }
        timers::every("poll", Duration::from_secs(self.cfg.poll_seconds.clamp(15, 3600)))?;
        self.poll(false)
    }
    pub(super) fn service(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("iaqualink", "test_connection") {
            self.poll(true)?;
            return Ok(None);
        }
        if self.blocked || timers::now_ms() < self.retry_at {
            bail!("iAqualink is unavailable. Check setup and wait for monitoring to recover.");
        }
        // Refresh before a toggle: stale local state could otherwise toggle the opposite direction.
        if let Err(e) = self.sync() {
            self.failed(&e)?;
            return Err(e);
        }
        if !self.ready {
            bail!("Select an available iAqualink system in Settings before controlling it.");
        }
        if call.entity_ids.is_empty() {
            return Err(call.unsupported());
        }
        let keys: Vec<String> = call
            .entity_ids
            .iter()
            .map(|id| {
                self.key_for(id).ok_or_else(|| Error::msg("The target is not part of the selected iAqualink system."))
            })
            .collect::<Result<_>>()?;
        for (id, key) in call.entity_ids.iter().zip(&keys) {
            if !id.starts_with(&format!("{}.", call.domain)) {
                return Err(call.unsupported());
            }
            let heater = matches!(key.as_str(), "pool_heater" | "spa_heater");
            let reported = if key.starts_with("aux_") {
                self.aux.iter().find(|a| a.key == *key).map(|a| a.state.as_str())
            } else {
                self.h(key)
            };
            if !(matches!(reported, Some("0" | "1")) || heater && reported == Some("3")) {
                bail!("The target has no current usable iAqualink state.");
            }
            match call.service.as_str() {
                "turn_on" | "turn_off"
                    if matches!(call.domain.as_str(), "switch" | "light") || call.domain == "climate" && heater => {}
                "set_hvac_mode" if call.domain == "climate" && heater => {
                    if !matches!(call.str("hvac_mode"), Some("heat" | "off")) {
                        bail!("Unsupported iAqualink HVAC mode.");
                    }
                }
                "set_temperature" if call.domain == "climate" && heater => {
                    let t = call.f64("temperature").ok_or("Set temperature needs a number.")?;
                    let (min, max) = if self.unit == "°C" { (1.0, 40.0) } else { (34.0, 104.0) };
                    if !(min..=max).contains(&t) {
                        bail!("Temperature outside the supported range.");
                    }
                    if call.str("hvac_mode").is_some_and(|m| !matches!(m, "off" | "heat")) {
                        bail!("Unsupported iAqualink HVAC mode.");
                    }
                    let counterpart =
                        if key == "spa_heater" { self.h("pool_set_point") } else { self.h("spa_set_point") };
                    if (key == "spa_heater" || counterpart.is_some())
                        && counterpart.and_then(|v| v.parse::<f64>().ok()).is_none_or(|v| !(min..=max).contains(&v))
                    {
                        bail!("Wait for a valid companion heater set point before changing temperature.");
                    }
                }
                _ => return Err(call.unsupported()),
            }
        }
        let execute = |me: &mut Self| -> Result<()> {
            for key in &keys {
                match call.service.as_str() {
                    "turn_on" => me.switch_to(key, true)?,
                    "turn_off" => me.switch_to(key, false)?,
                    "set_hvac_mode" => me.switch_to(key, call.str("hvac_mode") == Some("heat"))?,
                    "set_temperature" => {
                        me.set_temperature(key, call.f64("temperature").unwrap())?;
                        if let Some(mode) = call.str("hvac_mode") {
                            me.switch_to(key, mode == "heat")?;
                        }
                    }
                    _ => unreachable!(),
                }
            }
            me.publish()
        };
        if let Err(e) = execute(self) {
            self.failed(&e)?;
            return Err(e);
        }
        Ok(None)
    }
}
