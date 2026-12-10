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

/// RM-family device types (plain RM and RM pro, RM mini B, RM4 mini, RM4 pro).
const RM: &[u16] = &[
    0x2712, 0x272a, 0x2737, 0x273d, 0x277c, 0x2783, 0x2787, 0x278b, 0x278f, 0x2797, 0x279d, 0x27a1, 0x27a6, 0x27a9,
    0x27c2, 0x27c3, 0x27c7, 0x27cc, 0x27cd, 0x27d0, 0x27d1, 0x27d3, 0x27dc, 0x27de, 0x5f36, 0x6508, 0x51da, 0x5209,
    0x520b, 0x520c, 0x520d, 0x5211, 0x5212, 0x5213, 0x5216, 0x5218, 0x6026, 0x6070, 0x610e, 0x610f, 0x6184, 0x61a2,
    0x62bc, 0x62be, 0x6364, 0x648d, 0x649b, 0x6539, 0x653a, 0x653c,
];

/// Whether a device type is an IR blaster this knows.
pub fn is_rm(devtype: u16) -> bool {
    RM.contains(&devtype)
}

/// RM4-era models (and the RM mini B) frame commands with a length.
pub fn is_rm4(devtype: u16) -> bool {
    devtype >= 0x5000
}

fn checksum(data: &[u8]) -> u16 {
    (data.iter().fold(0xbeaf_u32, |a, &b| a + u32::from(b)) & 0xffff) as u16
}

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

/// What a device says about itself when greeted.
#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    pub devtype: u16,
    /// As sent: the MAC reversed.
    pub mac_raw: [u8; 6],
    pub name: String,
    pub locked: bool,
}

impl Hello {
    /// The MAC, `aa:bb:cc:dd:ee:ff`.
    pub fn mac(&self) -> String {
        self.mac_raw.iter().rev().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
    }
}

/// The discovery hello, answered to `port`.
pub fn hello_packet(port: u16) -> Vec<u8> {
    let mut p = vec![0u8; 0x30];
    p[0x1c..0x1e].copy_from_slice(&port.to_le_bytes());
    p[0x26] = 6;
    let sum = checksum(&p);
    p[0x20..0x22].copy_from_slice(&sum.to_le_bytes());
    p
}

pub fn parse_hello(d: &[u8]) -> Option<Hello> {
    // 0x26 is 6 in a hello and 7 in its answer: skip hellos (our own, or another hub's).
    if d.len() < 0x40 || d[0x26] == 6 {
        return None;
    }
    let devtype = u16::from_le_bytes([d[0x34], d[0x35]]);
    let mut mac_raw = [0u8; 6];
    mac_raw.copy_from_slice(&d[0x3a..0x40]);
    let name_bytes = d.get(0x40..).unwrap_or_default();
    let end = name_bytes.iter().position(|&b| b == 0).unwrap_or(name_bytes.len()).min(64);
    let name = String::from_utf8_lossy(&name_bytes[..end]).trim().to_string();
    let locked = d.get(0x7f).is_some_and(|&b| b != 0);
    Some(Hello { devtype, mac_raw, name, locked })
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
    fn hello_has_checksum_and_port() {
        let p = hello_packet(0x1234);
        assert_eq!(p.len(), 0x30);
        assert_eq!(&p[0x1c..0x1e], &[0x34, 0x12]);
        let sum = u16::from_le_bytes([p[0x20], p[0x21]]);
        let mut zeroed = p.clone();
        zeroed[0x20] = 0;
        zeroed[0x21] = 0;
        assert_eq!(sum, checksum(&zeroed));
    }

    #[test]
    fn reads_a_hello_answer() {
        let mut d = vec![0u8; 0x80];
        d[..8].copy_from_slice(&MAGIC);
        d[0x34..0x36].copy_from_slice(&0x6539u16.to_le_bytes());
        d[0x3a..0x40].copy_from_slice(&[0xff, 0xee, 0xdd, 0xcc, 0xbb, 0xaa]);
        d[0x40..0x47].copy_from_slice(b"Den RM4");
        let h = parse_hello(&d).unwrap();
        assert_eq!(h.devtype, 0x6539);
        assert_eq!(h.mac(), "aa:bb:cc:dd:ee:ff");
        assert_eq!(h.name, "Den RM4");
        assert!(!h.locked);
        assert!(is_rm(h.devtype) && is_rm4(h.devtype));
        assert!(!is_rm(0x2711));
        assert!(parse_hello(&[0; 10]).is_none());
    }

    #[test]
    fn trims_learned_padding() {
        assert_eq!(trim_padding(vec![0x26, 0, 2, 0, 9, 9, 0, 0, 0]), vec![0x26, 0, 2, 0, 9, 9]);
    }
}
