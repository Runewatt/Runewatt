//! AWS Signature Version 4 for the IoT device-shadow REST API and the presigned MQTT
//! WebSocket URL (service `iotdata`).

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

/// RFC 3986 percent-encoding, as SigV4 canonical query strings want it.
pub fn uri_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A query-string presigned GET of `https://{host}{path}`: the canonical query (with
/// `extra`, already encoded, merged in sorted order) and its signature.
#[allow(clippy::too_many_arguments, reason = "the signing inputs, kept apart for the published example")]
fn presign(
    host: &str,
    path: &str,
    extra: &[(&str, String)],
    payload_hash: &str,
    service: &str,
    region: &str,
    access_key: &str,
    secret_key: &str,
    now: &Utc,
) -> (String, String) {
    let amz = now.amz();
    let date = now.date();
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let mut query: Vec<(&str, String)> = vec![
        ("X-Amz-Algorithm", "AWS4-HMAC-SHA256".into()),
        ("X-Amz-Credential", uri_encode(&format!("{access_key}/{scope}"))),
        ("X-Amz-Date", amz.clone()),
        ("X-Amz-SignedHeaders", "host".into()),
    ];
    query.extend(extra.iter().cloned());
    query.sort();
    let query: Vec<String> = query.into_iter().map(|(k, v)| format!("{k}={v}")).collect();
    let query = query.join("&");
    let canonical = format!("GET\n{path}\n{query}\nhost:{host}\n\nhost\n{payload_hash}");
    let to_sign = format!("AWS4-HMAC-SHA256\n{amz}\n{scope}\n{}", hex(&Sha256::digest(canonical.as_bytes())));
    let mut key = hmac(format!("AWS4{secret_key}").as_bytes(), &date);
    for part in [region, service, "aws4_request"] {
        key = hmac(&key, part);
    }
    (query, hex(&hmac(&key, &to_sign)))
}

/// The presigned `wss://{host}/mqtt` URL for AWS IoT MQTT over WebSockets. The session token
/// is appended after signing: AWS IoT leaves it out of the signature.
pub fn presign_mqtt(host: &str, region: &str, creds: &Credentials, now: &Utc) -> String {
    let empty = hex(&Sha256::digest(b""));
    let (query, signature) =
        presign(host, "/mqtt", &[], &empty, "iotdata", region, creds.access_key, creds.secret_key, now);
    format!(
        "wss://{host}/mqtt?{query}&X-Amz-Signature={signature}&X-Amz-Security-Token={}",
        uri_encode(creds.session_token)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presigns_the_published_query_string_example() {
        // AWS's own example of a query-string presigned GET (S3, 2013-05-24).
        let now = crate::time::utc(1_369_353_600_000);
        let (query, signature) = presign(
            "examplebucket.s3.amazonaws.com",
            "/test.txt",
            &[("X-Amz-Expires", "86400".into())],
            "UNSIGNED-PAYLOAD",
            "s3",
            "us-east-1",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            &now,
        );
        assert_eq!(
            query,
            "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date=20130524T000000Z&X-Amz-Expires=86400&X-Amz-SignedHeaders=host"
        );
        assert_eq!(signature, "aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404");
    }

    #[test]
    fn mqtt_url_has_the_token_after_the_signature() {
        let creds = Credentials { access_key: "ASIAX", secret_key: "s", session_token: "a+b/c=" };
        let url = presign_mqtt("us-east-1.x-sense-iot.com", "us-east-1", &creds, &crate::time::utc(0));
        assert!(url.starts_with(
            "wss://us-east-1.x-sense-iot.com/mqtt?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=ASIAX%2F19700101%2Fus-east-1%2Fiotdata%2Faws4_request&X-Amz-Date=19700101T000000Z&X-Amz-SignedHeaders=host&X-Amz-Signature="
        ));
        assert!(url.ends_with("&X-Amz-Security-Token=a%2Bb%2Fc%3D"));
    }

    #[test]
    fn encodes_like_rfc_3986() {
        assert_eq!(uri_encode("aZ0-_.~ /+=%"), "aZ0-_.~%20%2F%2B%3D%25");
    }
}
