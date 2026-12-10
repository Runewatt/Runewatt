//! The plugin harness tests, as one test binary: each file used to be its own binary, and
//! linking 43 of them took most of CI's build time.
//!
//! One plugin: `cargo test -p runewatt-plugin-harness --test plugins hue::`.

mod awair;
mod bacnet;
mod ble_sensors;
mod bravia;
mod bthome;
mod consoles;
mod contract;
mod dropbox;
mod ecobee;
mod esphome;
mod google_drive;
mod govee;
mod hello;
mod heos;
mod homekit;
mod homekit_bridge;
mod hosted;
mod hue;
mod iaqualink;
mod ipp;
mod ir;
mod jvc_projector;
mod kasa;
mod knx;
mod lan_safety;
mod lifx;
mod lutron;
mod matter;
mod modbus;
mod mqtt;
mod musiccast;
mod nanoleaf;
mod nut;
mod onedrive;
mod onvif;
mod powerview;
mod roku;
mod rtsp_camera;
mod samsung_tv;
mod sftp;
mod shelly;
mod smartthings;
mod sofabaton;
mod sonos;
mod switchbot;
mod tasmota;
mod tuya;
mod virtual_thermostat;
mod webos;
mod wiz;
mod wled;
mod yeelight;
mod zwave_js;
