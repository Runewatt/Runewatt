//! Broadlink RM blasters over UDP 80.
//!
//! Discovery: a 0x30-byte hello, broadcast or sent to one address; the answer
//! holds the device type (0x34, LE), the MAC (0x3A..0x40) and a name (0x40).
//! Everything else goes in 0x38-byte headers (magic, checksums, device type,
//! command, count, MAC, session id) followed by an AES-128-CBC payload. The
//! session starts with auth (0x65) under the fixed key, which hands back a
//! session id and key; IR uses command 0x6A with a 4-byte sub-command (send
//! 0x02, learn 0x03, check for a learned code 0x04). RM4-era models put a
//! 2-byte length in front of it.

use aes::Aes128;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
pub use runewatt_ir::rm::{Hello, checksum, hello_packet, is_rm, is_rm4, parse_hello};
use runewatt_plugin_sdk::prelude::*;
use runewatt_plugin_sdk::udp::UdpSocket;

pub const PORT: u16 = 80;
const KEY: [u8; 16] = [0x09, 0x76, 0x28, 0x34, 0x3f, 0xe9, 0x9e, 0x23, 0x76, 0x5c, 0x15, 0x13, 0xac, 0xcf, 0x8b, 0x02];
const IV: [u8; 16] = [0x56, 0x2e, 0x17, 0x99, 0x6d, 0x09, 0x3d, 0x28, 0xdd, 0xb3, 0xba, 0x69, 0x5a, 0x2e, 0x6f, 0x58];
const MAGIC: [u8; 8] = [0x5a, 0xa5, 0xaa, 0x55, 0x5a, 0xa5, 0xaa, 0x55];
const AUTH: u8 = 0x65;
const COMMAND: u8 = 0x6a;
const SEND: u32 = 0x02;
const LEARN: u32 = 0x03;
const CHECK: u32 = 0x04;
const IO: Duration = Duration::from_secs(3);
/// The largest code that fits one datagram after the header and padding.
pub const MAX_CODE: usize = 1472 - 0x38 - 16 - 6;

fn encrypt(key: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut prev = IV;
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.chunks(16) {
        let mut block = [0u8; 16];
        block[..chunk.len()].copy_from_slice(chunk);
        for (b, p) in block.iter_mut().zip(prev) {
            *b ^= p;
        }
        let mut ga = GenericArray::from(block);
        cipher.encrypt_block(&mut ga);
        prev = ga.into();
        out.extend_from_slice(&prev);
    }
    out
}

fn decrypt(key: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut prev = IV;
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.as_chunks::<16>().0 {
        let mut ga = GenericArray::from(*chunk);
        cipher.decrypt_block(&mut ga);
        for (b, p) in ga.iter_mut().zip(prev) {
            *b ^= p;
        }
        out.extend_from_slice(&ga);
        prev = *chunk;
    }
    out
}

/// Greets `host` and returns its answer.
pub fn greet(sock: &UdpSocket, host: &str) -> Result<Hello> {
    let reply = sock
        .request(host, PORT, &hello_packet(sock.local_port()), 1024, IO)?
        .ok_or_else(|| Error::unavailable(format!("no Broadlink device answered at {host}")))?;
    parse_hello(&reply.data).ok_or_else(|| Error::msg(format!("{host} didn't answer like a Broadlink device")))
}

/// Addresses and hellos of the Broadlink IR blasters that answer a broadcast.
pub fn discover(sock: &UdpSocket) -> Result<Vec<(String, Hello)>> {
    sock.broadcast(PORT, &hello_packet(sock.local_port()))?;
    let mut found: Vec<(String, Hello)> = Vec::new();
    for d in sock.collect(Duration::from_secs(2), 1024) {
        if d.port != PORT || found.iter().any(|(a, _)| *a == d.address) {
            continue;
        }
        if let Some(h) = parse_hello(&d.data).filter(|h| is_rm(h.devtype)) {
            found.push((d.address, h));
        }
    }
    Ok(found)
}

/// What an error code in a reply means.
fn error_text(code: i16) -> String {
    match code {
        -1 => "authentication failed (is the device locked in the Broadlink app?)".into(),
        -4 => "the device couldn't take the command".into(),
        -5 => "the device is busy".into(),
        -7 => "nothing was learned yet".into(),
        c => format!("the device answered error {c}"),
    }
}

/// A Broadlink RM with an open session.
pub struct Device {
    pub host: String,
    pub hello: Hello,
    id: u32,
    key: [u8; 16],
    count: u16,
}

impl Device {
    /// Authenticates with the device at `host`.
    pub fn open(sock: &UdpSocket, host: &str, hello: Hello) -> Result<Self> {
        if hello.locked {
            bail!("the Broadlink device at {host} is locked; unlock it in the Broadlink app first");
        }
        let count = (timers::now_ms() & 0x7fff) as u16;
        let mut d = Device { host: host.to_string(), hello, id: 0, key: KEY, count };
        d.auth(sock)?;
        Ok(d)
    }

    pub fn rm4(&self) -> bool {
        is_rm4(self.hello.devtype)
    }

    pub fn model(&self) -> String {
        let family = if self.rm4() { "RM4" } else { "RM" };
        format!("{family} ({:#06x})", self.hello.devtype)
    }

