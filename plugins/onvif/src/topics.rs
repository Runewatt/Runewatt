//! ONVIF events from a PullPoint subscription: each notification names a topic
//! (`tns1:RuleEngine/CellMotionDetector/Motion`), where it came from (`Source`: the video
//! source, the rule) and what it says (`Data`: `IsMotion` = `true`). Those that say true or
//! false become binary sensors; every change is also fired as an `onvif_event`.

use crate::soap::{El, all, first};
use serde::{Deserialize, Serialize};

/// One notification.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    /// As the camera wrote it, prefixes and all.
    pub topic: String,
    /// `Initialized` (the state when subscribing), `Changed` or `Deleted`.
    pub op: String,
    pub source: Vec<(String, String)>,
    pub data: Vec<(String, String)>,
}

fn items(e: Option<El>) -> Vec<(String, String)> {
    let Some(e) = e else { return vec![] };
    all(e.body, "SimpleItem")
        .iter()
        .filter_map(|i| Some((i.attr("Name")?, i.attr("Value").unwrap_or_default())))
        .collect()
}

/// The notifications in a `PullMessages` answer.
pub fn notes(xml: &str) -> Vec<Note> {
    all(xml, "NotificationMessage")
        .iter()
        .filter_map(|n| {
            let topic = n.text("Topic")?;
            // `wsnt:Message` holds the `tt:Message`.
            let outer = first(n.body, "Message")?;
            let m = first(outer.body, "Message").unwrap_or(outer);
            Some(Note {
                topic,
                op: m.attr("PropertyOperation").unwrap_or_default(),
                source: items(first(m.body, "Source")),
                data: items(first(m.body, "Data")),
            })
        })
        .collect()
}

/// The topic without namespace prefixes: `RuleEngine/CellMotionDetector/Motion`.
pub fn plain(topic: &str) -> String {
    topic.trim().split('/').map(|s| s.rsplit(':').next().unwrap_or(s)).collect::<Vec<_>>().join("/")
}

/// What a known topic is: (short key, name, device class).
fn known(plain: &str) -> Option<(&'static str, &'static str, Option<&'static str>)> {
    const TOPICS: &[(&str, &str, &str, Option<&str>)] = &[
        ("RuleEngine/CellMotionDetector/Motion", "motion", "Motion", Some("motion")),
        ("VideoSource/MotionAlarm", "motion_alarm", "Motion alarm", Some("motion")),
        ("RuleEngine/MotionRegionDetector/Motion", "region_motion", "Motion in region", Some("motion")),
        ("RuleEngine/FieldDetector/ObjectsInside", "field", "Field detection", Some("motion")),
        ("RuleEngine/MyRuleDetector/PeopleDetect", "person", "Person", Some("motion")),
        ("RuleEngine/MyRuleDetector/VehicleDetect", "vehicle", "Vehicle", Some("motion")),
        ("RuleEngine/MyRuleDetector/DogCatDetect", "pet", "Pet", Some("motion")),
        ("RuleEngine/MyRuleDetector/FaceDetect", "face", "Face", Some("motion")),
        ("RuleEngine/MyRuleDetector/Visitor", "visitor", "Visitor", Some("occupancy")),
        ("RuleEngine/TamperDetector/Tamper", "tamper", "Tamper", Some("tamper")),
        ("VideoSource/GlobalSceneChange/ImagingService", "scene_change", "Scene change", Some("tamper")),
        ("VideoSource/GlobalSceneChange/AnalyticsService", "scene_change", "Scene change", Some("tamper")),
        ("VideoSource/ImageTooBlurry/ImagingService", "too_blurry", "Image too blurry", Some("problem")),
        ("VideoSource/ImageTooBlurry/AnalyticsService", "too_blurry", "Image too blurry", Some("problem")),
        ("VideoSource/ImageTooDark/ImagingService", "too_dark", "Image too dark", Some("problem")),
        ("VideoSource/ImageTooDark/AnalyticsService", "too_dark", "Image too dark", Some("problem")),
        ("VideoSource/ImageTooBright/ImagingService", "too_bright", "Image too bright", Some("problem")),
        ("VideoSource/ImageTooBright/AnalyticsService", "too_bright", "Image too bright", Some("problem")),
        ("AudioAnalytics/Audio/DetectedSound", "sound", "Sound", Some("sound")),
        ("Device/Trigger/DigitalInput", "input", "Input", None),
        ("Device/Trigger/Relay", "relay", "Relay", None),
    ];
    TOPICS.iter().find(|t| t.0.eq_ignore_ascii_case(plain)).map(|t| (t.1, t.2, t.3))
}

