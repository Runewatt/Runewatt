//! An ONVIF camera: SOAP 1.2 on `/onvif/device_service`, `/onvif/Media`, `/onvif/PTZ` and
//! `/onvif/Events` (PullPoint subscriptions at `/onvif/Subscription?Idx=n`, with a reference
//! parameter that must come back as a header),
//! checking each request's WS-Security password digest against its own clock (which is
//! set far from the harness's, as a camera's often is, so a client must take the camera's
//! time from `GetSystemDateAndTime`). The addresses it hands out name another host, as a
//! camera behind NAT or with a stale idea of its address does.

use super::wsserver::b64;
use runewatt_lan::{FakeHttp, FakeNet, Req, Resp};
use sha1::{Digest, Sha1};
use std::sync::{Arc, Mutex, MutexGuard};

/// WS-Discovery's port.
pub const DISCOVERY_PORT: u16 = 3702;

/// The camera's clock: 2026-11-29T08:53:20Z, whatever the harness's says.
pub const CAMERA_TIME: i64 = 1_795_942_400;

#[derive(Debug, Clone)]
pub struct Profile {
    pub token: String,
    pub name: String,
    pub encoding: String,
    pub width: u32,
    pub height: u32,
    pub ptz: bool,
}

#[derive(Debug, Clone)]
pub struct State {
    pub user: String,
    pub password: String,
    pub manufacturer: String,
    pub model: String,
    pub serial: String,
    pub profiles: Vec<Profile>,
    pub ptz: bool,
    pub presets: Vec<(String, String)>,
    /// The host the camera names in the addresses it gives.
    pub says_host: String,
    pub offline: bool,
    /// Every action asked, in order.
    pub calls: Vec<String>,
    pub refused: u32,
    /// PTZ requests: `ContinuousMove -0.5 0 0`, `Stop`, `GotoPreset 2`.
    pub moves: Vec<String>,
    /// Whether it has an event service.
    pub events: bool,
    /// Motion now: sent as `Initialized` when subscribing.
    pub motion: bool,
    /// Notifications waiting for the next pull.
    pub queue: Vec<String>,
    /// Subscriptions made, and the one that's live.
    pub subscriptions: u32,
    pub active: Option<u32>,
    pub renewals: u32,
    pub unsubscribed: u32,
    /// Its WS-Discovery endpoint id, and the port its device service address names.
    pub endpoint: String,
    pub service_port: Option<u16>,
    pub probes: u32,
}

const HIK_SOURCE: &[(&str, &str)] = &[
    ("VideoSourceConfigurationToken", "VideoSourceToken"),
    ("VideoAnalyticsConfigurationToken", "VideoAnalyticsToken"),
    ("Rule", "MyMotionDetectorRule"),
];

