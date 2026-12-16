//! The public key Tesla fetches from a Fleet API app's domain, served from the Tesla plugin.
//!
//! Tesla's Fleet API asks an app to host its command-signing public key at
//! `https://<domain>/.well-known/appspecific/com.tesla.3p.public-key.pem`: Tesla reads it when
//! the app registers the domain, and cars read it again when the owner adds the app's virtual
//! key. People running Runewatt at home already have a public address for remote access, so
//! this one route serves the key from there.
//!
//! The route is as narrow as it can be: one fixed path, one fixed official plugin (`runewatt.`
//! ids are reserved to first-party signers), and one storage key that plugin writes. The value
//! must be an uncompressed P-256 point; the PEM is built here, so nothing else the plugin
//! stores can be served. It answers 404 when the plugin isn't installed, is turned off, or
//! hasn't made a key yet. The key is public by design: Tesla and the car need to read it
//! without signing in.
use super::PluginSystem;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use runewatt_api::routes::RouteSpec;
use runewatt_api::scope::Need;
use runewatt_plugin_host::PluginStatus;
use std::sync::Arc;

pub const PATH: &str = "/.well-known/appspecific/com.tesla.3p.public-key.pem";
/// The plugin whose key is served.
pub const PLUGIN: &str = "runewatt.tesla";
/// Its storage key holding the 65-byte uncompressed public point (`04 || X || Y`).
pub const STORAGE_KEY: &str = "fleet_public_point";

/// The DER `SubjectPublicKeyInfo` header for an uncompressed P-256 point:
/// SEQUENCE { SEQUENCE { id-ecPublicKey, prime256v1 }, BIT STRING (66 bytes) }.
const SPKI_P256: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce,
    0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

/// The PEM for a stored point, or `None` when it isn't the shape of an uncompressed P-256 point.
pub fn pem(point: &[u8]) -> Option<String> {
    if point.len() != 65 || point[0] != 0x04 {
        return None;
    }
    let mut der = SPKI_P256.to_vec();
    der.extend_from_slice(point);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&der);
    let mut out = String::from("-----BEGIN PUBLIC KEY-----\n");
    for line in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(line).ok()?);
        out.push('\n');
    }
    out.push_str("-----END PUBLIC KEY-----\n");
    Some(out)
}

fn serve(sys: &PluginSystem) -> Response {
    let on = matches!(sys.manager.status(PLUGIN), Some(s) if !matches!(s, PluginStatus::Disabled { .. }));
    let point = if on { sys.bridge.plugin_storage_value(PLUGIN, STORAGE_KEY) } else { None };
    match point.as_deref().and_then(pem) {
        Some(text) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/x-pem-file"), (header::CACHE_CONTROL, "public, max-age=300")],
            text,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub fn routes(sys: &Arc<PluginSystem>) -> Vec<RouteSpec> {
    let sys = sys.clone();
    vec![
        RouteSpec::get(
            PATH,
            "tesla_public_key",
            "plugins",
            Need::Public,
            "The Tesla plugin's command-signing public key, for Tesla and the car to read",
            move || {
                let sys = sys.clone();
                axum::routing::get(move || {
                    let sys = sys.clone();
                    async move { serve(&sys) }
                })
            },
        )
        .not_for_agents(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_pem_of_an_uncompressed_point_only() {
        // The vehicle public key from the vehicle-command protocol test vectors.
        let hex = "04c7a1f47138486aa4729971494878d33b1a24e39571f748a6e16c5955b3d877d3a6aaa0e955166474af5d32c410f439a2234137ad1bb085fd4e8813c958f11d97";
        let point: Vec<u8> =
            (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        let text = pem(&point).unwrap();
        assert!(text.starts_with("-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE"));
        assert!(text.ends_with("\n-----END PUBLIC KEY-----\n"));
        let body: String = text.lines().filter(|l| !l.starts_with("-----")).collect();
        assert!(text.lines().all(|l| l.len() <= 64));
        let der = base64::engine::general_purpose::STANDARD.decode(body).unwrap();
        assert_eq!(der.len(), 91);
        assert_eq!(&der[26..], &point[..]);

        assert!(pem(&point[..64]).is_none());
        let mut compressed = point.clone();
        compressed[0] = 0x02;
        assert!(pem(&compressed).is_none());
        assert!(pem(b"-----BEGIN PRIVATE KEY-----").is_none());
        assert!(pem(&[]).is_none());
    }
}
