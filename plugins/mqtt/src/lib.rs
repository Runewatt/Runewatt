//! MQTT with Home Assistant-style discovery.
//!
//! Devices (or bridges like Zigbee2MQTT / Z-Wave JS UI) publish retained
//! `<prefix>/<component>/[<node>/]<object>/config` messages describing each
//! entity: which topics carry its state, which accept commands, and how to
//! read values (templates). This plugin keeps one broker connection, follows
//! those descriptions and turns them into Runewatt entities.

mod actions;
mod alarm;
mod attributes;
mod binary_cache;
mod climate;
mod cover;
mod devices;
mod discovery;
mod event;
mod event_cache;
mod event_devices;
mod fan;
mod groups;
mod humidifier;
mod images;
mod infrared;
mod light;
mod lock;
mod mower;
mod optimistic_cache;
mod proto;
mod readings;
mod sensor;
mod sensor_cache;
mod siren;
mod switch;
mod tag;
mod temporal;
mod tpl;
mod tracker;
mod triggers;
mod update;
mod vacuum;
mod value_control;
mod valve;
mod water_heater;

use proto::Packet;
use readings::Readings;
use runewatt_plugin_sdk::lan::{TcpConn, TlsExt, Trust, tls};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::services::{ResponseSupport, ServiceDef};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

const KEEPALIVE: u16 = 60;
const IO: Duration = Duration::from_secs(5);
const CONNECTION_ID: &str = "__runewatt_mqtt_connection";

/// Runewatt's built-in broker, reached in memory.
fn runewatt() -> String {
    "runewatt".into()
}

#[derive(Deserialize)]
struct Cfg {
    #[serde(default = "runewatt")]
    broker: String,
    #[serde(default)]
    tls: bool,
    ca_pem: Option<String>,
    username: Option<String>,
    password: Option<String>,
    #[serde(default = "prefix")]
    discovery_prefix: String,
    #[serde(default = "client")]
    client_id: String,
    #[serde(default)]
    trigger_topics: Vec<String>,
    #[serde(default = "status_topic")]
    status_topic: String,
    #[serde(default = "online")]
    birth_payload: String,
    #[serde(default = "offline")]
    will_payload: String,
    #[serde(default = "yes")]
    status_retain: bool,
}
fn status_topic() -> String {
    "homeassistant/status".into()
}
fn online() -> String {
    "online".into()
}
fn offline() -> String {
    "offline".into()
}
fn yes() -> bool {
    true
}
fn prefix() -> String {
    "homeassistant".into()
}
fn client() -> String {
    "runewatt".into()
}

struct CommandPlan {
    messages: Vec<(String, String)>,
    updates: BTreeMap<String, String>,
}

/// HA's discovery abbreviations (the ones this plugin reads).
const ABBREV: &[(&str, &str)] = &[
    ("img_t", "image_topic"),
    ("img_e", "image_encoding"),
    ("cont_type", "content_type"),
    ("url_t", "url_topic"),
    ("url_tpl", "url_template"),
    ("dsp_prc", "display_precision"),
    ("rel_s", "release_summary"),
    ("rel_u", "release_url"),
    ("tit", "title"),
    ("l_ver_t", "latest_version_topic"),
    ("l_ver_tpl", "latest_version_template"),
    ("pl_inst", "payload_install"),
    ("act_stat_t", "activity_state_topic"),
    ("act_val_tpl", "activity_value_template"),
    ("dock_cmd_t", "dock_command_topic"),
    ("dock_cmd_tpl", "dock_command_template"),
    ("pause_cmd_t", "pause_command_topic"),
    ("pause_mw_cmd_tpl", "pause_command_template"),
    ("stop_cmd_t", "stop_command_topic"),
    ("stop_cmd_tpl", "stop_command_template"),
    ("strt_mw_cmd_t", "start_mowing_command_topic"),
    ("strt_mw_cmd_tpl", "start_mowing_command_template"),
    ("pl_ret", "payload_return_to_base"),
    ("pl_strt", "payload_start"),
    ("pl_paus", "payload_pause"),
    ("pl_loc", "payload_locate"),
    ("pl_cln_sp", "payload_clean_spot"),
    ("cln_segmnts_cmd_tpl", "clean_segments_command_template"),
    ("cln_segmnts_cmd_t", "clean_segments_command_topic"),
    ("set_fan_spd_t", "set_fan_speed_topic"),
    ("send_cmd_t", "send_command_topic"),
    ("fanspd_lst", "fan_speed_list"),
    ("av_tones", "available_tones"),
    ("cmd_off_tpl", "command_off_template"),
    ("grp", "group"),
    ("cmd_on_tpl", "command_on_template"),
    ("b_tpl", "blue_template"),
    ("g_tpl", "green_template"),
    ("r_tpl", "red_template"),
    ("bri_tpl", "brightness_template"),
    ("clr_temp_tpl", "color_temp_template"),
    ("fx_tpl", "effect_template"),
    ("sup_dur", "support_duration"),
    ("sup_vol", "support_volume_set"),
    ("pos", "reports_position"),
    ("pl_rst_hum", "payload_reset_humidity"),
    ("pl_rst_mode", "payload_reset_mode"),
    ("pl_home", "payload_home"),
    ("pl_not_home", "payload_not_home"),
    ("src_type", "source_type"),
    ("cod_arm_req", "code_arm_required"),
    ("cod_dis_req", "code_disarm_required"),
    ("cod_trig_req", "code_trigger_required"),
    ("pl_arm_away", "payload_arm_away"),
    ("pl_arm_home", "payload_arm_home"),
    ("pl_arm_nite", "payload_arm_night"),
    ("pl_arm_vacation", "payload_arm_vacation"),
    ("pl_arm_custom_b", "payload_arm_custom_bypass"),
    ("pl_disarm", "payload_disarm"),
    ("pl_trig", "payload_trigger"),
    ("sup_feat", "supported_features"),
    ("evt_typ", "event_types"),
    ("cod_form", "code_format"),
    ("pl_rst", "payload_reset"),
    ("stat_jam", "state_jammed"),
    ("stat_locking", "state_locking"),
    ("stat_unlocking", "state_unlocking"),
    ("curr_hum_t", "current_humidity_topic"),
    ("curr_hum_tpl", "current_humidity_template"),
    ("fan_mode_cmd_tpl", "fan_mode_command_template"),
    ("fan_mode_cmd_t", "fan_mode_command_topic"),
    ("fan_mode_stat_tpl", "fan_mode_state_template"),
    ("fan_mode_stat_t", "fan_mode_state_topic"),
    ("hum_cmd_t", "target_humidity_command_topic"),
    ("hum_cmd_tpl", "target_humidity_command_template"),
    ("hum_stat_t", "target_humidity_state_topic"),
    ("hum_state_tpl", "target_humidity_state_template"),
    ("max_hum", "max_humidity"),
    ("min_hum", "min_humidity"),
    ("pow_cmd_t", "power_command_topic"),
    ("pow_cmd_tpl", "power_command_template"),
    ("swing_h_mode_cmd_tpl", "swing_horizontal_mode_command_template"),
    ("swing_h_mode_cmd_t", "swing_horizontal_mode_command_topic"),
    ("swing_h_mode_stat_tpl", "swing_horizontal_mode_state_template"),
    ("swing_h_mode_stat_t", "swing_horizontal_mode_state_topic"),
    ("swing_h_modes", "swing_horizontal_modes"),
    ("swing_mode_cmd_tpl", "swing_mode_command_template"),
    ("swing_mode_cmd_t", "swing_mode_command_topic"),
    ("swing_mode_stat_tpl", "swing_mode_state_template"),
    ("swing_mode_stat_t", "swing_mode_state_topic"),
    ("temp_hi_cmd_tpl", "temperature_high_command_template"),
    ("temp_hi_stat_tpl", "temperature_high_state_template"),
    ("temp_hi_stat_t", "temperature_high_state_topic"),
    ("temp_lo_cmd_tpl", "temperature_low_command_template"),
    ("temp_lo_stat_tpl", "temperature_low_state_template"),
    ("temp_lo_stat_t", "temperature_low_state_topic"),
    ("temp_unit", "temperature_unit"),
    ("clsd_tilt_pos", "closed_tilt_positions"),
    ("open_tilt_pos", "open_tilt_position"),
    ("pl_stop_tilt", "payload_stop_tilt"),
    ("stat_stopped", "state_stopped"),
    ("tilt_clsd_val", "tilt_closed_value"),
    ("tilt_cmd_t", "tilt_command_topic"),
    ("tilt_cmd_tpl", "tilt_command_template"),
    ("tilt_end_ang", "tilt_end_angle"),
    ("tilt_opnd_val", "tilt_opened_value"),
    ("tilt_opt", "tilt_optimistic"),
    ("tilt_status_t", "tilt_status_topic"),
    ("tilt_status_tpl", "tilt_status_template"),
    ("tilt_strt_ang", "tilt_start_angle"),
    ("dir_cmd_t", "direction_command_topic"),
    ("dir_cmd_tpl", "direction_command_template"),
    ("dir_stat_t", "direction_state_topic"),
    ("dir_val_tpl", "direction_value_template"),
    ("osc_cmd_t", "oscillation_command_topic"),
    ("osc_cmd_tpl", "oscillation_command_template"),
    ("osc_stat_t", "oscillation_state_topic"),
    ("osc_val_tpl", "oscillation_value_template"),
    ("pl_osc_on", "payload_oscillation_on"),
    ("pl_osc_off", "payload_oscillation_off"),
    ("pr_mode_cmd_t", "preset_mode_command_topic"),
    ("pr_mode_cmd_tpl", "preset_mode_command_template"),
    ("pr_mode_stat_t", "preset_mode_state_topic"),
    ("pr_mode_val_tpl", "preset_mode_value_template"),
    ("pr_modes", "preset_modes"),
    ("pl_rst_pct", "payload_reset_percentage"),
    ("pl_rst_pr_mode", "payload_reset_preset_mode"),
    ("clr_mode_stat_t", "color_mode_state_topic"),
    ("clr_mode_val_tpl", "color_mode_value_template"),
    ("clr_temp_k", "color_temp_kelvin"),
    ("fx_cmd_t", "effect_command_topic"),
    ("fx_cmd_tpl", "effect_command_template"),
    ("fx_stat_t", "effect_state_topic"),
    ("fx_val_tpl", "effect_value_template"),
    ("fx_list", "effect_list"),
    ("whit_cmd_t", "white_command_topic"),
    ("whit_scl", "white_scale"),
    ("rgb_cmd_t", "rgb_command_topic"),
    ("rgb_cmd_tpl", "rgb_command_template"),
    ("rgb_stat_t", "rgb_state_topic"),
    ("rgb_val_tpl", "rgb_value_template"),
    ("rgbw_cmd_t", "rgbw_command_topic"),
    ("rgbw_cmd_tpl", "rgbw_command_template"),
    ("rgbw_stat_t", "rgbw_state_topic"),
    ("rgbw_val_tpl", "rgbw_value_template"),
    ("rgbww_cmd_t", "rgbww_command_topic"),
    ("rgbww_cmd_tpl", "rgbww_command_template"),
    ("rgbww_stat_t", "rgbww_state_topic"),
    ("rgbww_val_tpl", "rgbww_value_template"),
    ("hs_cmd_t", "hs_command_topic"),
    ("hs_cmd_tpl", "hs_command_template"),
    ("hs_stat_t", "hs_state_topic"),
    ("hs_val_tpl", "hs_value_template"),
    ("xy_cmd_t", "xy_command_topic"),
    ("xy_cmd_tpl", "xy_command_template"),
    ("xy_stat_t", "xy_state_topic"),
    ("xy_val_tpl", "xy_value_template"),
    ("atype", "automation_type"),
    ("pl", "payload"),
    ("stype", "subtype"),
    ("act_t", "action_topic"),
    ("act_tpl", "action_template"),
    ("avty", "availability"),
    ("avty_mode", "availability_mode"),
    ("avty_t", "availability_topic"),
    ("avty_tpl", "availability_template"),
    ("bri_cmd_t", "brightness_command_topic"),
    ("bri_cmd_tpl", "brightness_command_template"),
    ("bri_scl", "brightness_scale"),
    ("bri_stat_t", "brightness_state_topic"),
    ("bri_val_tpl", "brightness_value_template"),
    ("clr_temp_cmd_t", "color_temp_command_topic"),
    ("clr_temp_cmd_tpl", "color_temp_command_template"),
    ("clr_temp_stat_t", "color_temp_state_topic"),
    ("clr_temp_val_tpl", "color_temp_value_template"),
    ("cmd_t", "command_topic"),
    ("cmd_tpl", "command_template"),
    ("cmps", "components"),
    ("cdevs", "child_devices"),
    ("curr_temp_t", "current_temperature_topic"),
    ("curr_temp_tpl", "current_temperature_template"),
    ("dev", "device"),
    ("dev_cla", "device_class"),
    ("ent_cat", "entity_category"),
    ("exp_aft", "expire_after"),
    ("ic", "icon"),
    ("json_attr_t", "json_attributes_topic"),
    ("json_attr_tpl", "json_attributes_template"),
    ("max_temp", "max_temp"),
    ("min_temp", "min_temp"),
    ("mode_cmd_t", "mode_command_topic"),
    ("mode_cmd_tpl", "mode_command_template"),
    ("mode_stat_t", "mode_state_topic"),
    ("mode_stat_tpl", "mode_state_template"),
    ("obj_id", "object_id"),
    ("off_dly", "off_delay"),
    ("on_cmd_type", "on_command_type"),
    ("opt", "optimistic"),
    ("o", "origin"),
    ("p", "platform"),
    ("migr_discvry", "migrate_discovery"),
    ("ops", "options"),
    ("ptrn", "pattern"),
    ("pct_cmd_t", "percentage_command_topic"),
    ("pct_cmd_tpl", "percentage_command_template"),
    ("pct_stat_t", "percentage_state_topic"),
    ("pct_val_tpl", "percentage_value_template"),
    ("pl_avail", "payload_available"),
    ("pl_cls", "payload_close"),
    ("pl_lock", "payload_lock"),
    ("pl_not_avail", "payload_not_available"),
    ("pl_off", "payload_off"),
    ("pl_on", "payload_on"),
    ("pl_open", "payload_open"),
    ("pl_prs", "payload_press"),
    ("pl_stop", "payload_stop"),
    ("pl_unlk", "payload_unlock"),
    ("pos_clsd", "position_closed"),
    ("pos_open", "position_open"),
    ("pos_t", "position_topic"),
    ("pos_tpl", "position_template"),
    ("ret", "retain"),
    ("frc_upd", "force_update"),
    ("set_pos_t", "set_position_topic"),
    ("set_pos_tpl", "set_position_template"),
    ("spd_rng_max", "speed_range_max"),
    ("spd_rng_min", "speed_range_min"),
    ("lrst_val_tpl", "last_reset_value_template"),
    ("sug_dsp_prc", "suggested_display_precision"),
    ("stat_cla", "state_class"),
    ("stat_clsd", "state_closed"),
    ("stat_closing", "state_closing"),
    ("stat_locked", "state_locked"),
    ("stat_off", "state_off"),
    ("stat_on", "state_on"),
    ("stat_open", "state_open"),
    ("stat_opening", "state_opening"),
    ("stat_t", "state_topic"),
    ("stat_tpl", "state_template"),
    ("stat_unlocked", "state_unlocked"),
    ("stat_val_tpl", "state_value_template"),
    ("sup_clrm", "supported_color_modes"),
    ("t", "topic"),
    ("temp_cmd_t", "temperature_command_topic"),
    ("temp_cmd_tpl", "temperature_command_template"),
    ("temp_hi_cmd_t", "temperature_high_command_topic"),
    ("temp_lo_cmd_t", "temperature_low_command_topic"),
    ("temp_stat_t", "temperature_state_topic"),
    ("temp_stat_tpl", "temperature_state_template"),
    ("temp_step", "temp_step"),
    ("uniq_id", "unique_id"),
    ("tz", "timezone"),
    ("unit_of_meas", "unit_of_measurement"),
    ("val_tpl", "value_template"),
];
const DEV_ABBREV: &[(&str, &str)] = &[
    ("cns", "connections"),
    ("ids", "identifiers"),
    ("mf", "manufacturer"),
    ("mdl", "model"),
    ("mdl_id", "model_id"),
    ("sw", "sw_version"),
    ("hw", "hw_version"),
    ("sn", "serial_number"),
    ("sa", "suggested_area"),
    ("via_dev", "via_device"),
];