fn note(topic: &str, op: &str, source: &[(&str, &str)], data: &[(&str, &str)]) -> String {
    let items = |v: &[(&str, &str)]| -> String {
        v.iter().map(|(n, v)| format!(r#"<tt:SimpleItem Name="{n}" Value="{v}"/>"#)).collect()
    };
    format!(
        r#"<wsnt:NotificationMessage><wsnt:Topic Dialect="http://www.onvif.org/ver10/tev/topicExpression/ConcreteSet">{topic}</wsnt:Topic><wsnt:Message><tt:Message UtcTime="2026-11-29T08:53:20Z" PropertyOperation="{op}"><tt:Source>{}</tt:Source><tt:Data>{}</tt:Data></tt:Message></wsnt:Message></wsnt:NotificationMessage>"#,
        items(source),
        items(data)
    )
}

#[derive(Clone)]
pub struct Camera(pub Arc<Mutex<State>>);

fn profile(token: &str, name: &str, encoding: &str, width: u32, height: u32, ptz: bool) -> Profile {
    Profile { token: token.into(), name: name.into(), encoding: encoding.into(), width, height, ptz }
}

impl Camera {
    /// A pan-tilt camera with a main stream, a sub-stream and an MJPEG one.
    pub fn ptz(serial: &str) -> Self {
        Camera(Arc::new(Mutex::new(State {
            user: "admin".into(),
            password: "pa55word".into(),
            manufacturer: "HIKVISION".into(),
            model: "DS-2DE2A404IW-DE3".into(),
            serial: serial.into(),
            profiles: vec![
                profile("Profile_1", "mainStream", "H264", 2560, 1440, true),
                profile("Profile_2", "subStream", "H265", 640, 360, true),
                profile("Profile_3", "thirdStream", "JPEG", 640, 360, false),
            ],
            ptz: true,
            presets: vec![("1".into(), "Home".into()), ("2".into(), "Driveway".into())],
            says_host: "10.0.0.5".into(),
            offline: false,
            calls: vec![],
            refused: 0,
            moves: vec![],
            events: true,
            motion: false,
            queue: vec![],
            subscriptions: 0,
            active: None,
            renewals: 0,
            unsubscribed: 0,
            endpoint: format!("urn:uuid:camera-{}", serial.to_ascii_lowercase()),
            service_port: None,
            probes: 0,
        })))
    }

    /// On the network at `ip`: its SOAP services, and answering WS-Discovery probes.
    pub fn on(&self, net: FakeNet, ip: &str) -> FakeNet {
        let c = self.clone();
        net.http(ip, self.clone()).udp(ip, DISCOVERY_PORT, move |d: &[u8]| c.probe(d))
    }

    fn probe(&self, d: &[u8]) -> Vec<Vec<u8>> {
        let mut s = self.state();
        let req = String::from_utf8_lossy(d);
        if s.offline || !req.contains("discovery/Probe") || !req.contains("NetworkVideoTransmitter") {
            return vec![];
        }
        s.probes += 1;
        let port = s.service_port.map(|p| format!(":{p}")).unwrap_or_default();
        let id = req.split("<a:MessageID>").nth(1).and_then(|r| r.split('<').next()).unwrap_or("");
        vec![format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><SOAP-ENV:Envelope xmlns:SOAP-ENV="http://www.w3.org/2003/05/soap-envelope" xmlns:wsadis="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl" xmlns:tds="http://www.onvif.org/ver10/device/wsdl"><SOAP-ENV:Header><wsadis:RelatesTo>{id}</wsadis:RelatesTo><wsadis:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/ProbeMatches</wsadis:Action></SOAP-ENV:Header><SOAP-ENV:Body><d:ProbeMatches><d:ProbeMatch><wsadis:EndpointReference><wsadis:Address>{}</wsadis:Address></wsadis:EndpointReference><d:Types>dn:NetworkVideoTransmitter tds:Device</d:Types><d:Scopes>onvif://www.onvif.org/type/video_encoder onvif://www.onvif.org/hardware/{}</d:Scopes><d:XAddrs>http://{}{port}/onvif/device_service</d:XAddrs><d:MetadataVersion>1</d:MetadataVersion></d:ProbeMatch></d:ProbeMatches></SOAP-ENV:Body></SOAP-ENV:Envelope>"#,
            s.endpoint, s.model, s.says_host
        )
        .into_bytes()]
    }

    /// A notification, delivered at the next pull if there's a subscription.
    pub fn event(&self, topic: &str, source: &[(&str, &str)], data: &[(&str, &str)]) {
        let mut s = self.state();
        if s.active.is_some() {
            s.queue.push(note(topic, "Changed", source, data));
        }
    }

    /// Motion starts or stops, as a Hikvision camera says it.
    pub fn motion(&self, on: bool) {
        self.state().motion = on;
        let v = if on { "true" } else { "false" };
        self.event("tns1:RuleEngine/CellMotionDetector/Motion", HIK_SOURCE, &[("IsMotion", v)]);
    }

    /// A restart: its subscriptions are gone.
    pub fn forget_subscriptions(&self) {
        let mut s = self.state();
        s.active = None;
        s.queue.clear();
    }

    /// A fixed camera with one stream.
    pub fn fixed(serial: &str) -> Self {
        let c = Self::ptz(serial);
        {
            let mut s = c.state();
            s.manufacturer = "Amcrest".into();
            s.model = "IP5M-T1179E".into();
            s.profiles = vec![profile("MediaProfile000", "MainStream", "H264", 2592, 1944, false)];
            s.ptz = false;
            s.presets = vec![];
            s.events = false;
        }
        c
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = vec![];
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.trim().bytes().filter(|c| *c != b'=') {
        acc = acc << 6 | T.iter().position(|t| *t == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Text between `<…tag…>` and its end, whatever the prefix.
fn inner<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let mut at = 0;
    while let Some(i) = xml[at..].find('<') {
        let start = at + i + 1;
        let after = &xml[start..];
        let end = after.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
        let name = &after[..end];
        let close = after.find('>')?;
        at = start + close + 1;
        if name.rsplit(':').next() == Some(tag) && !name.starts_with('/') {
            let body = &xml[at..];
            return Some(&body[..body.find(&format!("</{name}>"))?]);
        }
    }
    None
}

/// `YYYY-MM-DDThh:mm:ssZ` to Unix seconds.
fn parse_time(t: &str) -> Option<i64> {
    let n = |a: usize, b: usize| t.get(a..b)?.parse::<i64>().ok();
    let (y, m, d, h, mi, s) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + s)
}

fn envelope(body: &str) -> Resp {
    let mut r = Resp::xml(&format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><env:Envelope xmlns:env="http://www.w3.org/2003/05/soap-envelope" xmlns:tt="http://www.onvif.org/ver10/schema" xmlns:tds="http://www.onvif.org/ver10/device/wsdl" xmlns:trt="http://www.onvif.org/ver10/media/wsdl" xmlns:tptz="http://www.onvif.org/ver20/ptz/wsdl" xmlns:tev="http://www.onvif.org/ver10/events/wsdl" xmlns:wsnt="http://docs.oasis-open.org/wsn/b-2" xmlns:wsa5="http://www.w3.org/2005/08/addressing" xmlns:tns1="http://www.onvif.org/ver10/topics"><env:Body>{body}</env:Body></env:Envelope>"#
    ));
    r.headers = vec![("Content-Type".into(), "application/soap+xml; charset=utf-8".into())];
    r
}

fn fault(status: u16, code: &str, reason: &str) -> Resp {
    let mut r = envelope(&format!(
        r#"<env:Fault><env:Code><env:Value>env:Sender</env:Value><env:Subcode><env:Value>{code}</env:Value></env:Subcode></env:Code><env:Reason><env:Text xml:lang="en">{reason}</env:Text></env:Reason></env:Fault>"#
    ));
    r.status = status;
    r
}

impl State {
    fn signed_in(&self, body: &str) -> bool {
        let (Some(user), Some(pw), Some(nonce), Some(created)) =
            (inner(body, "Username"), inner(body, "Password"), inner(body, "Nonce"), inner(body, "Created"))
        else {
            return false;
        };
        let Some(n) = b64_decode(nonce) else { return false };
        let mut h = Sha1::new();
        h.update(&n);
        h.update(created.as_bytes());
        h.update(self.password.as_bytes());
        let fresh = parse_time(created).is_some_and(|t| (t - CAMERA_TIME).abs() <= 300);
        user == self.user && pw == b64(&h.finalize()) && fresh
    }

    fn uri(&self, path: &str) -> String {
        format!("http://{}{path}", self.says_host)
    }
}

impl FakeHttp for Camera {
    fn handle(&mut self, r: &Req) -> Resp {
        let mut s = self.state();
        if s.offline {
            return Resp::text(503, "offline");
        }
        let body = String::from_utf8_lossy(&r.body).to_string();
        let Some(inside) = inner(&body, "Body") else { return fault(400, "ter:WellFormed", "No body") };
        let action: String = inside
            .trim_start()
            .trim_start_matches('<')
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == ':')
            .collect();
        let action = action.rsplit(':').next().unwrap_or("").to_string();
        s.calls.push(action.clone());
        if action != "GetSystemDateAndTime" && !s.signed_in(&body) {
            s.refused += 1;
            return fault(400, "ter:NotAuthorized", "Sender not Authorized");
        }
        let token = inner(inside, "ProfileToken").unwrap_or("").to_string();
        let profile = s.profiles.iter().find(|p| p.token == token).cloned();
        match (r.path.as_str(), action.as_str()) {
            ("/onvif/device_service", "GetSystemDateAndTime") => envelope(
                r#"<tds:GetSystemDateAndTimeResponse><tds:SystemDateAndTime><tt:DateTimeType>NTP</tt:DateTimeType><tt:DaylightSavings>false</tt:DaylightSavings><tt:UTCDateTime><tt:Time><tt:Hour>8</tt:Hour><tt:Minute>53</tt:Minute><tt:Second>20</tt:Second></tt:Time><tt:Date><tt:Year>2026</tt:Year><tt:Month>11</tt:Month><tt:Day>29</tt:Day></tt:Date></tt:UTCDateTime></tds:SystemDateAndTime></tds:GetSystemDateAndTimeResponse>"#,
            ),
            ("/onvif/device_service", "GetDeviceInformation") => envelope(&format!(
                "<tds:GetDeviceInformationResponse><tds:Manufacturer>{}</tds:Manufacturer><tds:Model>{}</tds:Model><tds:FirmwareVersion>V5.7.3 build 220112</tds:FirmwareVersion><tds:SerialNumber>{}</tds:SerialNumber><tds:HardwareId>88</tds:HardwareId></tds:GetDeviceInformationResponse>",
                s.manufacturer, s.model, s.serial
            )),
            ("/onvif/device_service", "GetCapabilities") => {
                let ptz = if s.ptz {
                    format!("<tt:PTZ><tt:XAddr>{}</tt:XAddr></tt:PTZ>", s.uri("/onvif/PTZ"))
                } else {
                    String::new()
                };
                let events = if s.events {
                    format!(
                        "<tt:Events><tt:XAddr>{}</tt:XAddr><tt:WSSubscriptionPolicySupport>true</tt:WSSubscriptionPolicySupport><tt:WSPullPointSupport>true</tt:WSPullPointSupport></tt:Events>",
                        s.uri("/onvif/Events")
                    )
                } else {
                    String::new()
                };
                envelope(&format!(
                    "<tds:GetCapabilitiesResponse><tds:Capabilities><tt:Device><tt:XAddr>{}</tt:XAddr></tt:Device>{events}<tt:Media><tt:XAddr>{}</tt:XAddr><tt:StreamingCapabilities><tt:RTP_RTSP_TCP>true</tt:RTP_RTSP_TCP></tt:StreamingCapabilities></tt:Media>{ptz}</tds:Capabilities></tds:GetCapabilitiesResponse>",
                    s.uri("/onvif/device_service"),
                    s.uri("/onvif/Media")
                ))
            }
            ("/onvif/Media", "GetProfiles") => {
                let mut out = String::from("<trt:GetProfilesResponse>");
                for p in &s.profiles {
                    let ptz = if p.ptz {
                        r#"<tt:PTZConfiguration token="PTZToken"><tt:Name>PTZ</tt:Name></tt:PTZConfiguration>"#
                    } else {
                        ""
                    };
                    out.push_str(&format!(
                        r#"<trt:Profiles token="{}" fixed="true"><tt:Name>{}</tt:Name><tt:VideoSourceConfiguration token="VideoSourceToken"><tt:Name>VideoSourceConfig</tt:Name></tt:VideoSourceConfiguration><tt:VideoEncoderConfiguration token="VideoEncoderToken_{}"><tt:Name>VideoEncoder</tt:Name><tt:Encoding>{}</tt:Encoding><tt:Resolution><tt:Width>{}</tt:Width><tt:Height>{}</tt:Height></tt:Resolution></tt:VideoEncoderConfiguration>{ptz}</trt:Profiles>"#,
                        p.token, p.name, p.token, p.encoding, p.width, p.height
                    ));
                }
                out.push_str("</trt:GetProfilesResponse>");
                envelope(&out)
            }
            ("/onvif/Media", "GetStreamUri" | "GetSnapshotUri") => {
                let Some(p) = profile else { return fault(400, "ter:InvalidArgVal", "No such profile") };
                let n = p.token.trim_start_matches(|c: char| !c.is_ascii_digit());
                let uri = if action == "GetStreamUri" {
                    format!(
                        "rtsp://{}:554/Streaming/Channels/{n}01?transportmode=unicast&amp;profile={}",
                        s.says_host, p.token
                    )
                } else {
                    format!("http://{}/onvif-http/snapshot?Profile_{n}", s.says_host)
                };
                envelope(&format!(
                    "<trt:{action}Response><trt:MediaUri><tt:Uri>{uri}</tt:Uri><tt:InvalidAfterConnect>false</tt:InvalidAfterConnect><tt:InvalidAfterReboot>false</tt:InvalidAfterReboot><tt:Timeout>PT60S</tt:Timeout></trt:MediaUri></trt:{action}Response>"
                ))
            }
            ("/onvif/PTZ", _) if s.ptz => {
                if profile.as_ref().is_none_or(|p| !p.ptz) {
                    return fault(400, "ter:InvalidArgVal", "No PTZ on this profile");
                }
                let xyz = |tag: &str| {
                    let v = inner(inside, tag).unwrap_or(inside);
                    let attr = |a: &str, from: &str| {
                        let i = from.find(&format!("{a}=\""))? + a.len() + 2;
                        Some(from[i..i + from[i..].find('"')?].to_string())
                    };
                    let pt = v.find("PanTilt").map(|i| &v[i..]).unwrap_or("");
                    let z = v.find("Zoom").map(|i| &v[i..]).unwrap_or("");
                    format!(
                        "{} {} {}",
                        attr("x", pt).unwrap_or("0".into()),
                        attr("y", pt).unwrap_or("0".into()),
                        attr("x", z).unwrap_or("0".into())
                    )
                };
                match action.as_str() {
                    "GetPresets" => {
                        let list: String = s
                            .presets
                            .iter()
                            .map(|(t, n)| format!(r#"<tptz:Preset token="{t}"><tt:Name>{n}</tt:Name></tptz:Preset>"#))
                            .collect();
                        envelope(&format!("<tptz:GetPresetsResponse>{list}</tptz:GetPresetsResponse>"))
                    }
                    "ContinuousMove" => {
                        let m = format!("ContinuousMove {}", xyz("Velocity"));
                        s.moves.push(m);
                        envelope("<tptz:ContinuousMoveResponse/>")
                    }
                    "RelativeMove" => {
                        let m = format!("RelativeMove {}", xyz("Translation"));
                        s.moves.push(m);
                        envelope("<tptz:RelativeMoveResponse/>")
                    }
                    "GotoPreset" => {
                        let t = inner(inside, "PresetToken").unwrap_or("").to_string();
                        if !s.presets.iter().any(|(p, _)| *p == t) {
                            return fault(400, "ter:InvalidArgVal", "No such preset");
                        }
                        s.moves.push(format!("GotoPreset {t}"));
                        envelope("<tptz:GotoPresetResponse/>")
                    }
                    "Stop" => {
                        s.moves.push("Stop".into());
                        envelope("<tptz:StopResponse/>")
                    }
                    _ => fault(400, "ter:ActionNotSupported", "Not supported"),
                }
            }
            ("/onvif/Events", "CreatePullPointSubscription") if s.events => {
                s.subscriptions += 1;
                let n = s.subscriptions;
                s.active = Some(n);
                let v = if s.motion { "true" } else { "false" };
                s.queue = vec![note(
                    "tns1:RuleEngine/CellMotionDetector/Motion",
                    "Initialized",
                    HIK_SOURCE,
                    &[("IsMotion", v)],
                )];
                envelope(&format!(
                    r#"<tev:CreatePullPointSubscriptionResponse><tev:SubscriptionReference><wsa5:Address>{}</wsa5:Address><wsa5:ReferenceParameters><dom0:SubscriptionId xmlns:dom0="http://www.example.com/event">{n}</dom0:SubscriptionId></wsa5:ReferenceParameters></tev:SubscriptionReference><wsnt:CurrentTime>2026-11-29T08:53:20Z</wsnt:CurrentTime><wsnt:TerminationTime>2026-11-29T09:03:20Z</wsnt:TerminationTime></tev:CreatePullPointSubscriptionResponse>"#,
                    s.uri(&format!("/onvif/Subscription?Idx={n}"))
                ))
            }
            ("/onvif/Subscription", "PullMessages" | "Renew" | "Unsubscribe") if s.events => {
                let idx = r.query.iter().find(|(k, _)| k == "Idx").and_then(|(_, v)| v.parse::<u32>().ok());
                let header = inner(&body, "Header").unwrap_or("");
                let addressed = inner(header, "To")
                    .is_some_and(|t| t.ends_with(&format!("Subscription?Idx={}", idx.unwrap_or(0))))
                    && inner(header, "SubscriptionId").map(str::trim) == idx.map(|i| i.to_string()).as_deref();
                if idx.is_none() || s.active != idx {
                    return fault(400, "wsrf-rw:ResourceUnknownFault", "No such subscription");
                }
                if !addressed {
                    return fault(400, "wsa:InvalidAddressingHeader", "Missing To or reference parameters");
                }
                match action.as_str() {
                    "PullMessages" => {
                        let list: String = s.queue.drain(..).collect();
                        envelope(&format!(
                            "<tev:PullMessagesResponse><tev:CurrentTime>2026-11-29T08:53:20Z</tev:CurrentTime><tev:TerminationTime>2026-11-29T09:03:20Z</tev:TerminationTime>{list}</tev:PullMessagesResponse>"
                        ))
                    }
                    "Renew" => {
                        s.renewals += 1;
                        envelope(
                            "<wsnt:RenewResponse><wsnt:TerminationTime>2026-11-29T09:03:20Z</wsnt:TerminationTime></wsnt:RenewResponse>",
                        )
                    }
                    _ => {
                        s.unsubscribed += 1;
                        s.active = None;
                        envelope("<wsnt:UnsubscribeResponse/>")
                    }
                }
            }
            _ => fault(400, "ter:ActionNotSupported", "Not supported"),
        }
    }
}
