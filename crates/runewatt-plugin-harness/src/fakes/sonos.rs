//! Simulated Sonos player (UPnP SOAP subset on port 1400).

use runewatt_lan::SsdpResponse;
use runewatt_lan::{FakeHttp, Req, Resp};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct State {
    pub ip: String,
    pub room: String,
    pub udn: String,
    pub transport: String,
    pub volume: u8,
    pub mute: bool,
    pub track: Option<(String, String, String)>,
    /// Group members reject transport commands (UPnP 800).
    pub is_member: bool,
    /// A home theater satellite (a sub, a surround): every transport and volume request gets a
    /// bare HTTP 500, as a real one answers.
    pub satellite: bool,
    /// The household's ZoneGroupState (unescaped XML) this player reports, if any.
    pub zones: Option<String>,
    pub actions: Vec<String>,
}

#[derive(Clone)]
pub struct Player(pub Arc<Mutex<State>>);

impl Player {
    pub fn new(ip: &str, room: &str, udn: &str) -> Self {
        Player(Arc::new(Mutex::new(State {
            ip: ip.into(),
            room: room.into(),
            udn: udn.into(),
            transport: "STOPPED".into(),
            volume: 20,
            mute: false,
            track: None,
            is_member: false,
            satellite: false,
            zones: None,
            actions: vec![],
        })))
    }
    pub fn playing(self, title: &str, artist: &str, album: &str) -> Self {
        {
            let mut s = self.0.lock().unwrap();
            s.transport = "PLAYING".into();
            s.track = Some((title.into(), artist.into(), album.into()));
        }
        self
    }
    pub fn satellite(self) -> Self {
        self.0.lock().unwrap().satellite = true;
        self
    }
    pub fn zones(self, state: &str) -> Self {
        self.0.lock().unwrap().zones = Some(state.into());
        self
    }
    pub fn state(&self) -> State {
        self.0.lock().unwrap().clone()
    }
    pub fn ssdp(&self) -> SsdpResponse {
        let s = self.state();
        SsdpResponse {
            address: s.ip.clone(),
            location: format!("http://{}:1400/xml/device_description.xml", s.ip),
            search_target: "urn:schemas-upnp-org:device:ZonePlayer:1".into(),
            usn: format!("uuid:{}::urn:schemas-upnp-org:device:ZonePlayer:1", s.udn),
            server: Some("Linux UPnP/1.0 Sonos/80.1-55240 (ZPS40)".into()),
            headers: vec![],
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn envelope(action: &str, service: &str, inner: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action}Response xmlns:u="{service}">{inner}</u:{action}Response></s:Body></s:Envelope>"#
    )
}

fn fault(code: u32) -> Resp {
    let mut r = Resp::xml(&format!(
        r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail><UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>{code}</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>"#
    ));
    r.status = 500;
    r
}

fn arg<'a>(body: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let start = body.find(&open)? + open.len();
    let end = body[start..].find(&format!("</{tag}>"))? + start;
    Some(&body[start..end])
}

impl FakeHttp for Player {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.0.lock().unwrap();
        if r.is("GET", "/xml/device_description.xml") {
            return Resp::xml(&format!(
                r#"<?xml version="1.0" encoding="utf-8"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device><deviceType>urn:schemas-upnp-org:device:ZonePlayer:1</deviceType><friendlyName>{ip} - Sonos Era 100</friendlyName><manufacturer>Sonos, Inc.</manufacturer><modelName>Sonos Era 100</modelName><softwareVersion>80.1-55240</softwareVersion><roomName>{room}</roomName><UDN>uuid:{udn}</UDN></device></root>"#,
                ip = s.ip,
                room = esc(&s.room),
                udn = s.udn
            ));
        }
        if r.method != "POST" || r.header("content-type").is_none_or(|c| !c.starts_with("text/xml")) {
            return Resp::not_found();
        }
        let Some(sa) = r.header("soapaction").map(|v| v.trim_matches('"').to_string()) else {
            return fault(401);
        };
        let (service, action) = sa.split_once('#').unwrap_or(("", ""));
        let body = r.text();
        if r.path == "/ZoneGroupTopology/Control" {
            return match (&s.zones, action) {
                (Some(z), "GetZoneGroupState") if service == "urn:schemas-upnp-org:service:ZoneGroupTopology:1" => {
                    Resp::xml(&envelope(action, service, &format!("<ZoneGroupState>{}</ZoneGroupState>", esc(z))))
                }
                _ => fault(401),
            };
        }
        if s.satellite {
            let mut r = Resp::xml("");
            r.status = 500;
            return r;
        }
        if arg(&body, "InstanceID") != Some("0") || !body.contains(&format!("<u:{action} xmlns:u=\"{service}\">")) {
            return fault(402);
        }
        let path_ok = match r.path.as_str() {
            "/MediaRenderer/AVTransport/Control" => service == "urn:schemas-upnp-org:service:AVTransport:1",
            "/MediaRenderer/RenderingControl/Control" => service == "urn:schemas-upnp-org:service:RenderingControl:1",
            _ => false,
        };
        if !path_ok {
            return fault(401);
        }
        let transport_cmd = matches!(action, "Play" | "Pause" | "Stop" | "Next" | "Previous");
        if transport_cmd {
            s.actions.push(action.to_string());
            if s.is_member {
                return fault(800);
            }
        }
        let inner = match action {
            "GetTransportInfo" => format!(
                "<CurrentTransportState>{}</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus><CurrentSpeed>1</CurrentSpeed>",
                s.transport
            ),
            "GetPositionInfo" => {
                let meta = match &s.track {
                    Some((t, a, al)) => esc(&format!(
                        r#"<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/"><item id="-1" parentID="-1"><res duration="0:03:30"></res><upnp:albumArtURI>/getaa?s=1&amp;u=x-sonos-spotify%3a1</upnp:albumArtURI><dc:title>{}</dc:title><upnp:class>object.item.audioItem.musicTrack</upnp:class><dc:creator>{}</dc:creator><upnp:album>{}</upnp:album></item></DIDL-Lite>"#,
                        esc(t),
                        esc(a),
                        esc(al)
                    )),
                    None => String::new(),
                };
                format!(
                    "<Track>1</Track><TrackDuration>0:03:30</TrackDuration><TrackMetaData>{meta}</TrackMetaData><TrackURI></TrackURI><RelTime>0:01:05</RelTime>"
                )
            }
            "GetVolume" => format!("<CurrentVolume>{}</CurrentVolume>", s.volume),
            "GetMute" => format!("<CurrentMute>{}</CurrentMute>", if s.mute { 1 } else { 0 }),
            "SetVolume" => {
                let Some(v) = arg(&body, "DesiredVolume").and_then(|v| v.parse::<u8>().ok()).filter(|v| *v <= 100)
                else {
                    return fault(402);
                };
                s.volume = v;
                String::new()
            }
            "SetMute" => {
                s.mute = arg(&body, "DesiredMute") == Some("1");
                String::new()
            }
            "Play" => {
                if s.track.is_none() {
                    return fault(701);
                }
                s.transport = "PLAYING".into();
                String::new()
            }
            "Pause" => {
                s.transport = "PAUSED_PLAYBACK".into();
                String::new()
            }
            "Stop" => {
                s.transport = "STOPPED".into();
                String::new()
            }
            "Next" | "Previous" => {
                if let Some(t) = s.track.as_mut() {
                    t.0 = format!("{} ({action})", t.0);
                }
                String::new()
            }
            _ => return fault(401),
        };
        Resp::xml(&envelope(action, service, &inner))
    }
}