    fn packet(&mut self, command: u8, payload: &[u8]) -> Vec<u8> {
        self.count = (self.count.wrapping_add(1)) | 0x8000;
        let mut p = vec![0u8; 0x38];
        p[..8].copy_from_slice(&MAGIC);
        p[0x24..0x26].copy_from_slice(&self.hello.devtype.to_le_bytes());
        p[0x26] = command;
        p[0x28..0x2a].copy_from_slice(&self.count.to_le_bytes());
        p[0x2a..0x30].copy_from_slice(&self.hello.mac_raw);
        p[0x30..0x34].copy_from_slice(&self.id.to_le_bytes());
        p[0x34..0x36].copy_from_slice(&checksum(payload).to_le_bytes());
        p.extend(encrypt(&self.key, payload));
        let sum = checksum(&p);
        p[0x20..0x22].copy_from_slice(&sum.to_le_bytes());
        p
    }

    fn exchange(&mut self, sock: &UdpSocket, command: u8, payload: &[u8]) -> Result<Vec<u8>> {
        let packet = self.packet(command, payload);
        let reply = sock
            .request(&self.host, PORT, &packet, 2048, IO)?
            .ok_or_else(|| Error::unavailable(format!("the Broadlink device at {} didn't answer", self.host)))?;
        let d = reply.data;
        if d.len() < 0x38 {
            bail!("the Broadlink device sent a short answer");
        }
        let code = i16::from_le_bytes([d[0x22], d[0x23]]);
        if code != 0 {
            return Err(Error::msg(error_text(code)));
        }
        Ok(decrypt(&self.key, &d[0x38..]))
    }

    fn auth(&mut self, sock: &UdpSocket) -> Result<()> {
        let mut p = vec![0u8; 0x50];
        p[0x04..0x14].fill(0x31);
        p[0x1e] = 0x01;
        p[0x2d] = 0x01;
        p[0x30..0x36].copy_from_slice(b"Test 1");
        let r = self.exchange(sock, AUTH, &p)?;
        if r.len() < 0x14 {
            bail!("the Broadlink device's auth answer is too short");
        }
        self.id = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
        self.key.copy_from_slice(&r[0x04..0x14]);
        Ok(())
    }

    /// One IR sub-command; returns its data.
    fn ir(&mut self, sock: &UdpSocket, sub: u32, data: &[u8]) -> Result<Vec<u8>> {
        let mut payload = Vec::with_capacity(data.len() + 6);
        if self.rm4() {
            payload.extend_from_slice(&((data.len() + 4) as u16).to_le_bytes());
        }
        payload.extend_from_slice(&sub.to_le_bytes());
        payload.extend_from_slice(data);
        let reply = match self.exchange(sock, COMMAND, &payload) {
            Ok(r) => r,
            // The session may have lapsed (the device restarted): log in again once.
            Err(e) if e.to_string().contains("authentication") => {
                self.key = KEY;
                self.id = 0;
                self.auth(sock)?;
                self.exchange(sock, COMMAND, &payload)?
            }
            Err(e) => return Err(e),
        };
        Ok(if self.rm4() {
            let n = reply.get(..2).map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])));
            reply.get(6..(n + 2).min(reply.len())).unwrap_or_default().to_vec()
        } else {
            reply.get(4..).unwrap_or_default().to_vec()
        })
    }

    /// Sends a Broadlink IR packet (`0x26 ...`).
    pub fn send(&mut self, sock: &UdpSocket, packet: &[u8]) -> Result<()> {
        if packet.len() > MAX_CODE {
            bail!("the code is too long for a Broadlink device ({} bytes; the most is {MAX_CODE})", packet.len());
        }
        self.ir(sock, SEND, packet).map(drop)
    }

    /// Puts the device in learning mode: its light comes on until a code arrives.
    pub fn start_learning(&mut self, sock: &UdpSocket) -> Result<()> {
        self.ir(sock, LEARN, &[]).map(drop)
    }

    /// The code learned since [`Device::start_learning`], if one has arrived.
    pub fn learned(&mut self, sock: &UdpSocket) -> Result<Option<Vec<u8>>> {
        match self.ir(sock, CHECK, &[]) {
            Ok(data) if data.first() == Some(&0x26) => Ok(Some(trim_padding(data))),
            Ok(_) => Ok(None),
            Err(e) if e.to_string().contains("nothing was learned") => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Cuts the zero padding after the packet's stated length.
fn trim_padding(mut data: Vec<u8>) -> Vec<u8> {
    if data.len() >= 4 {
        let len = usize::from(u16::from_le_bytes([data[2], data[3]])) + 4;
        data.truncate(len.min(data.len()));
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cbc_round_trips_and_chains() {
        let data: Vec<u8> = (0..48).collect();
        let enc = encrypt(&KEY, &data);
        assert_eq!(enc.len(), 48);
        assert_ne!(enc[..16], enc[16..32]);
        assert_eq!(decrypt(&KEY, &enc), data);
        // Short data is zero padded to a block.
        assert_eq!(decrypt(&KEY, &encrypt(&KEY, &[1, 2, 3]))[..4], [1, 2, 3, 0]);
    }

    #[test]
    fn trims_learned_padding() {
        assert_eq!(trim_padding(vec![0x26, 0, 2, 0, 9, 9, 0, 0, 0]), vec![0x26, 0, 2, 0, 9, 9]);
    }
}
