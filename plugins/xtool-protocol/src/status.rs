//! P2/P2S status snapshots. Missing or unknown fields are never interpreted as completion.
use crate::{Error, Result};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Initializing,
    Idle,
    Ready,
    Running,
    Paused,
    Finished,
    Sleeping,
    Measuring,
    Framing,
    FrameReady,
    Updating,
    Error,
    Unknown,
}

pub fn state(mode: &str, submode: &str) -> State {
    use State::*;
    match mode.to_ascii_uppercase().as_str() {
        "WORK" => match submode.to_ascii_uppercase().as_str() {
            "WORKREADY" => Ready,
            "WORKING" => Running,
            "WORKPAUSE" => Paused,
            _ => Unknown,
        },
        "P_BOOT" | "P_INIT" | "HOMING" => Initializing,
        "P_IDLE" | "P_WORK" | "IDLE" => Idle,
        "P_READY" | "P_ONLINE_READY_WORK" | "P_OFFLINE_READY_WORK" => Ready,
        "P_WORKING" | "PROCESSING" => Running,
        "P_PAUSE" | "P_HUNG" | "PAUSE" => Paused,
        "P_WORK_DONE" | "P_FINISH" | "FINISHED" => Finished,
        "P_SLEEP" => Sleeping,
        "P_MEASURE" => Measuring,
        "P_FRAMING" => Framing,
        "P_FRAME_READY" => FrameReady,
        "P_UPGRADE" | "UPGRADING" => Updating,
        "P_ERROR" | "P_EMERGENCY_STOP" | "ALARM" => Error,
        _ => Unknown,
    }
}

#[derive(Debug, PartialEq)]
pub struct Snapshot {
    pub state: State,
    pub raw_mode: String,
    pub submode: String,
    pub task_id: Option<String>,
    pub cpu_celsius: Option<f64>,
}

/// For REST envelopes only. RPC callers must first correlate `Incoming::Response`
/// and check its code, then supply its data directly to the snapshot parser.
pub fn rest_body(value: &Value) -> Result<&Value> {
    let body = if let Some(code) = value.get("code") {
        if code.as_i64() != Some(0) {
            return Err(Error::InvalidResponse);
        }
        &value["data"]
    } else {
        value
    };
    body.is_object().then_some(body).ok_or(Error::InvalidResponse)
}

pub fn snapshot(body: &Value) -> Result<Snapshot> {
    let cur = &body["curMode"];
    let raw_mode = cur["mode"].as_str().filter(|s| !s.is_empty() && s.len() <= 128).ok_or(Error::InvalidStatus)?;
    let submode = match cur.get("subMode") {
        None | Some(Value::Null) => "",
        Some(Value::String(s)) if s.len() <= 128 => s,
        _ => return Err(Error::InvalidStatus),
    };
    let task_id = match cur.get("taskId") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.len() <= 256 && !s.chars().any(char::is_control) => {
            (!s.is_empty()).then(|| s.clone())
        }
        Some(Value::Number(n)) if n.is_u64() => Some(n.to_string()),
        _ => return Err(Error::InvalidStatus),
    };
    Ok(Snapshot {
        state: state(raw_mode, submode),
        raw_mode: raw_mode.into(),
        submode: submode.into(),
        task_id,
        cpu_celsius: body["cpuTemp"].as_f64().filter(|v| v.is_finite()),
    })
}

/// The V2 runtime reader reports controller temperature in millidegrees Celsius.
/// Legacy HTTP firmware already reports degrees Celsius.
pub fn v2_snapshot(body: &Value) -> Result<Snapshot> {
    let mut value = snapshot(body)?;
    value.cpu_celsius = value.cpu_celsius.map(|temperature| temperature / 1000.0);
    Ok(value)
}

#[derive(Debug, PartialEq)]
pub struct Progress {
    pub percent: Option<f64>,
    pub elapsed_seconds: Option<f64>,
}

/// P2's `time` is elapsed seconds; `total` is the denominator of `value`, not time remaining.
pub fn p2_progress(body: &Value) -> Result<Progress> {
    if !body.is_object() {
        return Err(Error::InvalidResponse);
    }
    let number = |key: &str| body[key].as_f64().filter(|v| v.is_finite() && *v >= 0.0);
    let percent = number("total")
        .filter(|total| *total > 0.0)
        .zip(number("value"))
        .filter(|(total, value)| value <= total)
        .map(|(total, value)| value / total * 100.0);
    Ok(Progress { percent, elapsed_seconds: number("time") })
}

/// V2 firmware also reports elapsed seconds as workingTime or totalTime.
/// Preserve zero; an old fallback value must not replace a valid current zero.
pub fn v2_progress(body: &Value) -> Result<Progress> {
    let mut progress = p2_progress(body)?;
    progress.elapsed_seconds = ["workingTime", "totalTime", "time"]
        .into_iter()
        .find_map(|key| body[key].as_f64().filter(|v| v.is_finite() && *v >= 0.0));
    Ok(progress)
}
