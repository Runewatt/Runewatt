//! The Roborock account, used only to learn the home's robots and their local keys.
//!
//! As the python-roborock project documents it: the account's region comes from
//! `getUrlByEmail` on any regional server, a one-time code goes to the account's email,
//! signing in with that code gives a token and the "rriot" credentials, and the home's
//! devices (each with its `localKey`) come from the rriot API, signed with Hawk.

use hmac::{Hmac, Mac};
use md5::Md5;
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::serde_json;
use runewatt_plugin_sdk::util::{base64_encode, base64url_encode, hex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Where an account's region is looked up, in python-roborock's order.
pub const BASE_URLS: [&str; 4] = [
    "https://usiot.roborock.com",
    "https://euiot.roborock.com",
    "https://cniot.roborock.com",
    "https://ruiot.roborock.com",
];

/// The hosts the manifest lets this plugin reach. Anything else the account points at is
/// refused here with a clear message rather than by the host.
const HOSTS: [&str; 8] = [
    "usiot.roborock.com",
    "euiot.roborock.com",
    "cniot.roborock.com",
    "ruiot.roborock.com",
    "api-us.roborock.com",
    "api-eu.roborock.com",
    "api-cn.roborock.com",
    "api-ru.roborock.com",
];

const TIMEOUT: Duration = Duration::from_secs(20);
/// The app version the sign-in endpoint expects to hear about.
const APP_VERSION: &str = "4.54.02";
/// Used when the current user agreement version can't be read.
const AGREEMENT: (i64, i64) = (14, 0);
/// The product category of robot vacuums.
pub const VACUUM_CATEGORY: &str = "robot.vacuum.cleaner";

/// The account's regional server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub url: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub country_code: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RriotUrls {
    /// The rriot API.
    pub a: String,
}

/// The credentials that sign rriot API requests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rriot {
    pub u: String,
    pub s: String,
    pub h: String,
    pub r: RriotUrls,
}

/// A signed-in account.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    /// Which account (hashed) this was signed in for.
    pub binding: String,
    pub region: Region,
    pub token: String,
    pub rriot: Rriot,
}

/// A robot in the home, as the account lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Robot {
    pub duid: String,
    pub name: String,
    pub local_key: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub firmware: String,
}

/// What the account says is in the home.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Home {
    pub binding: String,
    pub robots: Vec<Robot>,
    /// Room id to name.
    pub rooms: std::collections::BTreeMap<String, String>,
    /// Devices left out, with why, for the status.
    #[serde(default)]
    pub skipped: Vec<String>,
}

fn host_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.contains(['@', ':'])).then_some(host)
}

/// Whether a server the account names may be reached.
pub fn allowed(url: &str) -> bool {
    host_of(url).is_some_and(|h| HOSTS.contains(&h.to_ascii_lowercase().as_str()))
}

fn join(base: &str, path: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), path.trim_start_matches('/'))
}

fn check(url: &str) -> Result<()> {
    if allowed(url) {
        return Ok(());
    }
    bail!(
        "the Roborock account points at {}, which this plugin isn't allowed to reach; add the robots by hand instead",
        host_of(url).unwrap_or(url)
    )
}

/// The `header_clientid` the app sends: base64 of MD5(email + this install's identifier).
pub fn client_id(email: &str, ident: &str) -> String {
    base64_encode(&Md5::digest([email.as_bytes(), ident.as_bytes()].concat()))
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::msg(format!("random: {e}")))?;
    Ok(b)
}

/// A new install identifier, kept so the account sees one client.
pub fn new_ident() -> Result<String> {
    Ok(base64url_encode(&random_bytes::<16>()?))
}

fn random_alnum(n: usize) -> Result<String> {
    const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut out = String::with_capacity(n);
    while out.len() < n {
        for b in random_bytes::<32>()? {
            // 248 = 4 * 62: drop the rest so every character is equally likely.
            if b < 248 && out.len() < n {
                out.push(SET[usize::from(b) % 62] as char);
            }
        }
    }
    Ok(out)
}

fn send(req: Request) -> Result<Value> {
    check(req.url())?;
    let r = req.timeout(TIMEOUT).send().map_err(|e| Error::msg(format!("couldn't reach the Roborock cloud: {e}")))?;
    if r.status == 429 {
        bail!("the Roborock cloud is limiting requests; wait a few minutes and try again");
    }
    if !(200..300).contains(&r.status) {
        bail!("the Roborock cloud answered HTTP {}", r.status);
    }
    r.json().map_err(|_| Error::msg("the Roborock cloud sent an answer that isn't JSON"))
}

