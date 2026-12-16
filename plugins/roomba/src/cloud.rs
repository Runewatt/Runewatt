//! Reading the robots' local passwords from the iRobot account, as dorita980's
//! `getPasswordCloud` does: iRobot's discovery endpoint names the Gigya sign-in service and
//! iRobot's own API; Gigya signs the account in, and iRobot's `v2/login` answers with every
//! robot on the account, each with its BLID and local password.

use runewatt_plugin_sdk::http::Request;
use runewatt_plugin_sdk::prelude::*;

const DISCOVERY: &str = "https://disc-prod.iot.irobotapi.com/v1/discover/endpoints";
const DEFAULT_BASE: &str = "https://unauth2.prod.iot.irobotapi.com";
/// The app id the iRobot Android app signs in with.
const APP_ID: &str = "ANDROID-C7FB240E-DF34-42D7-AE4E-A8C17079A294";
/// The Gigya data centers the manifest lets the plugin reach.
const GIGYA: &[&str] = &["us1.gigya.com", "eu1.gigya.com", "au1.gigya.com"];
const TIMEOUT: Duration = Duration::from_secs(20);

/// A robot as the account lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Robot {
    pub blid: String,
    pub password: String,
    pub name: String,
    pub sku: String,
    pub firmware: String,
}

fn send(req: Request, what: &str) -> Result<Value> {
    let r = req.timeout(TIMEOUT).send().map_err(|e| Error::msg(format!("couldn't reach {what}: {e}")))?;
    if r.status == 429 {
        bail!("{what} asked to wait; try again in a few minutes");
    }
    if !(200..300).contains(&r.status) {
        bail!("{what} answered HTTP {}", r.status);
    }
    r.json::<Value>().map_err(|_| Error::msg(format!("{what} sent an answer that isn't JSON")))
}

/// Where to sign in: the Gigya API key and data center, and iRobot's API base.
#[derive(Debug, PartialEq, Eq)]
pub struct Endpoints {
    pub api_key: String,
    pub gigya: String,
    pub base: String,
}

pub fn endpoints(v: &Value) -> Result<Endpoints> {
    let api_key = v["gigya"]["api_key"].as_str().unwrap_or("").trim().to_string();
    let gigya = v["gigya"]["datacenter_domain"].as_str().unwrap_or("").trim().to_ascii_lowercase();
    if api_key.is_empty() || api_key.len() > 128 {
        bail!("iRobot's sign-in details were missing");
    }
    if !GIGYA.contains(&gigya.as_str()) {
        bail!("iRobot pointed to a sign-in service this plugin isn't allowed to reach ({gigya})");
    }
    let current = v["current_deployment"].as_str().unwrap_or("");
    let deployments = v["deployments"].as_object();
    let base = deployments
        .and_then(|d| d.get(current).or_else(|| d.values().next()))
        .and_then(|d| d["httpBase"].as_str())
        .unwrap_or(DEFAULT_BASE)
        .trim_end_matches('/')
        .to_string();
    let host = base.strip_prefix("https://").unwrap_or("");
    if host.is_empty() || host.contains('/') || !host.ends_with(".iot.irobotapi.com") {
        bail!("iRobot pointed to an address this plugin isn't allowed to reach");
    }
    Ok(Endpoints { api_key, gigya, base })
}

