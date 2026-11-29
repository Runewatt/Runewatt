//! Device simulators used by the tests. Each is Clone over shared state so a
//! test can keep a handle and assert on what the plugin did to the device.
pub mod awair;
pub mod bthome;
pub mod caseta;
pub mod ecobee;
pub mod esphome;
pub mod govee;
pub mod homekit;
pub mod hue;
pub mod iaqualink;
pub mod jvc;
pub mod knx;
pub mod lifx;
pub mod matter;
pub mod mqtt;
pub mod musiccast;
pub mod powerview;
pub mod roku;
pub mod samsung;
pub mod smartthings;
pub mod sonos;
pub mod switchbot;
pub mod wiz;
pub mod wled;
pub mod wsserver;
pub mod yeelight;
pub mod zwave;