fn code(v: &Value) -> i64 {
    v["code"].as_i64().or_else(|| v["code"].as_str().and_then(|s| s.parse().ok())).unwrap_or(-1)
}

fn message(v: &Value) -> String {
    let m = v["msg"].as_str().unwrap_or("").trim();
    let m: String = m.chars().filter(|c| !c.is_control()).take(120).collect();
    if m.is_empty() { format!("code {}", code(v)) } else { format!("{m} (code {})", code(v)) }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// The account's region, trying each regional server from `start`. Returns the region
/// and the index of the server that knew the account.
pub fn region(email: &str, start: usize) -> Result<(Region, usize)> {
    for (i, base) in BASE_URLS.iter().enumerate().skip(start) {
        let v = match send(
            Request::post(join(base, "/api/v1/getUrlByEmail")).query("email", email).query("needtwostepauth", "false"),
        ) {
            Ok(v) => v,
            Err(e) => {
                warn!("Roborock region lookup at {base} failed: {e}");
                continue;
            }
        };
        match code(&v) {
            200 => {}
            2003 => {
                return Err(Error::needs_setup("Roborock says the email address isn't valid; check it in Settings"));
            }
            1001 => return Err(Error::needs_setup("Enter the email address of your Roborock account in Settings")),
            _ => bail!("the Roborock cloud refused the account lookup: {}", message(&v)),
        }
        let d = &v["data"];
        let (country, country_code) = (text(&d["country"]), text(&d["countrycode"]));
        let url = text(&d["url"]);
        if country.is_empty() && country_code.is_empty() {
            continue;
        }
        if url.is_empty() {
            bail!("the Roborock cloud didn't say which server holds the account");
        }
        check(&url)?;
        return Ok((Region { url, country, country_code }, i));
    }
    Err(Error::needs_setup(
        "No Roborock server knows this email address. Check it, or add the robots by hand with their local keys",
    ))
}

/// Ask for a one-time code by email. Returns the region it was sent from.
pub fn send_code(email: &str, cid: &str) -> Result<Region> {
    let mut start = 0;
    loop {
        let (region, i) = region(email, start)?;
        let v = if region.country.is_empty() || region.country_code.is_empty() {
            send(
                Request::post(join(&region.url, "/api/v1/sendEmailCode"))
                    .header("header_clientid", cid)
                    .query("username", email)
                    .query("type", "auth"),
            )?
        } else {
            send(
                Request::post(join(&region.url, "/api/v4/email/code/send"))
                    .header("header_clientid", cid)
                    .header("header_clientlang", "en")
                    .form(&[("email", email), ("type", "login"), ("platform", "")]),
            )?
        };
        match code(&v) {
            200 => return Ok(region),
            2008 => {
                return Err(Error::needs_setup(
                    "Roborock has no account with this email address; check it in Settings",
                ));
            }
            9002 => bail!("Roborock says too many codes were asked for; wait a while and try again"),
            3030 if i + 1 < BASE_URLS.len() => start = i + 1,
            _ => bail!("Roborock didn't send a code: {}", message(&v)),
        }
    }
}

fn agreement(region: &Region) -> (i64, i64) {
    let req = Request::get(join(&region.url, "/api/v3/app/agreement/latest"))
        .header("header_clientlang", "en")
        .query("country", &region.country);
    match send(req) {
        Ok(v) if code(&v) == 200 => match (v["data"]["majorVersion"].as_i64(), v["data"]["minorVersion"].as_i64()) {
            (Some(a), Some(b)) => (a, b),
            _ => AGREEMENT,
        },
        _ => AGREEMENT,
    }
}

fn login_error(v: &Value) -> Error {
    match code(v) {
        2018 => Error::needs_setup(
            "Roborock didn't accept the emailed code. Choose Send code for a new one, save it under Emailed code, then Sign in",
        ),
        3009 => Error::needs_setup("Accept the user agreement in the Roborock app, then sign in again"),
        3006 => Error::needs_setup(
            "Accept the user agreement in the Roborock app again. A Mi Home account can't sign in here: add the robots by hand",
        ),
        3039 => Error::needs_setup("Roborock has no account with this email address in its region"),
        _ => Error::msg(format!("Roborock refused the sign-in: {}", message(v))),
    }
}

/// Sign in with the emailed code.
pub fn sign_in(email: &str, code_text: &str, cid: &str, region: &Region, binding: &str) -> Result<Session> {
    let v = if region.country.is_empty() || region.country_code.is_empty() {
        send(
            Request::post(join(&region.url, "/api/v1/loginWithCode"))
                .header("header_clientid", cid)
                .query("username", email)
                .query("verifycode", code_text)
                .query("verifycodetype", "AUTH_EMAIL_CODE"),
        )?
    } else {
        let ks = random_alnum(16)?;
        let signed =
            send(Request::post(join(&region.url, "/api/v3/key/sign")).header("header_clientid", cid).query("s", &ks))?;
        let k = signed["data"]["k"]
            .as_str()
            .filter(|_| code(&signed) == 200)
            .map(str::to_string)
            .ok_or_else(|| Error::msg(format!("Roborock didn't sign the sign-in request: {}", message(&signed))))?;
        let (major, minor) = agreement(region);
        let (major, minor) = (major.to_string(), minor.to_string());
        send(
            Request::post(join(&region.url, "/api/v4/auth/email/login/code"))
                .header("header_clientid", cid)
                .header("x-mercy-ks", &ks)
                .header("x-mercy-k", k)
                .header("header_clientlang", "en")
                .header("header_appversion", APP_VERSION)
                .header("header_phonesystem", "iOS")
                .header("header_phonemodel", "iPhone16,1")
                .form(&[
                    ("country", region.country.as_str()),
                    ("countryCode", region.country_code.as_str()),
                    ("email", email),
                    ("code", code_text),
                    ("majorVersion", &major),
                    ("minorVersion", &minor),
                ]),
        )?
    };
    if code(&v) != 200 {
        return Err(login_error(&v));
    }
    let d = &v["data"];
    let token = d["token"].as_str().unwrap_or("").to_string();
    let rriot: Rriot = serde_json::from_value(d["rriot"].clone())
        .map_err(|_| Error::msg("Roborock's sign-in answer is missing its credentials"))?;
    if token.is_empty() || rriot.u.is_empty() || rriot.h.is_empty() {
        bail!("Roborock's sign-in answer is missing its credentials");
    }
    check(&rriot.r.a)?;
    Ok(Session { binding: binding.to_string(), region: region.clone(), token, rriot })
}

/// The Hawk `Authorization` header for a rriot GET without parameters.
pub fn hawk(rriot: &Rriot, path: &str, ts: u64, nonce: &str) -> String {
    let prestr = [&rriot.u, &rriot.s, nonce, &ts.to_string(), &hex(&Md5::digest(path.as_bytes())), "", ""].join(":");
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(rriot.h.as_bytes()).expect("HMAC takes any key");
    mac.update(prestr.as_bytes());
    let mac = base64_encode(&mac.finalize().into_bytes());
    format!(r#"Hawk id="{}",s="{}",ts="{ts}",nonce="{nonce}",mac="{mac}""#, rriot.u, rriot.s)
}

fn home_id(s: &Session, cid: &str) -> Result<String> {
    let v = send(
        Request::get(join(&s.region.url, "/api/v1/getHomeDetail"))
            .header("header_clientid", cid)
            .header("Authorization", &s.token),
    )?;
    match code(&v) {
        200 => {}
        2010 => {
            return Err(Error::needs_setup(
                "The Roborock sign-in has run out. Choose Send code, save the emailed code, then Sign in",
            ));
        }
        _ => bail!("Roborock didn't list the home: {}", message(&v)),
    }
    let id = text(&v["data"]["rrHomeId"]);
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("Roborock's account has no home with robots in it");
    }
    Ok(id)
}

/// The robots and rooms in the account's home.
pub fn home(s: &Session, cid: &str) -> Result<Home> {
    let id = home_id(s, cid)?;
    let mut last = Error::msg("Roborock didn't list the home's devices");
    for prefix in ["/v3", "/v2", ""] {
        let path = format!("{prefix}/user/homes/{id}");
        let nonce = base64url_encode(&random_bytes::<6>()?);
        let auth = hawk(&s.rriot, &path, timers::now_ms() / 1000, &nonce);
        match send(Request::get(join(&s.rriot.r.a, &path)).header("Authorization", auth)) {
            Ok(v) if v["success"].as_bool() == Some(true) && v["result"].is_object() => {
                return Ok(parse_home(&v["result"], &s.binding));
            }
            Ok(v) => last = Error::msg(format!("Roborock didn't list the home's devices: {}", message(&v))),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// The robots this plugin can drive, from a home data `result`.
pub fn parse_home(r: &Value, binding: &str) -> Home {
    let products: std::collections::BTreeMap<String, &Value> = r["products"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((text(&p["id"]), p)).filter(|(id, _)| !id.is_empty()))
        .collect();
    let mut home = Home { binding: binding.to_string(), ..Home::default() };
    for room in r["rooms"].as_array().into_iter().flatten() {
        let (id, name) = (text(&room["id"]), text(&room["name"]));
        if !id.is_empty() && !name.is_empty() {
            home.rooms.insert(id, name.chars().filter(|c| !c.is_control()).take(128).collect());
        }
    }
    let devices =
        r["devices"].as_array().into_iter().flatten().chain(r["receivedDevices"].as_array().into_iter().flatten());
    for d in devices {
        let duid = text(&d["duid"]);
        let name = text(&d["name"]);
        let name = if name.is_empty() { "Roborock".to_string() } else { name.chars().take(128).collect() };
        if duid.is_empty() || home.robots.iter().any(|r| r.duid == duid) {
            continue;
        }
        let product = products.get(&text(&d["productId"]));
        let category = product.map(|p| text(&p["category"])).unwrap_or_default();
        if !category.is_empty() && category != VACUUM_CATEGORY {
            continue;
        }
        let pv = text(&d["pv"]);
        if !pv.is_empty() && pv != "1.0" {
            home.skipped.push(format!("{name} (protocol {pv}, not supported yet)"));
            continue;
        }
        let local_key = text(&d["localKey"]);
        if local_key.is_empty() {
            home.skipped.push(format!("{name} (no local key)"));
            continue;
        }
        home.robots.push(Robot {
            duid,
            name,
            local_key,
            model: product.map(|p| text(&p["model"])).unwrap_or_default(),
            firmware: text(&d["fv"]),
        });
    }
    home
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_roborock_servers_are_reached() {
        assert!(allowed("https://usiot.roborock.com"));
        assert!(allowed("https://api-eu.roborock.com/v3/user/homes/1"));
        assert!(!allowed("http://usiot.roborock.com"));
        assert!(!allowed("https://usiot.roborock.com.example.net/"));
        assert!(!allowed("https://evil@usiot.roborock.com/"));
        assert!(!allowed("https://usiot.roborock.com:8443/"));
        assert!(!allowed("https://example.com"));
    }

    #[test]
    fn client_id_is_base64_md5() {
        // base64(md5("a@b.cid1"))
        assert_eq!(client_id("a@b.c", "id1"), "Qv6K/aiCIW3pHhX/9pgmUw==");
    }

    #[test]
    fn hawk_signs_the_path() {
        let rriot = Rriot { u: "user".into(), s: "sess".into(), h: "hkey".into(), r: RriotUrls { a: String::new() } };
        assert_eq!(
            hawk(&rriot, "/v3/user/homes/123", 1_700_000_000, "abcdefgh"),
            r#"Hawk id="user",s="sess",ts="1700000000",nonce="abcdefgh",mac="UxoZ04k/FblYIGzZ4pbRS1FKFdJ/asaK+Q1MIdcsrV0=""#
        );
    }

    #[test]
    fn reads_the_home() {
        let r = json!({
            "products": [
                {"id": "p1", "model": "roborock.vacuum.a15", "category": "robot.vacuum.cleaner"},
                {"id": "p2", "model": "roborock.wetdryvac.a56", "category": "roborock.wetdryvac"},
                {"id": "p3", "model": "roborock.vacuum.a144", "category": "robot.vacuum.cleaner"}
            ],
            "devices": [
                {"duid": "d1", "name": "Downstairs", "localKey": "abcdefghijklmnop", "productId": "p1", "pv": "1.0", "fv": "02.16.12"},
                {"duid": "d2", "name": "Dyad", "localKey": "x", "productId": "p2", "pv": "A01"},
                {"duid": "d3", "name": "Q7", "localKey": "y", "productId": "p3", "pv": "B01"}
            ],
            "receivedDevices": [{"duid": "d4", "name": "Shared", "localKey": "qrstuvwxyzabcdef", "productId": "p1"}],
            "rooms": [{"id": 11, "name": "Kitchen"}, {"id": 12, "name": "Hall"}]
        });
        let h = parse_home(&r, "b");
        assert_eq!(h.robots.iter().map(|r| r.duid.as_str()).collect::<Vec<_>>(), ["d1", "d4"]);
        assert_eq!(h.robots[0].model, "roborock.vacuum.a15");
        assert_eq!(h.robots[0].local_key, "abcdefghijklmnop");
        assert_eq!(h.rooms["11"], "Kitchen");
        assert_eq!(h.skipped, ["Q7 (protocol B01, not supported yet)"]);
    }
}