/// Gigya's answer to a sign-in: the uid, signature and timestamp iRobot checks.
pub fn gigya_login(v: &Value) -> Result<(String, String, String)> {
    let code = v["errorCode"].as_i64().unwrap_or(-1);
    if code == 403042 || code == 400006 {
        return Err(Error::needs_setup("The iRobot account refused the email or password"));
    }
    if code == 403120 {
        return Err(Error::needs_setup(
            "The iRobot account is locked after too many attempts; wait, or reset the password in the iRobot app",
        ));
    }
    if code != 0 || v["statusCode"].as_i64() != Some(200) {
        let why = v["errorMessage"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(120);
        bail!("the iRobot account sign-in failed: {} (error {code})", why.collect::<String>());
    }
    let s = |k: &str| v[k].as_str().map(str::to_string).filter(|s| !s.is_empty());
    let timestamp = s("signatureTimestamp").or_else(|| v["signatureTimestamp"].as_i64().map(|n| n.to_string()));
    match (s("UID"), s("UIDSignature"), timestamp) {
        (Some(uid), Some(sig), Some(ts)) => Ok((uid, sig, ts)),
        _ => bail!("the iRobot account sign-in answered without a signature"),
    }
}

/// The robots in iRobot's `v2/login` answer.
pub fn robots(v: &Value) -> Result<Vec<Robot>> {
    if let Some(e) = v["errorCode"].as_str().or_else(|| v["error"].as_str()) {
        bail!("iRobot refused the sign-in ({})", e.chars().filter(|c| !c.is_control()).take(80).collect::<String>());
    }
    let Some(map) = v["robots"].as_object() else { bail!("iRobot's answer listed no robots") };
    let text = |r: &Value, k: &str| r[k].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(64).collect();
    let mut out = vec![];
    for (blid, r) in map {
        let blid: String = blid.trim().to_string();
        if blid.is_empty() || blid.len() > 64 || !blid.chars().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let password: String = r["password"].as_str().unwrap_or("").to_string();
        if password.is_empty() || password.len() > 128 {
            continue;
        }
        out.push(Robot {
            blid,
            password,
            name: text(r, "name"),
            sku: text(r, "sku"),
            firmware: text(r, "softwareVer"),
        });
        if out.len() >= 16 {
            break;
        }
    }
    Ok(out)
}

/// Sign in to the iRobot account and read its robots.
pub fn fetch(email: &str, password: &str, country: &str) -> Result<Vec<Robot>> {
    if email.is_empty() || password.is_empty() {
        return Err(Error::needs_setup("Enter the iRobot account's email and password in Settings and save"));
    }
    let disc = send(Request::get(DISCOVERY).query("country_code", country), "iRobot")?;
    let ep = endpoints(&disc)?;
    let login = send(
        Request::post(format!("https://accounts.{}/accounts.login", ep.gigya)).form(&[
            ("apiKey", ep.api_key.as_str()),
            ("targetEnv", "mobile"),
            ("loginID", email),
            ("password", password),
            ("format", "json"),
        ]),
        "the iRobot account sign-in",
    )?;
    let (uid, signature, timestamp) = gigya_login(&login)?;
    let body = json!({
        "app_id": APP_ID,
        "assume_robot_ownership": 0,
        "gigya": { "signature": signature, "timestamp": timestamp, "uid": uid },
    });
    let v = send(Request::post(format!("{}/v2/login", ep.base)).json(&body)?, "iRobot")?;
    robots(&v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_endpoints() {
        let v = json!({
            "current_deployment": "v011",
            "deployments": {"v011": {"httpBase": "https://unauth2.prod.iot.irobotapi.com"}},
            "gigya": {"api_key": "3_abc", "datacenter_domain": "us1.gigya.com"},
        });
        let ep = endpoints(&v).unwrap();
        assert_eq!(ep.base, "https://unauth2.prod.iot.irobotapi.com");
        assert_eq!(ep.gigya, "us1.gigya.com");
        let mut bad = v.clone();
        bad["gigya"]["datacenter_domain"] = json!("evil.example");
        assert!(endpoints(&bad).is_err());
        let mut bad = v.clone();
        bad["deployments"]["v011"]["httpBase"] = json!("https://evil.example");
        assert!(endpoints(&bad).is_err());
        let mut none = v;
        none["deployments"] = json!({});
        assert_eq!(endpoints(&none).unwrap().base, DEFAULT_BASE);
    }

    #[test]
    fn reads_the_sign_in() {
        let ok = json!({"statusCode": 200, "errorCode": 0, "UID": "u", "UIDSignature": "s", "signatureTimestamp": "1700000000"});
        assert_eq!(gigya_login(&ok).unwrap(), ("u".into(), "s".into(), "1700000000".into()));
        let wrong = json!({"statusCode": 403, "errorCode": 403042, "errorMessage": "Invalid LoginID"});
        assert!(gigya_login(&wrong).unwrap_err().is_needs_setup());
        assert!(gigya_login(&json!({"statusCode": 200, "errorCode": 0})).is_err());
    }

    #[test]
    fn reads_the_robots() {
        let v = json!({"robots": {
            "ABC123": {"password": ":1:1600000000:xyz", "name": "Rosie", "sku": "R980020", "softwareVer": "v2.4.16"},
            "bad id!": {"password": "x"},
            "NOPW": {"name": "x"},
        }});
        let r = robots(&v).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].blid, "ABC123");
        assert_eq!(r[0].name, "Rosie");
        assert!(robots(&json!({"errorCode": "AuthenticationFailed"})).is_err());
    }
}
