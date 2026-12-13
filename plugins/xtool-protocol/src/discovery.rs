//! xTool Studio V1/V2 discovery, reviewed against the pinned ha-xtool reference.
//! Shared AES keys are wire encoding, not authentication. Always probe live identity.
use crate::{Error, Result};
use aes::{
    Aes256,
    cipher::{Block, BlockDecrypt, BlockEncrypt, KeyInit},
};
use serde_json::{Value, json};
use std::net::Ipv4Addr;

const PRIMARY: &[u8; 32] = b"makeblockmakeblockmakeblock-2025";
const COMMON: &[u8; 32] = b"makeblocsdbfjssjkkejqbcsdjfbqlla";
pub const MAX_PACKET: usize = 1472;
pub const GROUPS: [(&str, u16); 3] = [("224.0.0.252", 5354), ("239.0.1.251", 25353), ("239.0.1.252", 25354)];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub host: String,
    pub serial: Option<String>,
    pub v2: bool,
}

pub fn legacy_request(ip: &str, port: u16, id: u32) -> Result<Vec<u8>> {
    let ip: Ipv4Addr = ip.parse().map_err(|_| Error::InvalidRequest)?;
    if !ip.is_private() || port == 0 || id == 0 || id > 0x7fffffff {
        return Err(Error::InvalidRequest);
    }
    Ok(json!({"ip":ip.to_string(),"port":port,"requestId":id}).to_string().into_bytes())
}
pub fn request(id: u32, iv: [u8; 16]) -> Result<Vec<u8>> {
    if id == 0 || id > 0x7fffffff {
        return Err(Error::InvalidRequest);
    }
    let value = json!({"type":"deviceFind","method":"request","data":{
        "version":"1.0","clientType":"atomnClient","requestId":id,
        "key":std::str::from_utf8(COMMON).unwrap()}});
    Ok(encrypt(value.to_string().as_bytes(), PRIMARY, iv))
}
fn encrypt(data: &[u8], key: &[u8; 32], iv: [u8; 16]) -> Vec<u8> {
    let cipher = Aes256::new(key.into());
    let pad = 16 - data.len() % 16;
    let mut body = data.to_vec();
    body.resize(body.len() + pad, pad as u8);
    let mut previous = iv;
    for chunk in body.as_chunks_mut::<16>().0 {
        for (b, p) in chunk.iter_mut().zip(previous) {
            *b ^= p;
        }
        let block = Block::<Aes256>::from_mut_slice(chunk);
        cipher.encrypt_block(block);
        previous.copy_from_slice(chunk);
    }
    [iv.as_slice(), body.as_slice()].concat()
}
fn decrypt(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 32 || data.len() > MAX_PACKET || !data.len().is_multiple_of(16) {
        return Err(Error::InvalidResponse);
    }
    let cipher = Aes256::new(COMMON.into());
    let mut previous = [0; 16];
    previous.copy_from_slice(&data[..16]);
    let mut out = data[16..].to_vec();
    for chunk in out.as_chunks_mut::<16>().0 {
        let mut next = [0; 16];
        next.copy_from_slice(chunk);
        cipher.decrypt_block(Block::<Aes256>::from_mut_slice(chunk));
        for (b, p) in chunk.iter_mut().zip(previous) {
            *b ^= p;
        }
        previous = next;
    }
    let pad = *out.last().unwrap() as usize;
    if pad == 0 || pad > 16 || !out[out.len() - pad..].iter().all(|b| *b as usize == pad) {
        return Err(Error::InvalidResponse);
    }
    out.truncate(out.len() - pad);
    Ok(out)
}
pub fn response(data: &[u8], source: &str, id: u32, v2: bool) -> Result<Candidate> {
    if data.len() > MAX_PACKET {
        return Err(Error::TooLarge);
    }
    let ip: Ipv4Addr = source.parse().map_err(|_| Error::InvalidResponse)?;
    if !ip.is_private() || ip.octets()[3] == 255 {
        return Err(Error::InvalidResponse);
    }
    let clear = if v2 { decrypt(data)? } else { data.to_vec() };
    let value: Value = serde_json::from_slice(&clear).map_err(|_| Error::InvalidJson)?;
    let body = if v2 {
        if value["type"] != "deviceFind" || value["method"] != "response" {
            return Err(Error::InvalidResponse);
        }
        &value["data"]
    } else {
        &value
    };
    if body["requestId"].as_u64() != Some(id as u64) {
        return Err(Error::InvalidResponse);
    }
    // Never use an advertised address to redirect the subsequent identity probe.
    for key in ["ip", "deviceIp"] {
        if let Some(value) = body.get(key)
            && value.as_str().and_then(|s| s.parse::<Ipv4Addr>().ok()) != Some(ip)
        {
            return Err(Error::InvalidResponse);
        }
    }
    let serial = if v2 {
        Some(
            body["deviceSn"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
                .ok_or(Error::InvalidResponse)?
                .to_string(),
        )
    } else {
        None
    };
    Ok(Candidate { host: ip.to_string(), serial, v2 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cbc_matches_nist_sp800_38a_aes256_vector() {
        let key = [
            0x60, 0x3d, 0xeb, 0x10, 0x15, 0xca, 0x71, 0xbe, 0x2b, 0x73, 0xae, 0xf0, 0x85, 0x7d, 0x77, 0x81, 0x1f, 0x35,
            0x2c, 0x07, 0x3b, 0x61, 0x08, 0xd7, 0x2d, 0x98, 0x10, 0xa3, 0x09, 0x14, 0xdf, 0xf4,
        ];
        let iv = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        let plain = [0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93, 0x17, 0x2a];
        let bytes = encrypt(&plain, &key, iv);
        assert_eq!(
            &bytes[16..32],
            &[0xf5, 0x8c, 0x4c, 0x04, 0xd6, 0xe5, 0xf1, 0xba, 0x77, 0x9e, 0xab, 0xfb, 0x5f, 0x7b, 0xfb, 0xd6]
        );
    }
    fn reply(id: u32, ip: &str) -> Value {
        json!({"type":"deviceFind","method":"response","data":{"requestId":id,"deviceIp":ip,"deviceSn":"p2s-123"}})
    }
    #[test]
    fn legacy_requires_correlated_private_source_not_redirect_or_bare_ip() {
        let good = json!({"requestId":42,"ip":"192.168.1.80","name":"P2"}).to_string();
        assert!(response(good.as_bytes(), "192.168.1.80", 42, false).is_ok());
        for (source, id) in [("192.168.1.81", 42), ("192.168.1.80", 41), ("8.8.8.8", 42)] {
            assert!(response(good.as_bytes(), source, id, false).is_err());
        }
        assert!(response(b"192.168.1.80", "192.168.1.80", 42, false).is_err());
    }
    #[test]
    fn v2_rejects_wrong_request_source_key_padding_and_incomplete_identity() {
        let value = reply(42, "192.168.1.80");
        let blob = encrypt(value.to_string().as_bytes(), COMMON, [7; 16]);
        let mut bad_padding = blob.clone();
        let index = bad_padding.len() - 17;
        bad_padding[index] ^= (16 - value.to_string().len() % 16) as u8;
        assert!(response(&bad_padding, "192.168.1.80", 42, true).is_err());
        assert_eq!(response(&blob, "192.168.1.80", 42, true).unwrap().serial.as_deref(), Some("p2s-123"));
        assert!(response(&blob, "192.168.1.81", 42, true).is_err());
        assert!(response(&blob, "192.168.1.80", 43, true).is_err());
        assert!(response(&blob[..blob.len() - 1], "192.168.1.80", 42, true).is_err());
        let wrong = encrypt(value.to_string().as_bytes(), PRIMARY, [7; 16]);
        assert!(response(&wrong, "192.168.1.80", 42, true).is_err());
        let mut value = value;
        value["data"]["deviceSn"] = Value::Null;
        assert!(response(&encrypt(value.to_string().as_bytes(), COMMON, [7; 16]), "192.168.1.80", 42, true).is_err());
        assert!(response(&vec![0; MAX_PACKET + 1], "192.168.1.80", 42, true).is_err());
    }
}
