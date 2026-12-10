//! Global Caché iTach and GC-100 over TCP 4998: carriage-return lines.
//! `getdevices` lists the modules (`device,1,3 IR`), `sendir` sends a code and
//! is answered `completeir,1:1,<id>` (or `busyIR`, `ERR_...`).

use runewatt_plugin_sdk::lan::TcpConn;
use runewatt_plugin_sdk::prelude::*;

pub const PORT: u16 = 4998;
const IO: Duration = Duration::from_secs(3);

fn line(conn: &TcpConn) -> Result<String> {
    let bytes = conn.read_until(b"\r", 4096, IO)?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

/// The IR connectors (`1:1`, `1:2`, ...) and the firmware version.
pub fn describe(host: &str) -> Result<(Vec<String>, Option<String>)> {
    let conn = TcpConn::connect(host, PORT, IO)?;
    conn.write(b"getdevices\r")?;
    let mut connectors = Vec::new();
    for _ in 0..32 {
        let l = line(&conn)?;
        if l.starts_with("endlistdevices") {
            break;
        }
        connectors.extend(parse_device(&l));
    }
    conn.write(b"getversion\r")?;
    let version = line(&conn).ok().filter(|v| !v.is_empty());
    Ok((connectors, version))
}

/// `device,<module>,<count> <type>`: the IR connectors it adds.
pub fn parse_device(l: &str) -> Vec<String> {
    let Some(rest) = l.strip_prefix("device,") else { return vec![] };
    let Some((module, rest)) = rest.split_once(',') else { return vec![] };
    let Some((count, kind)) = rest.split_once(' ') else { return vec![] };
    if !kind.trim().to_ascii_uppercase().starts_with("IR") {
        return vec![];
    }
    let count: u32 = count.parse().unwrap_or(0);
    (1..=count.min(16)).map(|p| format!("{module}:{p}")).collect()
}

/// Sends one `sendir` line and waits for its answer.
pub fn send(host: &str, command: &str) -> Result<()> {
    let conn = TcpConn::connect(host, PORT, IO)?;
    conn.write(format!("{command}\r").as_bytes())?;
    let reply = line(&conn)?;
    if reply.starts_with("completeir") {
        Ok(())
    } else if reply.eq_ignore_ascii_case("busyir") {
        Err(Error::unavailable("the iTach is busy sending another code; try again"))
    } else {
        Err(Error::msg(format!("the iTach refused the code: {reply}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_device_lines() {
        assert_eq!(parse_device("device,1,3 IR"), vec!["1:1", "1:2", "1:3"]);
        assert_eq!(parse_device("device,1,1 IR_BLASTER"), vec!["1:1"]);
        assert!(parse_device("device,0,0 ETHERNET").is_empty());
        assert!(parse_device("device,2,1 SERIAL").is_empty());
        assert!(parse_device("bogus").is_empty());
    }
}
