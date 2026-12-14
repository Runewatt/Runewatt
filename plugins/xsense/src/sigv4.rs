//! AWS Signature Version 4 for the IoT device-shadow REST API (service `iotdata`).

use crate::time::Utc;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

pub const CONTENT_TYPE: &str = "application/x-amz-json-1.0";

/// Temporary AWS credentials (from the X-Sense app API).
pub struct Credentials<'a> {
    pub access_key: &'a str,
    pub secret_key: &'a str,
    pub session_token: &'a str,
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    m.update(data.as_bytes());
    m.finalize().into_bytes().to_vec()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The headers to send with a request to `https://{host}{path}?{query}`: content type, date,
/// session token and the `Authorization` signature. `query` must already be in canonical
/// form (sorted, RFC 3986 encoded); the shadow API only uses `name=<shadow>`.
#[allow(clippy::too_many_arguments)]
pub fn sign(
    method: &str,
    host: &str,
    path: &str,
    query: &str,
    body: &[u8],
    region: &str,
    creds: &Credentials,
    now: &Utc,
) -> Vec<(String, String)> {
    let amz = now.amz();
    let date = now.date();
    let payload = hex(&Sha256::digest(body));
    let signed = "content-type;host;x-amz-date;x-amz-security-token";
    let canonical = format!(
        "{method}\n{path}\n{query}\ncontent-type:{CONTENT_TYPE}\nhost:{host}\nx-amz-date:{amz}\nx-amz-security-token:{}\n\n{signed}\n{payload}",
        creds.session_token
    );
    let scope = format!("{date}/{region}/iotdata/aws4_request");
    let to_sign = format!("AWS4-HMAC-SHA256\n{amz}\n{scope}\n{}", hex(&Sha256::digest(canonical.as_bytes())));
    let mut key = hmac(format!("AWS4{}", creds.secret_key).as_bytes(), &date);
    for part in [region, "iotdata", "aws4_request"] {
        key = hmac(&key, part);
    }
    let signature = hex(&hmac(&key, &to_sign));
    vec![
        ("Content-Type".into(), CONTENT_TYPE.into()),
        ("X-Amz-Date".into(), amz),
        ("X-Amz-Security-Token".into(), creds.session_token.into()),
        (
            "Authorization".into(),
            format!(
                "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={signature}",
                creds.access_key
            ),
        ),
    ]
}