fn expand(v: &Value, table: &[(&str, &str)]) -> Value {
    match v {
        Value::Object(m) => {
            let mut out = runewatt_plugin_sdk::serde_json::Map::new();
            for (k, val) in m {
                let key = table.iter().find(|(a, _)| a == k).map(|(_, b)| b.to_string()).unwrap_or_else(|| k.clone());
                let val = match key.as_str() {
                    "device" => expand(val, DEV_ABBREV),
                    "availability" => {
                        Value::Array(val.as_array().into_iter().flatten().map(|x| expand(x, ABBREV)).collect())
                    }
                    _ => val.clone(),
                };
                out.insert(key, val);
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Expand abbreviations and the `~` base-topic shorthand.
fn normalize(raw: &Value) -> Value {
    let mut v = expand(raw, ABBREV);
    let base = v.get("~").and_then(Value::as_str).map(String::from);
    if let (Some(base), Some(m)) = (base, v.as_object_mut()) {
        let fix = |s: &str| {
            if let Some(r) = s.strip_prefix('~') {
                format!("{base}{r}")
            } else if let Some(r) = s.strip_suffix('~') {
                format!("{r}{base}")
            } else {
                s.to_string()
            }
        };
        for (k, val) in m.iter_mut() {
            if k.ends_with("topic")
                && let Some(s) = val.as_str()
            {
                *val = Value::String(fix(s));
            }
            if k == "availability" {
                for a in val.as_array_mut().into_iter().flatten() {
                    if let Some(s) = a.get("topic").and_then(Value::as_str) {
                        a["topic"] = Value::String(fix(s));
                    }
                }
            }
        }
    }
    v
}

fn s<'a>(c: &'a Value, k: &str) -> Option<&'a str> {
    c.get(k).and_then(Value::as_str)
}
/// Payload settings can be strings, numbers or booleans in discovery JSON.
fn p(c: &Value, k: &str, default: &str) -> String {
    c.get(k).map(tpl::text).unwrap_or_else(|| default.to_string())
}

struct Ent {
    group: Option<Value>,
    picture: Option<images::Picture>,
    image_error: Option<&'static str>,
    component: String,
    cfg: Value,
    entity: Entity,
    /// role -> last raw value
    values: Readings,
    /// availability topic -> online?
    avail: BTreeMap<String, bool>,
    last_avail: Option<bool>,
    warned: bool,
    attributes: Value,
    warned_attributes: bool,
    expires_at: Option<u64>,
    off_at: Option<u64>,
    received_at: Option<u64>,
    template_issues: Value,
    event_storage_error: Option<&'static str>,
}

impl Ent {
    fn role_value(&self, role: &str) -> Option<&str> {
        self.values.get(role).map(String::as_str)
    }

    fn expire_after(&self) -> Option<u64> {
        matches!(self.component.as_str(), "sensor" | "binary_sensor")
            .then(|| self.cfg["expire_after"].as_u64())
            .flatten()
            .filter(|s| *s > 0)
    }

    fn persist_update(&mut self, broker: &Cfg, uid: &str) {
        match update::save(broker, uid, &self.cfg, &self.values) {
            Ok(()) => self.event_storage_error = None,
            Err(error) => {
                if self.event_storage_error.is_none() {
                    warn!("cannot persist update preference {uid}: {error}");
                }
                self.event_storage_error =
                    Some("Update preference persistence failed; skip may be lost after restart.");
            }
        }
    }
    fn persist_mower(&mut self, broker: &Cfg, uid: &str) {
        match mower::save(broker, uid, &self.cfg, &self.values) {
            Ok(()) => self.event_storage_error = None,
            Err(error) => {
                if self.event_storage_error.is_none() {
                    warn!("cannot persist mower activity {uid}: {error}");
                }
                self.event_storage_error = Some("Mower activity persistence failed; restart history may be lost.");
            }
        }
    }
    fn persist_control(&mut self, broker: &Cfg, uid: &str) {
        if !optimistic_cache::enabled(&self.component, &self.cfg) {
            return;
        }
        match optimistic_cache::save(broker, uid, &self.component, &self.cfg, &self.values) {
            Ok(()) => self.event_storage_error = None,
            Err(error) => {
                if self.event_storage_error.is_none() {
                    warn!("cannot persist MQTT control {uid}: {error}");
                }
                self.event_storage_error = Some("Control state persistence failed; restart recovery may be lost.");
            }
        }
    }
    fn persist_reading(&mut self, broker: &Cfg, uid: &str) {
        let result = if binary_cache::enabled(&self.component, &self.cfg) {
            let Some(at) = self.received_at else { return };
            binary_cache::save(broker, uid, &self.cfg, &self.values, at)
        } else if sensor_cache::enabled(&self.component, &self.cfg)
            && self.expires_at.is_some()
            && self.values.contains_key("state")
        {
            sensor_cache::save(broker, uid, &self.cfg, &self.values, self.expires_at)
        } else {
            return;
        };
        match result {
            Ok(()) => self.event_storage_error = None,
            Err(error) => {
                if self.event_storage_error.is_none() {
                    warn!("cannot persist sensor {uid}: {error}");
                }
                self.event_storage_error = Some("Reading persistence failed; restart recovery may be lost.");
            }
        }
    }
    fn clear_readings(&mut self) {
        let cached =
            sensor_cache::enabled(&self.component, &self.cfg) || binary_cache::enabled(&self.component, &self.cfg);
        if !cached
            && self.component != "event"
            && self.component != "update"
            && !actions::owns(&self.component)
            && !(self.component == "lawn_mower" && mower::optimistic(&self.cfg))
            && !optimistic_cache::enabled(&self.component, &self.cfg)
        {
            self.values.clear();
        }
        if self.component == "light" {
            light::cache::retain(&self.cfg, &mut self.values);
        } else if self.component == "fan" {
            fan::cache::retain(&self.cfg, &mut self.values);
        } else if self.component == "cover" {
            cover::cache::retain(&self.cfg, &mut self.values);
        } else if self.component == "climate" {
            climate::cache::retain(&self.cfg, &mut self.values);
        } else if self.component == "water_heater" {
            water_heater::cache::retain(&self.cfg, &mut self.values);
        } else if self.component == "humidifier" {
            humidifier::cache::retain(&self.cfg, &mut self.values);
        } else if self.component == "valve" {
            valve::cache::retain(&self.cfg, &mut self.values);
        } else if self.component == "siren" {
            siren::cache::retain(&self.cfg, &mut self.values);
        }
        self.attributes = json!({});
        if !cached {
            self.expires_at = None;
            self.off_at = None;
            self.received_at = None;
        }
    }

    fn state_received(&mut self, value: &str, now: u64) -> bool {
        if self.component == "binary_sensor" {
            let on = p(&self.cfg, "payload_on", "ON");
            if value != on && value != p(&self.cfg, "payload_off", "OFF") && value != "None" {
                return false;
            }
            self.received_at = Some(now);
            self.off_at =
                (value == on).then(|| self.cfg["off_delay"].as_u64()).flatten().map(|s| now.saturating_add(s * 1000));
        }
        self.expires_at = self.expire_after().map(|s| now.saturating_add(s * 1000));
        true
    }

    fn settle_timers(&mut self, now: u64) -> bool {
        let off = self.off_at.is_some_and(|t| now >= t);
        let expired = self.expires_at.is_some_and(|t| now >= t);
        if off {
            self.off_at = None;
            self.values.insert("state".into(), p(&self.cfg, "payload_off", "OFF"));
        }
        if expired {
            self.expires_at = None;
        }
        off || expired
    }

    fn advance(&mut self, now: u64) -> Result<()> {
        if self.settle_timers(now) {
            self.render()?;
        }
        Ok(())
    }

    fn render(&mut self) -> Result<()> {
        self.render_report(false)
    }

    fn available(&self) -> bool {
        self.avail.is_empty()
            || match s(&self.cfg, "availability_mode").unwrap_or("latest") {
                "all" => self.avail.values().all(|v| *v),
                "any" => self.avail.values().any(|v| *v),
                _ => self.last_avail.unwrap_or(false),
            }
    }

    fn render_report(&mut self, report: bool) -> Result<()> {
        // Reports/availability may arrive before the timer tick after reconnect.
        self.settle_timers(timers::now_ms());
        if !self.available() || (self.expire_after().is_some() && self.expires_at.is_none_or(|t| timers::now_ms() >= t))
        {
            let mut attrs = if self.component == "event" {
                attributes::merge(&self.attributes, event::render(&self.cfg, &self.values).1)
            } else if self.component == "tag" {
                attributes::merge(&self.attributes, tag::render(&self.values).1)
            } else {
                json!({})
            };
            self.add_template_issues(&mut attrs);
            self.entity.set("unavailable", attrs)?;
            return Ok(());
        }
        let c = &self.cfg;
        let st = self.role_value("state");
        let (state, attrs): (String, Value) = match self.component.as_str() {
            "sensor" => sensor::render(c, &self.values),
            "event" => event::render(c, &self.values),
            "device_tracker" => tracker::render(c, &self.values),
            "number" | "select" | "text" => value_control::render(&self.component, c, &self.values),
            "binary_sensor" => binary_cache::render(c, &self.values),
            "switch" => switch::render(c, &self.values),
            "fan" => fan::render(c, &self.values),
            "humidifier" => humidifier::render(c, &self.values),
            "water_heater" => water_heater::render(c, &self.values),
            "siren" => siren::render(c, &self.values),
            "lawn_mower" => mower::render(c, &self.values),
            "update" => update::render(c, &self.values),
            "infrared" => infrared::render(c, &self.values),
            "image" => images::render(self.picture.as_ref()),
            "camera" => images::camera_render(self.picture.as_ref()),
            "tag" => tag::render(&self.values),
            "scene" | "notify" => actions::render(&self.values),
            "date" | "time" | "datetime" => temporal::render(c, &self.values),
            "vacuum" => vacuum::render(c, &self.values),
            "light" => light::render(c, &self.values),
            "cover" => cover::render(c, &self.values),
            "valve" => valve::render(c, &self.values),
            "lock" => lock::render(c, &self.values),
            "alarm_control_panel" => alarm::render(c, &self.values),
            "climate" => climate::render(c, &self.values),
            "button" => (st.unwrap_or("unknown").into(), json!({})),
            _ => return Ok(()),
        };
        let mut attrs = attributes::merge(&self.attributes, attrs);
        // Camera metadata cannot claim access tokens or unsupported camera controls.
        // Other platforms retain their existing JSON-attribute contract.
        if self.component == "camera" {
            for key in ["access_token", "brand", "model_name", "motion_detection"] {
                attrs.as_object_mut().unwrap().remove(key);
            }
        }
        if matches!(self.component.as_str(), "image" | "camera") {
            attrs["image_error"] = json!(self.image_error);
        }
        self.add_template_issues(&mut attrs);
        if report && (self.component == "device_tracker" || (self.component == "sensor" && sensor::force_update(c))) {
            self.entity.report(&state, attrs)?;
        } else {
            self.entity.set(&state, attrs)?;
        }
        Ok(())
    }

    fn add_template_issues(&self, attrs: &mut Value) {
        if let Some(group) = self.group.as_ref().and_then(Value::as_object) {
            attrs.as_object_mut().unwrap().extend(group.clone());
        }
        if let Some(error) = self.event_storage_error {
            attrs["mqtt_restore_error"] = json!(error);
        }
        if self.template_issues.as_object().is_some_and(|m| !m.is_empty()) {
            attrs["mqtt_template_errors"] = self.template_issues.clone();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PublishStage {
    Ack,
    Rec,
    Comp,
}

struct Conn {
    conn: TcpConn,
    buf: Vec<u8>,
    next_id: u16,
    pending: BTreeMap<u16, (Vec<u8>, u64)>,
    incoming_qos2: BTreeSet<u16>,
    outgoing: Option<(u16, PublishStage)>,
    birth_sent: bool,
    ping_since: Option<u64>,
}

impl Conn {
    fn packet_id(&mut self) -> Result<u16> {
        for _ in 0..u16::MAX {
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1).max(1);
            if !self.pending.contains_key(&id) && self.outgoing.is_none_or(|(active, _)| active != id) {
                return Ok(id);
            }
        }
        bail!("too many pending MQTT packets")
    }
}

fn qos(config: &Value) -> Result<u8> {
    match config.get("qos") {
        None => Ok(0),
        Some(value) => value
            .as_u64()
            .filter(|q| *q <= 2)
            .map(|q| q as u8)
            .ok_or_else(|| Error::invalid("MQTT QoS must be 0, 1 or 2")),
    }
}

struct Mqtt {
    cfg: Cfg,
    status: Entity,
    auth_failed: bool,
    conn: Option<Conn>,
    ents: BTreeMap<String, Ent>,
    next_entity_instance: u64,
    /// config topic -> unique id (so an empty retained config removes it)
    config_topics: BTreeMap<String, String>,
    /// Device discovery topic -> internal component keys (not MQTT subscription topics).
    envelopes: BTreeMap<String, BTreeSet<String>>,
    automation_topics: BTreeMap<String, BTreeMap<String, u8>>,
    /// state topic -> [(unique id, role, template key)]
    routes: BTreeMap<String, Vec<(String, String, Option<String>)>>,
    device_triggers: BTreeMap<String, Value>,
    trigger_devices: BTreeMap<String, event_devices::TriggerDevice>,
    warned_triggers: BTreeSet<String>,
    subscribed: BTreeMap<String, u8>,
    last_ping: u64,
    retry_at: u64,
}

impl Mqtt {
    fn open(&mut self) -> Result<()> {
        self.auth_failed = false;
        self.status.set("installed", json!({}))?;
        let (port, conn) = if self.cfg.tls {
            let trust = match &self.cfg.ca_pem {
                Some(ca) => Trust::CaPem(ca.clone()),
                None => Trust::TrustOnFirstUse,
            };
            let mut opts = tls(trust);
            if self.cfg.broker.parse::<std::net::IpAddr>().is_ok() {
                opts = opts.no_hostname();
            }
            (8883, TcpConn::connect_tls(&self.cfg.broker, 8883, opts, IO)?)
        } else {
            (1883, TcpConn::connect(&self.cfg.broker, 1883, IO)?)
        };
        conn.write(&proto::connect(
            &self.cfg.client_id,
            self.cfg.username.as_deref(),
            self.cfg.password.as_deref(),
            KEEPALIVE,
            (!self.cfg.status_topic.is_empty()).then_some((
                &self.cfg.status_topic,
                &self.cfg.will_payload,
                self.cfg.status_retain,
            )),
        ))?;
        let mut c = Conn {
            conn,
            buf: vec![],
            next_id: 1,
            pending: BTreeMap::new(),
            incoming_qos2: BTreeSet::new(),
            outgoing: None,
            birth_sent: false,
            ping_since: None,
        };
        let deadline = Instant::now() + IO;
        loop {
            match proto::parse(&mut c.buf)? {
                Some(Packet::ConnAck { code: 0 }) => break,
                Some(Packet::ConnAck { code }) => {
                    self.auth_failed = matches!(code, 4 | 5);
                    bail!("broker refused the connection: {}", proto::connack_text(code));
                }
                Some(_) => bail!("MQTT broker did not send CONNACK first"),
                None => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        bail!("MQTT broker sent no CONNACK within 5 seconds");
                    }
                    let chunk = c.conn.read(4096, left)?;
                    if chunk.is_empty() {
                        bail!("broker sent no CONNACK");
                    }
                    c.buf.extend(chunk);
                }
            }
        }
        info!("connected to MQTT broker {}:{port}", self.cfg.broker);
        self.conn = Some(c);
        self.subscribed.clear();
        self.reconcile_subscriptions()?;
        self.last_ping = timers::now_ms();
        Ok(())
    }

    fn subscribe(&mut self, topics: BTreeMap<String, u8>) -> Result<()> {
        let fresh: Vec<_> = topics.into_iter().filter(|(t, q)| self.subscribed.get(t) != Some(q)).collect();
        let Some(c) = self.conn.as_mut() else { return Ok(()) };
        for chunk in fresh.chunks(16) {
            let id = c.packet_id()?;
            c.conn.write(&proto::subscribe(id, chunk))?;
            c.pending.insert(id, (chunk.iter().map(|(_, q)| *q).collect(), timers::now_ms()));
        }
        self.subscribed.extend(fresh);
        Ok(())
    }

    fn publish_retained(&mut self, topic: &str, payload: &str, qos: u8, retain: bool, deadline: Instant) -> Result<()> {
        if topic.is_empty()
            || topic.len() > u16::MAX as usize
            || topic.contains(['+', '#', '\0'])
            || topic.len() + payload.len() + 4 > proto::MAX_PACKET
        {
            return Err(Error::invalid("invalid or oversized MQTT command; nothing was sent"));
        }
        let result = self.publish_confirmed(topic, payload, qos, retain, deadline);
        if let Err(e) = &result {
            self.on_disconnect(e);
        }
        result
    }

    fn publish_confirmed(
        &mut self,
        topic: &str,
        payload: &str,
        qos: u8,
        retain: bool,
        deadline: Instant,
    ) -> Result<()> {
        if Instant::now() >= deadline {
            bail!("MQTT command deadline exceeded; no further commands sent");
        }
        let c = self.conn.as_mut().ok_or("not connected to the MQTT broker")?;
        if qos == 0 {
            return c.conn.write(&proto::publish(topic, payload.as_bytes(), retain));
        }
        let id = c.packet_id()?;
        c.outgoing = Some((id, if qos == 1 { PublishStage::Ack } else { PublishStage::Rec }));
        let mut packet = proto::publish_qos(topic, payload.as_bytes(), qos, id);
        packet[0] |= u8::from(retain);
        c.conn.write(&packet)?;
        // Acknowledgment is broker receipt, not device execution. Never retry a command
        // after an uncertain outcome or carry it into a fresh clean session.
        for _ in 0..8 {
            self.drain_wait(deadline.saturating_duration_since(Instant::now()))?;
            if self.conn.as_ref().is_some_and(|c| c.outgoing.is_none()) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        bail!("MQTT broker did not confirm the command; delivery is uncertain and was not retried")
    }

    fn drain(&mut self) -> Result<()> {
        self.drain_wait(Duration::ZERO)
    }

    fn drain_wait(&mut self, wait: Duration) -> Result<()> {
        let deadline = Instant::now() + wait;
        let mut reads = 0;
        // Bound work and process each accepted publication before parsing the next packet.
        for _ in 0..512 {
            let Some(c) = self.conn.as_mut() else { return Ok(()) };
            let Some(pk) = proto::parse(&mut c.buf)? else {
                if reads >= 64 {
                    break;
                }
                let left = if c.ping_since.is_some() || !c.pending.is_empty() || c.outgoing.is_some() {
                    deadline.saturating_duration_since(Instant::now())
                } else {
                    Duration::ZERO
                };
                let chunk = c.conn.read(64 * 1024, left)?;
                if chunk.is_empty() {
                    break;
                }
                c.buf.extend(chunk);
                reads += 1;
                continue;
            };
            match pk {
                Packet::Publish { topic, payload, qos, id, retained } => {
                    let mut deliver = true;
                    if let Some(id) = id {
                        if qos == 2 {
                            if c.incoming_qos2.len() >= 128 && !c.incoming_qos2.contains(&id) {
                                bail!("too many incomplete MQTT QoS 2 deliveries");
                            }
                            // Receiver method B: deliver once on PUBLISH, retain only its
                            // ID until PUBREL, acknowledge duplicates without replay.
                            deliver = c.incoming_qos2.insert(id);
                        }
                        c.conn.write(&proto::ack(if qos == 1 { 0x40 } else { 0x50 }, id))?;
                    }
                    if deliver {
                        self.on_image(&topic, &payload)?;
                        if let Ok(payload) = std::str::from_utf8(&payload) {
                            self.on_message(&topic, payload, retained, qos)?;
                        }
                    }
                }
                Packet::PubRel { id } => {
                    c.incoming_qos2.remove(&id);
                    c.conn.write(&proto::ack(0x70, id))?;
                }
                Packet::PubRec { id } => {
                    if let Some((active, stage)) = c.outgoing
                        && active == id
                    {
                        if stage == PublishStage::Ack {
                            bail!("unexpected MQTT PUBREC");
                        }
                        c.outgoing = Some((id, PublishStage::Comp));
                        c.conn.write(&proto::ack(0x62, id))?;
                    }
                }
                Packet::PubAck { id } | Packet::PubComp { id } => {
                    if let Some((active, stage)) = c.outgoing
                        && active == id
                    {
                        let expected =
                            if matches!(pk, Packet::PubAck { .. }) { PublishStage::Ack } else { PublishStage::Comp };
                        if stage != expected {
                            bail!("unexpected MQTT publish acknowledgment");
                        }
                        c.outgoing = None;
                    }
                }
                Packet::PingResp => {
                    c.ping_since = None;
                }
                Packet::SubAck { id, granted } => {
                    let Some((requested, _)) = c.pending.remove(&id) else {
                        bail!("unexpected MQTT subscription acknowledgment");
                    };
                    if requested.is_empty()
                        || requested.len() != granted.len()
                        || requested.iter().zip(&granted).any(|(r, g)| g > r)
                    {
                        bail!("unexpected MQTT subscription acknowledgment");
                    }
                }
                Packet::UnsubAck { id } if c.pending.remove(&id).is_none_or(|(requested, _)| !requested.is_empty()) => {
                    bail!("unexpected MQTT unsubscribe acknowledgment");
                }
                _ => {}
            }
        }
        if let Some(c) = self.conn.as_mut() {
            if c.ping_since.is_some_and(|since| timers::now_ms().saturating_sub(since) >= 10_000) {
                bail!("MQTT broker did not answer a ping within 10 seconds");
            }
            if c.pending.values().any(|(_, since)| timers::now_ms().saturating_sub(*since) >= 10_000) {
                bail!("MQTT broker did not acknowledge subscriptions within 10 seconds");
            }
            if !c.birth_sent && c.pending.is_empty() {
                if !self.cfg.status_topic.is_empty() {
                    c.conn.write(&proto::publish(
                        &self.cfg.status_topic,
                        self.cfg.birth_payload.as_bytes(),
                        self.cfg.status_retain,
                    ))?;
                }
                c.birth_sent = true;
            }
            if c.birth_sent && c.pending.is_empty() && c.ping_since.is_none() {
                self.status.set("connected", json!({}))?;
            }
        }
        Ok(())
    }

    fn on_image(&mut self, topic: &str, payload: &[u8]) -> Result<()> {
        let mut total: usize = self.ents.values().filter_map(|e| e.picture.as_ref()).map(|p| p.bytes.len()).sum();
        for (uid, e) in self.ents.iter_mut().filter(|(_, e)| matches!(e.component.as_str(), "image" | "camera")) {
            if !self.config_topics.values().any(|active| active == uid) {
                continue;
            }
            let camera = e.component == "camera";
            let filter =
                if camera { s(&e.cfg, "topic") } else { s(&e.cfg, "image_topic").or_else(|| s(&e.cfg, "url_topic")) }
                    .unwrap();
            if !triggers::matches(filter, topic) {
                continue;
            }
            if let Some(p) = images::receive(&e.cfg, payload, e.picture.as_ref(), &e.entity.id, camera) {
                let remaining = total - e.picture.as_ref().map_or(0, |p| p.bytes.len());
                if remaining + p.bytes.len() > images::MAX_TOTAL {
                    e.image_error = Some("Image memory limit reached; the previous picture was kept.");
                    e.render()?;
                    continue;
                }
                total = remaining + p.bytes.len();
                e.picture = Some(p);
                e.image_error = None;
            } else {
                e.image_error = Some("The latest image report was invalid; waiting for a valid picture.");
            }
            e.render()?;
        }
        Ok(())
    }

    fn on_message(&mut self, topic: &str, payload: &str, retained: bool, qos: u8) -> Result<()> {
        let pre = format!("{}/", self.cfg.discovery_prefix);
        if let Some(rest) = topic.strip_prefix(&pre)
            && rest.ends_with("/config")
        {
            return self.on_config(topic, rest, payload);
        }
        // Retained state is useful for entities, but must not replay an old button press.
        if !retained && payload.len() <= 16 * 1024 {
            let data = json!({"topic":topic, "payload":payload, "qos":qos,
                "payload_json":runewatt_plugin_sdk::serde_json::from_str::<Value>(payload).unwrap_or(Value::Null)});
            if self
                .cfg
                .trigger_topics
                .iter()
                .chain(self.automation_topics.values().flat_map(|topics| topics.keys()))
                .any(|f| triggers::matches(f, topic))
            {
                runewatt_plugin_sdk::events::fire("mqtt_client_message", &data)?;
            }
            for (discovery, cfg) in &self.device_triggers {
                if !triggers::matches(s(cfg, "topic").unwrap_or(""), topic) {
                    continue;
                }
                let value = match s(cfg, "value_template") {
                    Some(t) => match tpl::render_message(t, payload, "value") {
                        Some((_, false)) => continue,
                        Some((v, true)) => v,
                        None => {
                            if self.warned_triggers.insert(discovery.clone()) {
                                warn!("MQTT device trigger on {discovery}: unsupported template or missing value");
                            }
                            continue;
                        }
                    },
                    None => payload.to_string(),
                };
                if s(cfg, "payload").is_some_and(|p| p != value) {
                    continue;
                }
                let mut event = data.clone();
                let (discovery, component) =
                    discovery.split_once('\0').map_or((discovery.as_str(), None), |(t, c)| (t, Some(c)));
                event["discovery_id"] = json!(discovery);
                if let Some(component) = component {
                    event["component_id"] = json!(component);
                }
                event["device_identifier"] = json!(triggers::device_identifier(cfg));
                event["type"] = cfg["type"].clone();
                event["subtype"] = cfg["subtype"].clone();
                if let Some(device) = self.trigger_key(cfg).and_then(|id| self.trigger_devices.get_mut(&id)) {
                    event["entity_id"] = json!(device.entity.id);
                    event["domain"] = json!("mqtt");
                    event["device_trigger"] = json!(true);
                    device.attributes["event_type"] = cfg["type"].clone();
                    device.attributes["subtype"] = cfg["subtype"].clone();
                    let time = chrono::DateTime::from_timestamp_millis(timers::now_ms().min(i64::MAX as u64) as i64)
                        .unwrap_or(chrono::DateTime::UNIX_EPOCH)
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                    device.entity.set(&time, device.attributes.clone())?;
                }
                runewatt_plugin_sdk::events::fire("mqtt_client_trigger", &event)?;
            }
        }
        let mut targets = self.routes.get(topic).cloned().unwrap_or_default();
        for (filter, routes) in &self.routes {
            if filter.contains(['+', '#']) && triggers::matches(filter, topic) {
                targets.extend(routes.iter().cloned());
            }
        }
        let mut touched = BTreeSet::new();
        let mut reported = BTreeSet::new();
        let mut persist_sensors = BTreeSet::new();
        for (uid, role, tpl_key) in targets {
            let Some(e) = self.ents.get_mut(&uid) else { continue };
            if role == "image" {
                continue;
            }
            if matches!(e.component.as_str(), "event" | "tag" | "infrared") && role == "state" && retained {
                continue;
            }
            if let Some(avail_topic) = role.strip_prefix("avty:") {
                let (on, off, t) = availability_entry(&e.cfg, avail_topic);
                let v = match t {
                    Some(t) => match tpl::render(&t, payload) {
                        Some(v) => v,
                        None => continue,
                    },
                    None => payload.trim().to_string(),
                };
                if v == on {
                    e.avail.insert(avail_topic.to_string(), true);
                    e.last_avail = Some(true);
                } else if v == off {
                    e.avail.insert(avail_topic.to_string(), false);
                    e.last_avail = Some(false);
                }
                touched.insert(uid);
                continue;
            }
            let template = tpl_key.and_then(|k| s(&e.cfg, &k).map(String::from));
            let templated = template.is_some();
            let mut v = match template {
                Some(t) => {
                    match if matches!(e.component.as_str(), "sensor" | "date" | "time" | "datetime" | "lawn_mower")
                        && role != "attributes"
                    {
                        tpl::render_sensor_message(&t, payload, &json!({"entity_id":e.entity.id}))
                    } else if matches!(
                        e.component.as_str(),
                        "event"
                            | "alarm_control_panel"
                            | "humidifier"
                            | "water_heater"
                            | "siren"
                            | "lawn_mower"
                            | "update"
                            | "infrared"
                            | "vacuum"
                            | "date"
                            | "time"
                            | "datetime"
                    ) {
                        tpl::render_message_variables(&t, payload, &json!({"entity_id":e.entity.id}))
                    } else if matches!(e.component.as_str(), "cover" | "valve") {
                        let mut vars =
                            if e.component == "valve" { valve::variables(&e.cfg) } else { cover::variables(&e.cfg) };
                        vars["entity_id"] = json!(e.entity.id);
                        tpl::render_message_variables(&t, payload, &vars)
                    } else {
                        tpl::render_message(&t, payload, "value")
                    } {
                        Some((_, false)) => continue,
                        Some((v, true)) => v,
                        None => {
                            if !e.warned {
                                warn!("{}: template {t:?} isn't supported (or the value is missing)", e.entity.id);
                                e.warned = true;
                            }
                            continue;
                        }
                    }
                }
                None if matches!(
                    e.component.as_str(),
                    "text"
                        | "select"
                        | "lock"
                        | "switch"
                        | "sensor"
                        | "alarm_control_panel"
                        | "device_tracker"
                        | "humidifier"
                        | "water_heater"
                        | "siren"
                        | "lawn_mower"
                        | "update"
                        | "infrared"
                        | "vacuum"
                        | "valve"
                ) =>
                {
                    payload.to_string()
                }
                None => payload.trim().to_string(),
            };
            // Presence guards deliberately return nothing for unrelated fields
            // on a shared state topic. This must not erase or refresh a reading.
            if templated && v.is_empty() && role != "attributes" && !matches!(e.component.as_str(), "text" | "sensor") {
                continue;
            }
            if role == "attributes" {
                let Some(mut attrs) = attributes::parse(&v) else {
                    if !e.warned_attributes {
                        warn!(
                            "{}: MQTT attributes need a JSON object within 8 KiB, 256 values and 16 levels",
                            e.entity.id
                        );
                        e.warned_attributes = true;
                    }
                    continue;
                };
                if e.component == "device_tracker" {
                    tracker::attributes(&mut e.values, &mut attrs);
                }
                e.attributes = attrs;
            } else {
                if matches!(e.component.as_str(), "number" | "select" | "text") {
                    if value_control::receive(&e.component, &e.cfg, &mut e.values, &v) {
                        e.persist_control(&self.cfg, &uid);
                        touched.insert(uid);
                    }
                    continue;
                }
                if matches!(e.component.as_str(), "date" | "time" | "datetime") {
                    if temporal::receive(&e.component, &e.cfg, &mut e.values, &v) {
                        e.persist_control(&self.cfg, &uid);
                        touched.insert(uid);
                    }
                    continue;
                }
                if e.component == "infrared" {
                    if infrared::receiver(&e.cfg)
                        && e.available()
                        && let Some(signal) = infrared::receive(&mut e.values, &v)?
                    {
                        match actions::save(&self.cfg, &uid, &e.cfg, &e.values) {
                            Ok(()) => e.event_storage_error = None,
                            Err(error) => {
                                warn!("cannot persist infrared receipt {uid}: {error}");
                                e.event_storage_error = Some("Signal received, but timestamp persistence failed.");
                            }
                        }
                        e.render()?;
                        let event = infrared::capture_event(&signal, &e.entity.id, e.values.get("state").unwrap());
                        runewatt_plugin_sdk::events::fire("mqtt_client_infrared", &event)?;
                    }
                    continue;
                }
                if e.component == "tag" {
                    if e.available()
                        && let Some(tag_id) = tag::receive(&mut e.values, &v)?
                    {
                        e.render()?;
                        if runewatt_plugin_sdk::host_info::has_feature("tag-scans") {
                            runewatt_plugin_sdk::events::fire(
                                "mqtt_client_tag",
                                &json!({"tag_scan":true,"entity_id":e.entity.id,"tag_id":tag_id}),
                            )?;
                        }
                    }
                    continue;
                }
                if e.component == "device_tracker" {
                    if tracker::receive(&e.cfg, &mut e.values, &v) {
                        reported.insert(uid.clone());
                        touched.insert(uid);
                    }
                    continue;
                }
                if e.component == "event" {
                    if event::receive(&e.cfg, &mut e.values, &v, timers::now_ms()) {
                        match event_cache::save(&self.cfg, &uid, &e.cfg, &e.values) {
                            Ok(()) => e.event_storage_error = None,
                            Err(error) => {
                                if e.event_storage_error.is_none() {
                                    warn!("{}: cannot persist last MQTT event: {error}", e.entity.id);
                                }
                                e.event_storage_error =
                                    Some("Last-event persistence failed; restart history may be lost.");
                            }
                        }
                        touched.insert(uid);
                    }
                    continue;
                }
                if matches!(
                    e.component.as_str(),
                    "light"
                        | "fan"
                        | "cover"
                        | "climate"
                        | "lock"
                        | "switch"
                        | "alarm_control_panel"
                        | "humidifier"
                        | "water_heater"
                        | "siren"
                        | "lawn_mower"
                        | "update"
                        | "infrared"
                        | "vacuum"
                        | "valve"
                ) {
                    let receive = match e.component.as_str() {
                        "light" => light::receive,
                        "fan" => fan::receive,
                        "humidifier" => humidifier::receive,
                        "water_heater" => water_heater::receive,
                        "siren" => siren::receive,
                        "lawn_mower" => mower::receive,
                        "update" => update::receive,
                        "vacuum" => vacuum::receive,
                        "cover" => cover::receive,
                        "valve" => valve::receive,
                        "lock" => lock::receive,
                        "alarm_control_panel" => alarm::receive,
                        "switch" => switch::receive,
                        _ => climate::receive,
                    };
                    if receive(&e.cfg, &mut e.values, &role, &v) {
                        if matches!(
                            e.component.as_str(),
                            "switch"
                                | "light"
                                | "fan"
                                | "lock"
                                | "cover"
                                | "climate"
                                | "water_heater"
                                | "humidifier"
                                | "valve"
                                | "siren"
                        ) {
                            e.persist_control(&self.cfg, &uid);
                        }
                        if e.component == "update" {
                            e.persist_update(&self.cfg, &uid);
                        }
                        if e.component == "lawn_mower" {
                            e.persist_mower(&self.cfg, &uid);
                        }
                        touched.insert(uid);
                    }
                    continue;
                }
                if e.component == "sensor" {
                    if role == "last_reset" {
                        if sensor::reset(&mut e.values, &v) {
                            persist_sensors.insert(uid.clone());
                            reported.insert(uid.clone());
                            touched.insert(uid);
                        }
                        continue;
                    }
                    let Some(state) = sensor::state(&e.cfg, &v) else { continue };
                    v = state;
                }
                if role == "state" && !e.state_received(&v, timers::now_ms()) {
                    continue;
                }
                if matches!(e.component.as_str(), "sensor" | "binary_sensor") {
                    persist_sensors.insert(uid.clone());
                }
                e.values.insert(role, v);
            }
            reported.insert(uid.clone());
            touched.insert(uid);
        }
        for uid in touched {
            if let Some(e) = self.ents.get_mut(&uid) {
                if persist_sensors.contains(&uid) {
                    e.persist_reading(&self.cfg, &uid);
                }
                e.render_report(reported.contains(&uid))?;
            }
        }
        Ok(())
    }

    fn on_config(&mut self, topic: &str, rest: &str, payload: &str) -> Result<()> {
        let migrating = runewatt_plugin_sdk::serde_json::from_str::<Value>(payload)
            .ok()
            .is_some_and(|v| v["migrate_discovery"] == true);
        self.on_config_inner(topic, rest, payload)?;
        self.sync_groups()?;
        self.sync_trigger_devices(migrating)?;
        self.reconcile_subscriptions()
    }

    fn on_config_inner(&mut self, topic: &str, rest: &str, payload: &str) -> Result<()> {
        let parts: Vec<&str> = rest.split('/').collect();
        if !(3..=4).contains(&parts.len()) || parts.iter().any(|s| s.is_empty()) {
            return Ok(());
        }
        let component = parts[0].to_string();
        if payload.trim().is_empty() {
            if component == "device" {
                for key in self.envelopes.remove(topic).unwrap_or_default() {
                    self.remove_config(&key, false)?;
                }
            } else {
                self.remove_config(topic, false)?;
            }
            return Ok(());
        }
        let raw: Value = match runewatt_plugin_sdk::serde_json::from_str(payload) {
            Ok(v) => v,
            Err(e) => {
                warn!("ignoring bad discovery config on {topic}: {e}");
                return Ok(());
            }
        };
        let cfg = normalize(&raw);
        if !cfg.is_object() {
            return Ok(());
        }
        if cfg["migrate_discovery"] == true {
            if component == "device" {
                for key in self.envelopes.remove(topic).unwrap_or_default() {
                    self.remove_config(&key, true)?;
                }
            } else {
                self.remove_config(topic, true)?;
            }
            return Ok(());
        }
        if component == "device" {
            return self.on_device_config(topic, &cfg);
        }
        self.apply_config(topic, &component, &parts[..parts.len() - 1].join("_"), cfg, false)
    }

    fn remove_config(&mut self, key: &str, migrating: bool) -> Result<()> {
        if !migrating
            && let Some(uid) = self.config_topics.get(key)
            && self.ents.get(uid).is_some_and(|e| optimistic_cache::owns(&e.component))
        {
            optimistic_cache::forget(&self.cfg, uid)?;
        }
        if !migrating
            && let Some(uid) = self.config_topics.get(key)
            && self.ents.get(uid).is_some_and(|e| e.component == "binary_sensor")
        {
            binary_cache::forget(&self.cfg, uid)?;
        }
        if !migrating
            && let Some(uid) = self.config_topics.get(key)
            && self.ents.get(uid).is_some_and(|e| e.component == "sensor")
        {
            sensor_cache::forget(&self.cfg, uid)?;
        }
        if !migrating
            && let Some(uid) = self.config_topics.get(key)
            && self.ents.get(uid).is_some_and(|e| e.component == "event")
        {
            event_cache::forget(&self.cfg, uid)?;
        }
        if !migrating
            && let Some(uid) = self.config_topics.get(key)
            && self.ents.get(uid).is_some_and(|e| actions::owns(&e.component))
        {
            actions::forget(&self.cfg, uid)?;
        }
        if !migrating
            && let Some(uid) = self.config_topics.get(key)
            && self.ents.get(uid).is_some_and(|e| e.component == "lawn_mower")
        {
            mower::forget(&self.cfg, uid)?;
        }
        if !migrating
            && let Some(uid) = self.config_topics.get(key)
            && self.ents.get(uid).is_some_and(|e| e.component == "update")
        {
            update::forget(&self.cfg, uid)?;
        }
        self.device_triggers.remove(key);
        self.warned_triggers.remove(key);
        if let Some(uid) = self.config_topics.remove(key) {
            self.unroute(&uid);
            if migrating {
                if let Some(e) = self.ents.get_mut(&uid) {
                    let mut attrs = if e.component == "tag" { tag::render(&e.values).1 } else { json!({}) };
                    e.add_template_issues(&mut attrs);
                    e.entity.set("unavailable", attrs)?;
                }
            } else if let Some(e) = self.ents.remove(&uid) {
                runewatt_plugin_sdk::entity::remove(&e.entity.id)?;
            }
        }
        Ok(())
    }

    fn on_device_config(&mut self, topic: &str, cfg: &Value) -> Result<()> {
        // Validate the entire envelope before removing or changing any current entities.
        let components = match discovery::components(cfg) {
            Ok(v) => v,
            Err(e) => {
                warn!("ignoring MQTT device config on {topic}: {e}");
                return Ok(());
            }
        };
        let mut keys = BTreeSet::new();
        let old_keys = self.envelopes.get(topic).cloned().unwrap_or_default();
        let trigger_configs: Vec<_> = self
            .device_triggers
            .iter()
            .filter(|(key, _)| !old_keys.contains(*key))
            .map(|(_, cfg)| cfg)
            .chain(components.iter().filter(|c| c.platform == "device_automation").filter_map(|c| c.config.as_ref()))
            .collect();
        let trigger_count = trigger_configs.len();
        if trigger_count > 256 {
            warn!("ignoring MQTT device config exceeding the device trigger limit on {topic}");
            return Ok(());
        }
        if !self.valid_trigger_snapshot(trigger_configs) {
            warn!("ignoring MQTT device config with conflicting remote metadata or actions on {topic}");
            return Ok(());
        }
        for c in &components {
            let key = format!("{topic}\0{}", c.id);
            if c.config.is_some() {
                keys.insert(key.clone());
            }
            if let Some(cfg) = &c.config {
                let uid = format!("{}:{}", c.platform, s(cfg, "unique_id").unwrap_or(""));
                if self.config_topics.iter().any(|(t, u)| u == &uid && t != &key) {
                    warn!("ignoring MQTT device config with a duplicate unique ID on {topic}");
                    return Ok(());
                }
            }
        }
        for key in self.envelopes.get(topic).cloned().unwrap_or_default().difference(&keys) {
            self.remove_config(key, false)?;
        }
        // The validated snapshot can rename or swap actions between component IDs.
        // Retire its old trigger definitions together so they cannot conflict mid-update.
        for key in &old_keys {
            self.device_triggers.remove(key);
            self.warned_triggers.remove(key);
        }
        for c in components {
            let key = format!("{topic}\0{}", c.id);
            if let Some(cfg) = c.config {
                if (c.platform == "device_automation" && self.config_topics.contains_key(&key))
                    || (c.platform != "device_automation" && self.device_triggers.contains_key(&key))
                {
                    self.remove_config(&key, false)?;
                }
                self.apply_config(&key, &c.platform, &c.id, cfg, true)?;
            } else {
                self.remove_config(&key, false)?;
            }
        }
        self.envelopes.insert(topic.into(), keys);
        Ok(())
    }

    fn apply_config(
        &mut self,
        topic: &str,
        component: &str,
        fallback_id: &str,
        mut cfg: Value,
        prevalidated: bool,
    ) -> Result<()> {
        if component == "climate" {
            climate::default_unit(&mut cfg);
        }
        if component == "valve" {
            valve::normalize(&mut cfg);
        }
        if component == "vacuum" {
            vacuum::normalize(&mut cfg);
        }
        if component == "siren" {
            siren::normalize(&mut cfg);
        }
        if component == "water_heater" {
            water_heater::normalize(&mut cfg);
        }
        if component == "humidifier" {
            humidifier::normalize(&mut cfg);
        }
        if component == "event" {
            event::normalize(&mut cfg);
        }
        if let Err(e) = qos(&cfg) {
            warn!("ignoring invalid MQTT discovery on {topic}: {e}");
            return Ok(());
        }
        let component = component.to_string();
        if component == "device_automation" {
            if triggers::valid_device(&cfg)
                && (self.device_triggers.len() < 256 || self.device_triggers.contains_key(topic))
                && (prevalidated
                    || self.valid_trigger_snapshot(
                        self.device_triggers
                            .iter()
                            .filter(|(key, _)| *key != topic)
                            .map(|(_, cfg)| cfg)
                            .chain(std::iter::once(&cfg)),
                    ))
            {
                if self.device_triggers.get(topic) != Some(&cfg) {
                    self.warned_triggers.remove(topic);
                    if let Some(t) = s(&cfg, "value_template")
                        && let Err(reason) = tpl::check(t)
                    {
                        warn!("MQTT device trigger on {topic}: template isn't supported: {reason}");
                        self.warned_triggers.insert(topic.into());
                    }
                }
                self.device_triggers.insert(topic.into(), cfg);
                return Ok(());
            }
            warn!("ignoring invalid or excess MQTT device trigger on {topic}");
            return Ok(());
        }
        if ![
            "sensor",
            "alarm_control_panel",
            "device_tracker",
            "event",
            "binary_sensor",
            "switch",
            "light",
            "cover",
            "valve",
            "lock",
            "fan",
            "humidifier",
            "water_heater",
            "siren",
            "lawn_mower",
            "update",
            "infrared",
            "image",
            "camera",
            "tag",
            "vacuum",
            "climate",
            "button",
            "number",
            "select",
            "text",
            "date",
            "time",
            "datetime",
            "scene",
            "notify",
        ]
        .contains(&component.as_str())
        {
            return Ok(());
        }
        if !valid_control(&component, &cfg) {
            warn!("ignoring invalid MQTT {component} config on {topic}");
            return Ok(());
        }
        let unique_id = s(&cfg, "unique_id").unwrap_or(fallback_id).to_string();
        if component == "event" && event::reserved(&unique_id) {
            warn!("ignoring MQTT event discovery using a reserved remote action ID");
            return Ok(());
        }
        if component == "sensor" && unique_id == CONNECTION_ID {
            warn!("ignoring MQTT discovery using the reserved connection sensor ID");
            return Ok(());
        }
        let uid = format!("{component}:{unique_id}");
        if self.config_topics.iter().any(|(t, u)| u == &uid && t != topic) {
            warn!("ignoring duplicate MQTT unique ID on {topic}");
            return Ok(());
        }
        if let Some(old) = self.config_topics.get(topic).filter(|old| **old != uid).cloned() {
            if self.ents.get(&old).is_some_and(|e| optimistic_cache::owns(&e.component)) {
                optimistic_cache::forget(&self.cfg, &old)?;
            }
            if self.ents.get(&old).is_some_and(|e| e.component == "binary_sensor") {
                binary_cache::forget(&self.cfg, &old)?;
            }
            if self.ents.get(&old).is_some_and(|e| e.component == "sensor") {
                sensor_cache::forget(&self.cfg, &old)?;
            }
            if self.ents.get(&old).is_some_and(|e| e.component == "event") {
                event_cache::forget(&self.cfg, &old)?;
            }
            if self.ents.get(&old).is_some_and(|e| actions::owns(&e.component)) {
                actions::forget(&self.cfg, &old)?;
            }
            if self.ents.get(&old).is_some_and(|e| e.component == "update") {
                update::forget(&self.cfg, &old)?;
            }
            if self.ents.get(&old).is_some_and(|e| e.component == "lawn_mower") {
                mower::forget(&self.cfg, &old)?;
            }
            if let Some(e) = self.ents.remove(&old) {
                runewatt_plugin_sdk::entity::remove(&e.entity.id)?;
            }
            self.unroute(&old);
        }
        let members_only =
            self.ents.get(&uid).is_some_and(|e| e.cfg != cfg && groups::same_without_members(&e.cfg, &cfg));
        let refresh_metadata = self.ents.get(&uid).is_none_or(|e| e.cfg != cfg) && !members_only;
        if self.ents.contains_key(&uid) {
            if self.ents[&uid].component != component {
                return Ok(());
            }
            let control_changed = optimistic_cache::owns(&component)
                && optimistic_cache::signature(&component, &self.ents[&uid].cfg)
                    != optimistic_cache::signature(&component, &cfg);
            if control_changed {
                optimistic_cache::forget(&self.cfg, &uid)?;
            }
            let binary_changed = component == "binary_sensor"
                && binary_cache::signature(&self.ents[&uid].cfg) != binary_cache::signature(&cfg);
            if binary_changed {
                binary_cache::forget(&self.cfg, &uid)?;
            }
            let sensor_changed =
                component == "sensor" && sensor_cache::signature(&self.ents[&uid].cfg) != sensor_cache::signature(&cfg);
            if sensor_changed {
                sensor_cache::forget(&self.cfg, &uid)?;
            }
            let event_changed =
                component == "event" && event_cache::signature(&self.ents[&uid].cfg) != event_cache::signature(&cfg);
            let action_changed =
                actions::owns(&component) && actions::signature(&self.ents[&uid].cfg) != actions::signature(&cfg);
            let mower_changed =
                component == "lawn_mower" && mower::signature(&self.ents[&uid].cfg) != mower::signature(&cfg);
            let update_changed =
                component == "update" && update::signature(&self.ents[&uid].cfg) != update::signature(&cfg);
            if update_changed {
                update::forget(&self.cfg, &uid)?;
            }
            if mower_changed {
                mower::forget(&self.cfg, &uid)?;
            }
            if action_changed {
                actions::forget(&self.cfg, &uid)?;
            }
            if event_changed {
                event_cache::forget(&self.cfg, &uid)?;
            }
            // Re-announced (bridges do this on restart): refresh the config, keep the entity.
            self.unroute(&uid);
            let e = self.ents.get_mut(&uid).unwrap();
            if e.cfg != cfg {
                if matches!(component.as_str(), "image" | "camera") && !images::same_source(&e.cfg, &cfg) {
                    e.picture = None;
                    e.image_error = None;
                }
                if event_changed
                    || action_changed
                    || mower_changed
                    || update_changed
                    || sensor_changed
                    || binary_changed
                    || control_changed
                {
                    if sensor_changed || binary_changed {
                        e.expires_at = None;
                        e.off_at = None;
                        e.received_at = None;
                    }
                    e.values.clear();
                    e.event_storage_error = None;
                }
                if !members_only {
                    e.clear_readings();
                }
                // Unchanged subscriptions won't replay retained availability. Keep their last
                // accepted report across unrelated metadata/command edits.
                if [
                    "availability",
                    "availability_topic",
                    "availability_template",
                    "availability_mode",
                    "payload_available",
                    "payload_not_available",
                ]
                .iter()
                .any(|key| e.cfg[*key] != cfg[*key])
                {
                    e.avail.clear();
                    e.last_avail = None;
                }
                e.warned = false;
                e.warned_attributes = false;
            }
            e.cfg = cfg.clone();
        }
        if refresh_metadata {
            let dev = &cfg["device"];
            let dev_name = devices::name(dev).unwrap_or_default();
            let dev_name = dev_name.as_str();
            let name = match cfg.get("name") {
                Some(Value::String(n)) if !dev_name.is_empty() && !n.starts_with(dev_name) => format!("{dev_name} {n}"),
                Some(Value::String(n)) => n.clone(),
                _ => dev_name.to_string(),
            };
            let mut desc = (if component == "tag" {
                EntityDescription::new("event", tag::observer_id(&unique_id)).icon("mdi:nfc-variant")
            } else {
                EntityDescription::new(&component, &unique_id)
            })
            .name(if name.is_empty() { unique_id.clone() } else { name });
            if component == "infrared" {
                desc = desc.device_class(s(&cfg, "schema").unwrap()).icon("mdi:remote");
            }
            if let Some(dc) = s(&cfg, "device_class").filter(|_| component != "infrared") {
                desc = desc.device_class(dc);
            }
            if component == "device_tracker" {
                desc = desc.force_update(true);
                if runewatt_plugin_sdk::host_info::has_feature("tracker-location") {
                    desc = desc.resolve_tracker_location(true);
                }
            }
            if component == "sensor" {
                desc = desc.force_update(sensor::force_update(&cfg));
            }
            if let Some(u) = s(&cfg, "unit_of_measurement") {
                desc = desc.unit(u);
            }
            if let Some(i) = s(&cfg, "icon") {
                desc = desc.icon(i);
            }
            if matches!(s(&cfg, "entity_category"), Some("diagnostic" | "config")) {
                desc = desc.diagnostic();
            }
            desc = desc.features(features(&component, &cfg));
            if let Some(d) = devices::info(dev) {
                desc = desc.device(&d);
            }
            let mut restored = Readings::new(self.next_entity_instance.wrapping_add(1));
            let mut restore_error = None;
            let mut restored_expiry = None;
            if optimistic_cache::enabled(&component, &cfg)
                && !self.ents.contains_key(&uid)
                && let Err(error) = optimistic_cache::restore(&self.cfg, &uid, &component, &cfg, &mut restored)
            {
                restored.clear();
                if matches!(component.as_str(), "switch" | "lock" | "cover" | "humidifier" | "valve" | "siren") {
                    restored.insert("state".into(), "unknown".into());
                } else if component == "climate" {
                    climate::cache::unknown(&cfg, &mut restored);
                } else if component == "water_heater" {
                    water_heater::cache::unknown(&cfg, &mut restored);
                } else if matches!(component.as_str(), "light" | "fan") {
                    restored.insert("state".into(), "None".into());
                }
                warn!("cannot restore MQTT control {uid}: {error}");
                restore_error = Some("Stored control state could not be read; waiting for a report or command.");
            }
            let mut restored_binary = binary_cache::Times::default();
            if binary_cache::enabled(&component, &cfg) && !self.ents.contains_key(&uid) {
                match binary_cache::restore(&self.cfg, &uid, &cfg, &mut restored) {
                    Ok(times) => {
                        restored_expiry = times.expires;
                        restored_binary = times;
                    }
                    Err(error) => {
                        restored.clear();
                        warn!("cannot restore MQTT binary sensor {uid}: {error}");
                        restore_error = Some("Stored reading could not be read; waiting for a live reading.");
                    }
                }
            }
            if sensor_cache::enabled(&component, &cfg) && !self.ents.contains_key(&uid) {
                match sensor_cache::restore(&self.cfg, &uid, &cfg, &mut restored) {
                    Ok(end) => restored_expiry = end,
                    Err(error) => {
                        restored.clear();
                        warn!("cannot restore MQTT sensor {uid}: {error}");
                        restore_error = Some("Stored reading could not be read; waiting for a live reading.");
                    }
                }
            }
            if component == "event"
                && !self.ents.contains_key(&uid)
                && let Err(error) = event_cache::restore(&self.cfg, &uid, &cfg, &mut restored)
            {
                warn!("cannot restore MQTT event {uid}: {error}");
                restore_error = Some("Stored last event could not be read; waiting for a live event.");
            }
            if actions::owns(&component)
                && !self.ents.contains_key(&uid)
                && let Err(error) = actions::restore(&self.cfg, &uid, &cfg, &mut restored)
            {
                warn!("cannot restore MQTT action {uid}: {error}");
                restore_error = Some("Stored action timestamp could not be read.");
            }
            if component == "lawn_mower"
                && !self.ents.contains_key(&uid)
                && let Err(error) = mower::restore(&self.cfg, &uid, &cfg, &mut restored)
            {
                warn!("cannot restore MQTT mower {uid}: {error}");
                restore_error = Some("Stored mower activity could not be read.");
            }
            if component == "update"
                && !self.ents.contains_key(&uid)
                && let Err(error) = update::restore(&self.cfg, &uid, &cfg, &mut restored)
            {
                warn!("cannot restore MQTT update {uid}: {error}");
                restore_error = Some("Stored update preference could not be read.");
            }
            // Never insert an intermediate unknown state before a restored event:
            // recovery-aware state automations must see unavailable -> old timestamp.
            let (initial, attrs) = if sensor_cache::enabled(&component, &cfg) || binary_cache::enabled(&component, &cfg)
            {
                if let Some(e) = self.ents.get_mut(&uid) {
                    e.settle_timers(timers::now_ms());
                    let (state, attrs) = if component == "binary_sensor" {
                        binary_cache::render(&cfg, &e.values)
                    } else {
                        sensor::render(&cfg, &e.values)
                    };
                    (
                        if e.available()
                            && (e.expire_after().is_none() || e.expires_at.is_some_and(|t| timers::now_ms() < t))
                        {
                            state
                        } else {
                            "unavailable".into()
                        },
                        attrs,
                    )
                } else {
                    ("unavailable".into(), json!({}))
                }
            } else if optimistic_cache::enabled(&component, &cfg) {
                if let Some(e) = self.ents.get(&uid) {
                    let (state, attrs) = optimistic_cache::render(&component, &cfg, &e.values);
                    (if e.available() { state } else { "unavailable".into() }, attrs)
                } else {
                    ("unavailable".into(), optimistic_cache::render(&component, &cfg, &restored).1)
                }
            } else if component == "event" {
                if let Some(e) = self.ents.get(&uid) {
                    let (state, attrs) = event::render(&cfg, &e.values);
                    (if e.available() { state } else { "unavailable".into() }, attrs)
                } else {
                    ("unavailable".into(), event::render(&cfg, &restored).1)
                }
            } else if component == "tag" {
                if let Some(e) = self.ents.get(&uid) {
                    let (state, attrs) = tag::render(&e.values);
                    (if e.available() { state } else { "unavailable".into() }, attrs)
                } else {
                    ("unavailable".into(), tag::render(&restored).1)
                }
            } else if component == "infrared" {
                if let Some(e) = self.ents.get(&uid) {
                    let (state, attrs) = infrared::render(&cfg, &e.values);
                    (if e.available() { state } else { "unavailable".into() }, attrs)
                } else {
                    ("unavailable".into(), infrared::render(&cfg, &restored).1)
                }
            } else if component == "update" {
                if let Some(e) = self.ents.get(&uid) {
                    let (state, attrs) = update::render(&cfg, &e.values);
                    (if e.available() { state } else { "unavailable".into() }, attrs)
                } else {
                    ("unavailable".into(), update::render(&cfg, &restored).1)
                }
            } else if component == "lawn_mower" {
                if let Some(e) = self.ents.get(&uid) {
                    let (state, attrs) = mower::render(&cfg, &e.values);
                    (if e.available() { state } else { "unavailable".into() }, attrs)
                } else {
                    ("unavailable".into(), mower::render(&cfg, &restored).1)
                }
            } else if actions::owns(&component) {
                if let Some(e) = self.ents.get(&uid) {
                    let (state, attrs) = actions::render(&e.values);
                    (if e.available() { state } else { "unavailable".into() }, attrs)
                } else {
                    ("unavailable".into(), actions::render(&restored).1)
                }
            } else {
                ("unknown".into(), json!({}))
            };
            let entity = Entity::register(desc, &initial, attrs)?;
            if let Some(e) = self.ents.get_mut(&uid) {
                e.entity = entity;
            } else {
                self.next_entity_instance = self.next_entity_instance.wrapping_add(1);
                self.ents.insert(
                    uid.clone(),
                    Ent {
                        group: None,
                        picture: None,
                        image_error: None,
                        component: component.clone(),
                        cfg: cfg.clone(),
                        entity,
                        values: restored,
                        avail: BTreeMap::new(),
                        last_avail: None,
                        warned: false,
                        attributes: json!({}),
                        warned_attributes: false,
                        expires_at: restored_expiry,
                        off_at: restored_binary.off,
                        received_at: restored_binary.received,
                        template_issues: json!({}),
                        event_storage_error: restore_error,
                    },
                );
            }
        }
        self.config_topics.insert(topic.to_string(), uid.clone());

        // Route state topics to roles.
        let mut routes: Vec<(String, &str, Option<&str>)> = vec![];
        let mut add = |k: &str, role: &'static str, tk: Option<&'static str>| {
            if let Some(t) = s(&cfg, k) {
                routes.push((t.to_string(), role, tk));
            }
        };
        match component.as_str() {
            "camera" => add("topic", "image", None),
            "image" => {
                add("image_topic", "image", None);
                add("url_topic", "image", None);
            }
            "infrared" => {
                if infrared::receiver(&cfg) {
                    add("state_topic", "state", Some("value_template"));
                }
            }
            "update" => {
                add("state_topic", "state", Some("value_template"));
                add("latest_version_topic", "latest", Some("latest_version_template"));
            }
            "tag" => add("topic", "state", Some("value_template")),
            "vacuum" => add("state_topic", "state", None),
            "siren" => add("state_topic", "state", Some("state_value_template")),
            "lawn_mower" => add("activity_state_topic", "state", Some("activity_value_template")),
            "water_heater" => {
                for (role, topic, template) in water_heater::FIELDS {
                    add(topic, role, Some(if s(&cfg, template).is_some() { template } else { "value_template" }));
                }
            }
            "humidifier" => {
                for (role, topic, template) in humidifier::FIELDS {
                    add(topic, role, Some(template));
                }
            }
            "fan" => {
                add("state_topic", "state", Some("state_value_template"));
                add("percentage_state_topic", "pct", Some("percentage_value_template"));
                add("direction_state_topic", "direction", Some("direction_value_template"));
                add("oscillation_state_topic", "oscillation", Some("oscillation_value_template"));
                add("preset_mode_state_topic", "preset", Some("preset_mode_value_template"));
            }
            "light" if matches!(s(&cfg, "schema"), Some("json" | "template")) => add("state_topic", "state", None),
            "light" => {
                add("state_topic", "state", Some("state_value_template"));
                add("brightness_state_topic", "bri", Some("brightness_value_template"));
                add("color_temp_state_topic", "ct", Some("color_temp_value_template"));
                add("rgb_state_topic", "rgb", Some("rgb_value_template"));
                add("rgbw_state_topic", "rgbw", Some("rgbw_value_template"));
                add("rgbww_state_topic", "rgbww", Some("rgbww_value_template"));
                add("hs_state_topic", "hs", Some("hs_value_template"));
                add("xy_state_topic", "xy", Some("xy_value_template"));
                add("color_mode_state_topic", "color_mode", Some("color_mode_value_template"));
                add("effect_state_topic", "effect", Some("effect_value_template"));
            }
            "cover" => {
                add("state_topic", "state", Some("value_template"));
                add("position_topic", "pos", Some("position_template"));
                add("tilt_status_topic", "tilt", Some("tilt_status_template"));
            }
            "climate" => {
                for (role, topic, template, _, _) in climate::FIELDS {
                    add(topic, role, Some(if s(&cfg, template).is_some() { template } else { "value_template" }));
                }
            }
            "button" | "scene" | "notify" => {}
            "sensor" => {
                add("state_topic", "state", Some("value_template"));
                if s(&cfg, "last_reset_value_template").is_some() {
                    add("state_topic", "last_reset", Some("last_reset_value_template"));
                }
            }
            _ => add("state_topic", "state", Some("value_template")),
        }
        add("json_attributes_topic", "attributes", Some("json_attributes_template"));
        let mut avail: Vec<String> = cfg["availability"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| s(a, "topic").map(String::from))
            .collect();
        if let Some(t) = s(&cfg, "availability_topic") {
            avail.push(t.to_string());
        }
        for (t, role, tk) in routes {
            self.routes.entry(t.clone()).or_default().push((uid.clone(), role.to_string(), tk.map(String::from)));
        }
        for t in avail {
            self.ents.get_mut(&uid).unwrap().avail.entry(t.clone()).or_insert(false);
            self.routes.entry(t.clone()).or_default().push((uid.clone(), format!("avty:{t}"), None));
        }
        if let Some(e) = self.ents.get_mut(&uid) {
            if refresh_metadata {
                e.template_issues = tpl::issues(&cfg);
                if e.template_issues.as_object().is_some_and(|m| !m.is_empty()) {
                    warn!("{}: MQTT template syntax isn't supported: {}", e.entity.id, e.template_issues);
                    e.warned = true;
                }
            }
            e.render()?;
        }
        Ok(())
    }

    fn unroute(&mut self, uid: &str) {
        for v in self.routes.values_mut() {
            v.retain(|(u, _, _)| u != uid);
        }
        self.routes.retain(|_, v| !v.is_empty());
    }

    fn on_disconnect(&mut self, e: &Error) {
        let _ = self
            .status
            .set(if self.auth_failed { "needs_setup" } else { "unavailable" }, json!({"error":e.to_string()}));
        warn!("lost the MQTT broker: {e}; reconnecting in 15 s");
        self.conn = None;
        for e in self.ents.values_mut() {
            let mut attrs = if e.component == "tag" { tag::render(&e.values).1 } else { json!({}) };
            e.add_template_issues(&mut attrs);
            let _ = e.entity.set("unavailable", attrs);
            e.avail.values_mut().for_each(|v| *v = false);
            e.last_avail = None;
            e.clear_readings();
            if e.component == "update" {
                let skipped = e.values.get("skipped_version").cloned();
                e.values.clear();
                if let Some(skipped) = skipped {
                    e.values.insert("skipped_version".into(), skipped);
                }
            }
        }
        self.retry_at = timers::now_ms() + 15_000;
        for device in self.trigger_devices.values_mut() {
            let mut attrs = json!({});
            if let Some(errors) = device.attributes.get("mqtt_template_errors") {
                attrs["mqtt_template_errors"] = errors.clone();
            }
            let _ = device.entity.set("unavailable", attrs);
        }
    }
}

fn availability_entry(cfg: &Value, topic: &str) -> (String, String, Option<String>) {
    let entry = cfg["availability"].as_array().into_iter().flatten().find(|a| s(a, "topic") == Some(topic));
    let src = entry.unwrap_or(cfg);
    let tk = if entry.is_some() { "value_template" } else { "availability_template" };
    (p(src, "payload_available", "online"), p(src, "payload_not_available", "offline"), s(src, tk).map(String::from))
}

fn features(component: &str, c: &Value) -> u32 {
    match component {
        "light" => light::features(c),
        "cover" => cover::features(c),
        "valve" => valve::features(c),
        "fan" => fan::features(c),
        "humidifier" => humidifier::features(c),
        "water_heater" => water_heater::features(c),
        "siren" => siren::features(c),
        "lawn_mower" => mower::features(c),
        "update" => update::features(c),
        "vacuum" => vacuum::features(c),
        "climate" => climate::features(c),
        "lock" => lock::features(c),
        "alarm_control_panel" => alarm::features(c),
        _ => 0,
    }
}

impl Plugin for Mqtt {
    fn init(config: Config) -> Result<Self> {
        let cfg: Cfg = config.de()?;
        if cfg.client_id.is_empty()
            || cfg.client_id.len() > 65535
            || cfg.client_id.contains('\0')
            || cfg.username.as_ref().is_some_and(|s| s.len() > 65535 || s.contains('\0'))
            || cfg.password.as_ref().is_some_and(|s| s.len() > 65535)
            || (cfg.password.is_some() && cfg.username.is_none())
        {
            bail!("MQTT client ID and credentials must fit the protocol limits; a password needs a username");
        }
        if !cfg.status_topic.is_empty()
            && (cfg.status_topic.len() > 1024
                || cfg.status_topic.contains(['+', '#', '\0'])
                || cfg.birth_payload.len() > 16 * 1024
                || cfg.will_payload.len() > 16 * 1024)
        {
            bail!(
                "MQTT status needs a literal topic (up to 1024 bytes) and payloads up to 16 KiB; leave the topic empty to disable it"
            );
        }
        if cfg.trigger_topics.len() > 64 || cfg.trigger_topics.iter().any(|f| !triggers::valid_filter(f)) {
            bail!("Trigger topics must be valid MQTT topic filters (at most 64)");
        }
        ServiceDef::new("mqtt_client", "test_connection")
            .name("Test connection")
            .description("Check broker authentication, subscriptions and a ping reply without sending device commands.")
            .response(ResponseSupport::Optional)
            .register()?;
        let status = Entity::register(
            EntityDescription::new("sensor", CONNECTION_ID).name("MQTT connection").diagnostic(),
            "installed",
            json!({}),
        )?;
        let mut me = Mqtt {
            cfg,
            status,
            auth_failed: false,
            conn: None,
            ents: BTreeMap::new(),
            next_entity_instance: 0,
            config_topics: BTreeMap::new(),
            envelopes: BTreeMap::new(),
            automation_topics: BTreeMap::new(),
            routes: BTreeMap::new(),
            device_triggers: BTreeMap::new(),
            trigger_devices: BTreeMap::new(),
            warned_triggers: BTreeSet::new(),
            subscribed: BTreeMap::new(),
            last_ping: 0,
            retry_at: 0,
        };
        runewatt_plugin_sdk::events::subscribe("runewatt_mqtt_topics")?;
        runewatt_plugin_sdk::events::fire("mqtt_client_subscription_request", &json!({}))?;
        if let Err(e) = me.open().and_then(|()| me.drain()) {
            me.on_disconnect(&e);
        }
        timers::every("poll", Duration::from_secs(1))?;
        Ok(me)
    }

    fn on_timer(&mut self, _timer: &str) -> Result<()> {
        let now = timers::now_ms();
        if self.conn.is_none() {
            if now >= self.retry_at
                && let Err(e) = self.open()
            {
                self.on_disconnect(&e);
            }
            return Ok(());
        }
        if let Err(e) = self.drain() {
            self.on_disconnect(&e);
            return Ok(());
        }
        for e in self.ents.values_mut() {
            e.advance(timers::now_ms())?;
        }
        if now.saturating_sub(self.last_ping) >= (KEEPALIVE as u64 / 2) * 1000 {
            self.last_ping = now;
            if let Err(e) = self.ping() {
                self.on_disconnect(&e);
            }
        }
        Ok(())
    }

    fn on_event(&mut self, event: Event) -> Result<()> {
        if event.event_type != "runewatt_mqtt_topics" {
            return Ok(());
        }
        let source = s(&event.data, "source")
            .filter(|s| matches!(*s, "automation" | "script"))
            .ok_or("invalid MQTT subscription source")?;
        let topics = event.data["topics"].as_array().ok_or("MQTT topics must be a list")?;
        if topics.len() > 256 || topics.iter().any(|t| t.as_str().is_none_or(|s| !triggers::valid_filter(s))) {
            bail!("automations need at most 256 valid MQTT topic filters per source");
        }
        let mut topics: BTreeMap<String, u8> =
            topics.iter().filter_map(Value::as_str).map(|t| (t.to_string(), 0)).collect();
        if let Some(subscriptions) = event.data.get("subscriptions") {
            let subscriptions = subscriptions.as_object().ok_or("MQTT subscriptions must be an object")?;
            if subscriptions.len() != topics.len() || subscriptions.keys().any(|t| !topics.contains_key(t)) {
                bail!("MQTT subscription levels must match the topic list");
            }
            for (topic, value) in subscriptions {
                let level = value.as_u64().filter(|q| *q <= 2).ok_or("MQTT QoS must be 0, 1 or 2")?;
                topics.insert(topic.clone(), level as u8);
            }
        }
        self.automation_topics.insert(source.into(), topics);
        let result = self.reconcile_subscriptions();
        if let Err(e) = &result {
            self.on_disconnect(e);
        }
        result
    }

    fn shutdown(&mut self) {
        self.close_connection();
    }

    fn on_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        if call.is("mqtt_client", "test_connection") {
            let result = self.test_connection();
            if let Err(e) = &result {
                self.on_disconnect(e);
            }
            return result.map(|()| Some(json!({"connected":true})));
        }
        self.handle_service_call(call)
    }
}

impl Mqtt {
    fn ping(&mut self) -> Result<()> {
        let c = self.conn.as_mut().ok_or("not connected to the MQTT broker")?;
        if c.ping_since.is_none() {
            c.conn.write(&proto::pingreq())?;
            c.ping_since = Some(timers::now_ms());
        }
        Ok(())
    }

    fn test_connection(&mut self) -> Result<()> {
        if self.conn.is_none() {
            self.open()?;
        }
        self.drain()?;
        self.status.set("installed", json!({}))?;
        self.ping()?;
        let deadline = Instant::now() + IO;
        // Discovery received during a read can create more subscriptions. Let their
        // acknowledgments settle too, within the same deadline and a bounded work budget.
        for _ in 0..8 {
            self.drain_wait(deadline.saturating_duration_since(Instant::now()))?;
            let c = self.conn.as_ref().ok_or("not connected to the MQTT broker")?;
            if c.ping_since.is_none() && c.pending.is_empty() && c.birth_sent {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        bail!("MQTT broker has not answered the connection test or acknowledged subscriptions")
    }

    fn reconcile_subscriptions(&mut self) -> Result<()> {
        let pre = &self.cfg.discovery_prefix;
        let mut wanted = BTreeMap::from([(format!("{pre}/+/+/config"), 0), (format!("{pre}/+/+/+/config"), 0)]);
        for topic in &self.cfg.trigger_topics {
            wanted.entry(topic.clone()).or_insert(0);
        }
        for (topic, qos) in self.automation_topics.values().flat_map(|topics| topics.iter()) {
            let level = wanted.entry(topic.clone()).or_insert(0);
            *level = (*level).max(*qos);
        }
        for (topic, routes) in &self.routes {
            let level = routes
                .iter()
                .filter_map(|(uid, _, _)| self.ents.get(uid))
                .map(|e| qos(&e.cfg).unwrap_or(0))
                .max()
                .unwrap_or(0);
            let entry = wanted.entry(topic.clone()).or_insert(0);
            *entry = (*entry).max(level);
        }
        for config in self.device_triggers.values() {
            if let Some(topic) = s(config, "topic") {
                let entry = wanted.entry(topic.to_string()).or_insert(0);
                *entry = (*entry).max(qos(config)?);
            }
        }
        let obsolete: Vec<_> = self.subscribed.keys().filter(|t| !wanted.contains_key(*t)).cloned().collect();
        if let Some(c) = self.conn.as_mut() {
            for chunk in obsolete.chunks(16) {
                let id = c.packet_id()?;
                // Same MQTT string encoding as SUBSCRIBE, without a requested QoS byte.
                let mut body = id.to_be_bytes().to_vec();
                for topic in chunk {
                    body.extend((topic.len() as u16).to_be_bytes());
                    body.extend(topic.as_bytes());
                }
                c.conn.write(&proto::packet(0xa2, body))?;
                c.pending.insert(id, (vec![], timers::now_ms()));
            }
        }
        for topic in obsolete {
            self.subscribed.remove(&topic);
        }
        self.subscribe(wanted)
    }

    fn close_connection(&mut self) {
        if let Some(c) = self.conn.take() {
            let offline = self.cfg.status_topic.is_empty()
                || c.conn
                    .write(&proto::publish(
                        &self.cfg.status_topic,
                        self.cfg.will_payload.as_bytes(),
                        self.cfg.status_retain,
                    ))
                    .is_ok();
            // If publishing failed, close without DISCONNECT so the broker still sends the will.
            if offline {
                let _ = c.conn.write(&[0xe0, 0]);
            }
        }
    }

    fn handle_service_call(&mut self, call: ServiceCall) -> Result<Option<Value>> {
        let targets: Vec<String> =
            self.ents.iter().filter(|(_, e)| call.entity_ids.contains(&e.entity.id)).map(|(k, _)| k.clone()).collect();
        if targets.is_empty() {
            return Err(call.unsupported());
        }
        if targets.iter().any(|uid| !self.config_topics.values().any(|active| active == uid)) {
            bail!("MQTT discovery migration is in progress; wait for the replacement configuration");
        }
        if call.is("camera", "stream_source") {
            if targets.len() != 1 || self.ents[&targets[0]].component != "camera" {
                bail!("Choose one camera");
            }
            return Ok(Some(json!({"snapshot_content":true})));
        }
        if matches!(call.domain.as_str(), "image" | "camera")
            && matches!(call.service.as_str(), "content_source" | "content_chunk")
        {
            if targets.len() != 1 {
                bail!("Choose one image");
            }
            let e = &self.ents[&targets[0]];
            if e.component != call.domain || !e.available() || self.conn.is_none() {
                bail!("Image is unavailable");
            }
            return Ok(Some(images::read(
                e.picture.as_ref().ok_or("No image has arrived yet")?,
                &call.service,
                &call.data,
            )?));
        }
        if call.is("infrared", "get_signal") {
            if targets.len() != 1 {
                bail!("Choose one infrared receiver");
            }
            let e = &self.ents[&targets[0]];
            if e.component != "infrared" || !infrared::receiver(&e.cfg) || !e.available() {
                bail!("Choose an available infrared receiver");
            }
            if call.data.as_object().is_none_or(|d| {
                d.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "entity_id" | "device_id" | "area_id" | "floor_id" | "label_id" | "received_at"
                    )
                })
            }) {
                bail!("Unsupported signal query field");
            }
            if call.data.get("received_at").is_some_and(|v| !v.is_string()) {
                bail!("received_at must be a capture timestamp");
            }
            return Ok(Some(infrared::last(&e.values, s(&call.data, "received_at"))?));
        }
        let deadline = Instant::now() + IO;
        let plans = targets
            .iter()
            .map(|uid| {
                let e = &self.ents[uid];
                if e.component != call.domain {
                    return Err(call.unsupported());
                }
                if e.component == "vacuum"
                    && call.service == "clean_segments"
                    && (!e.available() || e.role_value("state").is_none_or(|s| s == "unknown"))
                {
                    bail!("Wait for an available vacuum report before cleaning rooms");
                }
                if matches!(e.component.as_str(), "update" | "infrared") && !e.available() {
                    bail!("Device is unavailable");
                }
                let plan = match e.component.as_str() {
                    "light" => light::command(&e.cfg, &e.values, &call.service, &call.data),
                    "fan" => fan::command(&e.cfg, &e.values, &call.service, &call.data),
                    "humidifier" => humidifier::command(&e.cfg, &e.values, &call.service, &call.data, &e.entity.id),
                    "water_heater" => water_heater::command(&e.cfg, &e.values, &call.service, &call.data, &e.entity.id),
                    "siren" => siren::command(&e.cfg, &e.values, &call.service, &call.data, &e.entity.id),
                    "infrared" => infrared::command(&e.cfg, &call.service, &call.data, &e.entity.id),
                    "update" => update::command(&e.cfg, &e.values, &call.service, &call.data),
                    "lawn_mower" => mower::command(&e.cfg, &call.service, &call.data, &e.entity.id),
                    "scene" | "notify" => {
                        actions::command(&e.component, &e.cfg, &call.service, &call.data, &e.entity.id)
                    }
                    "date" | "time" | "datetime" => {
                        temporal::command(&e.component, &e.cfg, &call.service, &call.data, &e.entity.id)
                    }
                    "vacuum" => vacuum::command(&e.cfg, &e.values, &call.service, &call.data, &e.entity.id),
                    "cover" => cover::command(&e.cfg, &e.values, &call.service, &call.data, &e.entity.id),
                    "valve" => valve::command(&e.cfg, &e.values, &call.service, &call.data, &e.entity.id),
                    "lock" => lock::command(&e.cfg, &e.values, &call.service, &call.data),
                    "alarm_control_panel" => alarm::command(&e.cfg, &call.service, &call.data, &e.entity.id),
                    "switch" | "button" => {
                        switch::command(&e.cfg, &e.values, &call.service, &call.data, e.component == "button")
                    }
                    "climate" => climate::command(&e.cfg, &e.values, &call.service, &call.data),
                    "number" | "select" | "text" => {
                        value_control::command(&e.component, &e.cfg, &call.service, &call.data)
                    }
                    _ => return Err(call.unsupported()),
                };
                plan.map(|plan| (uid.clone(), e.cfg.clone(), e.values.clone(), plan))
            })
            .collect::<Result<Vec<_>>>()?;
        for (uid, cfg, before, plan) in plans {
            for (topic, payload) in plan.messages {
                if self.ents.get(&uid).is_none_or(|e| e.cfg != cfg || !e.values.same_lifetime(&before)) {
                    bail!("MQTT device configuration changed; no further commands sent");
                }
                if call.domain == "vacuum"
                    && call.service == "clean_segments"
                    && self.ents.get(&uid).is_none_or(|e| {
                        !e.available()
                            || e.role_value("state").is_none_or(|s| s == "unknown")
                            || !e.values.unchanged("segments", &before)
                    })
                {
                    bail!("Vacuum map changed; no further room-cleaning commands sent");
                }
                if call.domain == "update"
                    && self.ents.get(&uid).is_none_or(|e| {
                        !e.available()
                            || ["installed_version", "latest_version", "in_progress"]
                                .iter()
                                .any(|k| !e.values.unchanged(k, &before))
                    })
                {
                    bail!("Update report changed; no further install commands sent");
                }
                self.publish_retained(&topic, &payload, qos(&cfg)?, cfg["retain"] == true, deadline)?;
            }
            if let Some(e) = self.ents.get_mut(&uid).filter(|e| e.cfg == cfg && e.values.same_lifetime(&before)) {
                if e.component == "update" && call.service != "install" {
                    let mut next = e.values.clone();
                    for (role, value) in &plan.updates {
                        next.insert(role.clone(), value.clone());
                    }
                    // A skip is acknowledged only once its preference is durable.
                    update::save(&self.cfg, &uid, &e.cfg, &next)?;
                }
                let has_estimates = !plan.updates.is_empty();
                for (role, value) in plan.updates {
                    if e.values.unchanged(&role, &before) {
                        e.values.insert(role, value);
                    }
                }
                if e.component == "update" {
                    update::reconcile(&mut e.values);
                    e.persist_update(&self.cfg, &uid);
                }
                if e.component == "lawn_mower" {
                    e.persist_mower(&self.cfg, &uid);
                }
                if has_estimates {
                    e.persist_control(&self.cfg, &uid);
                }
                if actions::owns(&e.component) {
                    e.values.insert("state".into(), actions::recorded(&e.values)?);
                    match actions::save(&self.cfg, &uid, &e.cfg, &e.values) {
                        Ok(()) => e.event_storage_error = None,
                        Err(error) => {
                            if e.event_storage_error.is_none() {
                                warn!("cannot persist MQTT action {uid}: {error}");
                            }
                            e.event_storage_error = Some("Action was sent, but timestamp persistence failed.");
                        }
                    }
                }
                e.render()?;
            }
        }
        Ok(None)
    }
}

fn control_command(template: Option<&str>, value: &str) -> Result<String> {
    control_command_input(template, value, "value")
}

fn control_command_input(template: Option<&str>, value: &str, input: &str) -> Result<String> {
    match template {
        Some(t) => tpl::render_input(t, value, input)
            .ok_or_else(|| Error::invalid("unsupported or invalid MQTT command template; nothing was sent")),
        None => Ok(value.to_string()),
    }
}

fn valid_control(component: &str, cfg: &Value) -> bool {
    if !groups::valid(cfg) {
        return false;
    }
    if cfg.get("device").is_some_and(|d| devices::parse(d).is_none()) {
        return false;
    }
    if cfg.as_object().is_some_and(|m| m.iter().any(|(k, v)| k.ends_with("template") && !v.is_string()))
        || cfg["availability"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|a| a.get("value_template").is_some_and(|v| !v.is_string()))
    {
        return false;
    }
    if cfg.get("json_attributes_topic").is_some_and(|v| v.as_str().is_none_or(|s| !triggers::valid_filter(s)))
        || cfg.get("json_attributes_template").is_some_and(|v| !v.is_string())
        || ["expire_after", "off_delay"]
            .iter()
            .any(|key| cfg.get(key).is_some_and(|v| v.as_u64().and_then(|s| s.checked_mul(1000)).is_none()))
    {
        return false;
    }
    if component == "camera" {
        return images::camera_valid(cfg);
    }
    if component == "image" {
        return images::valid(cfg);
    }
    if component == "infrared" {
        return infrared::valid(cfg);
    }
    if component == "update" {
        return update::valid(cfg);
    }
    if component == "tag" {
        return tag::valid(cfg);
    }
    if component == "lawn_mower" {
        return mower::valid(cfg);
    }
    if actions::owns(component) {
        return actions::valid(component, cfg);
    }
    if matches!(component, "date" | "time" | "datetime") {
        return temporal::valid(component, cfg);
    }
    if component == "sensor" {
        return sensor::valid(cfg);
    }
    if component == "event" {
        return event::valid(cfg);
    }
    if component == "lock" {
        return lock::valid(cfg);
    }
    if component == "device_tracker" {
        return tracker::valid(cfg);
    }
    if component == "alarm_control_panel" {
        return alarm::valid(cfg);
    }
    if matches!(component, "switch" | "button") {
        return switch::valid(cfg, component == "button");
    }
    if component == "climate" {
        return climate::valid(cfg);
    }
    if component == "valve" {
        return valve::valid(cfg);
    }
    if component == "cover" {
        return cover::valid(cfg);
    }
    if component == "vacuum" {
        return vacuum::valid(cfg);
    }
    if component == "siren" {
        return siren::valid(cfg);
    }
    if component == "water_heater" {
        return water_heater::valid(cfg);
    }
    if component == "humidifier" {
        return humidifier::valid(cfg);
    }
    if component == "fan" {
        return fan::valid(cfg);
    }
    if component == "light" {
        return light::valid(cfg);
    }
    if !matches!(component, "number" | "select" | "text") {
        return true;
    }
    if s(cfg, "command_topic").is_none_or(|t| t.is_empty() || t.len() > 65535 || t.contains(['+', '#', '\0']))
        || cfg.get("state_topic").is_some_and(|v| v.as_str().is_none_or(|s| !triggers::valid_filter(s)))
        || ["optimistic", "retain"].iter().any(|k| cfg.get(*k).is_some_and(|v| !v.is_boolean()))
    {
        return false;
    }
    match component {
        "number" => {
            let min = cfg["min"].as_f64().unwrap_or(1.0);
            let max = cfg["max"].as_f64().unwrap_or(100.0);
            let step = cfg["step"].as_f64().unwrap_or(1.0);
            ["min", "max", "step"].iter().all(|k| cfg.get(k).is_none_or(Value::is_number)) && min <= max && step > 0.0
        }
        "select" => cfg["options"].as_array().is_some_and(|options| {
            !options.is_empty()
                && options.len() <= 256
                && options.iter().all(|v| v.as_str().is_some_and(|s| s.chars().count() <= 255))
                && options.iter().filter_map(Value::as_str).collect::<BTreeSet<_>>().len() == options.len()
        }),
        _ => {
            let min = cfg["min"].as_u64().unwrap_or(0);
            let max = cfg["max"].as_u64().unwrap_or(255);
            ["min", "max"].iter().all(|k| cfg.get(k).is_none_or(Value::is_u64))
                && min <= max
                && max <= 255
                && cfg
                    .get("pattern")
                    .is_none_or(|p| p.as_str().is_some_and(|s| s.len() <= 1024 && regex_lite::Regex::new(s).is_ok()))
        }
    }
}

export_plugin!(Mqtt);