/// `true`, `false`, `active` or `inactive`, in the first data item that says one.
pub fn flag(data: &[(String, String)]) -> Option<bool> {
    data.iter().find_map(|(_, v)| match v.trim().to_ascii_lowercase().as_str() {
        "true" | "active" => Some(true),
        "false" | "inactive" => Some(false),
        _ => None,
    })
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// `ObjectsInside` as `Objects inside`.
fn words(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push(' ');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// A binary sensor from a topic that says true or false, kept between runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sensor {
    /// The topic's short key and where it came from: `motion-videosourcetoken-mymotiondetectorrule`.
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub class: Option<String>,
}

impl Sensor {
    /// The sensor a notification is about, when it says true or false.
    pub fn of(n: &Note) -> Option<Sensor> {
        flag(&n.data)?;
        let p = plain(&n.topic);
        let (short, name, class) = match known(&p) {
            Some((s, n, c)) => (s.to_string(), n.to_string(), c.map(String::from)),
            None => {
                let last = p.rsplit('/').next().unwrap_or(&p);
                (slug(&p), words(last), None)
            }
        };
        let from: Vec<String> = n.source.iter().map(|(_, v)| slug(v)).filter(|v| !v.is_empty()).collect();
        let key = if from.is_empty() { short } else { format!("{short}-{}", from.join("-")) };
        Some(Sensor { key, name, class })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PULLED: &str = r#"<env:Envelope><env:Body><tev:PullMessagesResponse>
        <tev:CurrentTime>2026-11-29T08:53:20Z</tev:CurrentTime><tev:TerminationTime>2026-11-29T09:03:20Z</tev:TerminationTime>
        <wsnt:NotificationMessage><wsnt:Topic Dialect="http://www.onvif.org/ver10/tev/topicExpression/ConcreteSet">tns1:RuleEngine/CellMotionDetector/Motion</wsnt:Topic>
        <wsnt:Message><tt:Message UtcTime="2026-11-29T08:53:19Z" PropertyOperation="Changed">
        <tt:Source><tt:SimpleItem Name="VideoSourceConfigurationToken" Value="VideoSourceToken"/><tt:SimpleItem Name="Rule" Value="MyMotionDetectorRule"/></tt:Source>
        <tt:Data><tt:SimpleItem Name="IsMotion" Value="true"/></tt:Data></tt:Message></wsnt:Message></wsnt:NotificationMessage>
        <wsnt:NotificationMessage><wsnt:Topic>tns1:RuleEngine/LineDetector/Crossed</wsnt:Topic>
        <wsnt:Message><tt:Message PropertyOperation="Changed"><tt:Source><tt:SimpleItem Name="Rule" Value="Line 1"/></tt:Source>
        <tt:Data><tt:SimpleItem Name="ObjectId" Value="3"/></tt:Data></tt:Message></wsnt:Message></wsnt:NotificationMessage>
        <wsnt:NotificationMessage><wsnt:Topic>tns1:RuleEngine/tnsacme:QueueDetector/QueueTooLong</wsnt:Topic>
        <wsnt:Message><tt:Message PropertyOperation="Initialized"><tt:Data><tt:SimpleItem Name="State" Value="false"/></tt:Data></tt:Message></wsnt:Message></wsnt:NotificationMessage>
        </tev:PullMessagesResponse></env:Body></env:Envelope>"#;

    #[test]
    fn reads_notifications() {
        let n = notes(PULLED);
        assert_eq!(n.len(), 3);
        assert_eq!(n[0].topic, "tns1:RuleEngine/CellMotionDetector/Motion");
        assert_eq!(n[0].op, "Changed");
        assert_eq!(n[0].source[1], ("Rule".into(), "MyMotionDetectorRule".into()));
        assert_eq!(flag(&n[0].data), Some(true));
        let s = Sensor::of(&n[0]).unwrap();
        assert_eq!(s.key, "motion-videosourcetoken-mymotiondetectorrule");
        assert_eq!((s.name.as_str(), s.class.as_deref()), ("Motion", Some("motion")));
        // A line crossing says nothing true or false: an event only.
        assert_eq!(Sensor::of(&n[1]), None);
        // A topic this plugin doesn't know still becomes a sensor, named from its last part.
        assert_eq!(plain(&n[2].topic), "RuleEngine/QueueDetector/QueueTooLong");
        let s = Sensor::of(&n[2]).unwrap();
        assert_eq!(
            (s.key.as_str(), s.name.as_str(), s.class),
            ("ruleengine_queuedetector_queuetoolong", "Queue too long", None)
        );
        assert_eq!(flag(&[("LogicalState".into(), "inactive".into())]), Some(false));
    }
}
