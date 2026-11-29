//! The host's serial ports, through the `serial2` crate.
//!
//! On Linux the port list comes from sysfs (`/sys/class/tty`), walking up from each tty to
//! the USB device it hangs off for its vendor and product ids, serial number and product name;
//! no libudev. A port's node is looked for in `/dev`, then in `/host/dev` (the host's `/dev`
//! mounted into a container, as docs/radios.md suggests). Elsewhere `serial2` lists the
//! ports, without USB ids.
//!
//! Only real serial lines open: on Unix a character device that isn't a console, virtual
//! terminal or pseudo-terminal; on Windows a `COM<n>` port. Opening takes an advisory lock
//! (`flock`) on Linux, as Zigbee2MQTT and Z-Wave JS do, so a port another program holds
//! reads as busy.

use crate::*;
use std::io::ErrorKind;
use std::time::Instant;

/// The host's serial ports, for one plugin.
pub fn serial() -> Box<dyn Serial> {
    Box::new(SystemSerial)
}

struct SystemSerial;

/// Directories a port's device node may be in.
#[cfg(target_os = "linux")]
const DEV_DIRS: &[&str] = &["/dev", "/host/dev"];

impl Serial for SystemSerial {
    fn ports(&self) -> SerialResult<Vec<PortInfo>> {
        #[cfg(target_os = "linux")]
        {
            let dirs: Vec<&std::path::Path> = DEV_DIRS.iter().map(std::path::Path::new).collect();
            Ok(linux::ports(std::path::Path::new("/sys/class/tty"), &dirs))
        }
        #[cfg(not(target_os = "linux"))]
        {
            let mut ports: Vec<PortInfo> = serial2::SerialPort::available_ports()
                .map_err(|e| SerialError::Unavailable(format!("listing serial ports: {e}")))?
                .into_iter()
                .map(|p| PortInfo { path: p.to_string_lossy().into_owned(), ..Default::default() })
                .collect();
            ports.sort_by(|a, b| a.path.cmp(&b.path));
            Ok(ports)
        }
    }

    fn identity(&self, path: &str) -> String {
        identity(path)
    }

    fn open(&mut self, path: &str, settings: &Settings) -> SerialResult<Box<dyn Port>> {
        settings.check().map_err(SerialError::Invalid)?;
        check_path(path)?;
        let s = *settings;
        let port = serial2::SerialPort::open(path, move |mut c: serial2::Settings| {
            c.set_raw();
            c.set_baud_rate(s.baud)?;
            c.set_char_size(match s.data_bits {
                5 => serial2::CharSize::Bits5,
                6 => serial2::CharSize::Bits6,
                7 => serial2::CharSize::Bits7,
                _ => serial2::CharSize::Bits8,
            });
            c.set_stop_bits(if s.stop_bits == 2 { serial2::StopBits::Two } else { serial2::StopBits::One });
            c.set_parity(match s.parity {
                Parity::None => serial2::Parity::None,
                Parity::Even => serial2::Parity::Even,
                Parity::Odd => serial2::Parity::Odd,
            });
            c.set_flow_control(match s.flow {
                Flow::None => serial2::FlowControl::None,
                Flow::RtsCts => serial2::FlowControl::RtsCts,
            });
            Ok(c)
        })
        .map_err(|e| open_err(path, settings, e))?;
        #[cfg(target_os = "linux")]
        {
            use rustix::fs::{FlockOperation, flock};
            if let Err(e) = flock(&port, FlockOperation::NonBlockingLockExclusive) {
                if e == rustix::io::Errno::WOULDBLOCK {
                    return Err(SerialError::Busy(format!("another program has {path} open")));
                }
                return Err(SerialError::Unavailable(format!("locking {path}: {e}")));
            }
        }
        Ok(Box::new(SystemPort { port, path: path.to_string() }))
    }
}

/// The same key for every path naming one device: its device number on Unix (so a by-id link,
/// the tty and the host's `/dev` mounted elsewhere all agree), the bare `COM<n>` on Windows.
pub fn identity(path: &str) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        match std::fs::metadata(path) {
            Ok(m) if m.file_type().is_char_device() => format!("rdev:{}", m.rdev()),
            _ => std::fs::canonicalize(path).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| path.into()),
        }
    }
    #[cfg(not(unix))]
    {
        let p = path.trim();
        p.strip_prefix(r"\\.\").unwrap_or(p).to_ascii_uppercase()
    }
}

/// Whether `path` is a serial line a plugin may open: not a file, a disk, a console or
/// someone's terminal, whatever a config field says.
pub fn check_path(path: &str) -> SerialResult<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        let m = std::fs::metadata(path).map_err(|e| match e.kind() {
            ErrorKind::NotFound => SerialError::NotFound(format!("no serial port at {path}")),
            _ => SerialError::Unavailable(format!("{path}: {e}")),
        })?;
        if !m.file_type().is_char_device() {
            return Err(SerialError::Invalid(format!("{path} isn't a serial port")));
        }
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
        if is_terminal(&real.to_string_lossy()) {
            return Err(SerialError::Invalid(format!("{path} is a terminal, not a serial port")));
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let name = identity(path);
        let n = name.strip_prefix("COM").unwrap_or("");
        if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
            return Err(SerialError::Invalid(format!("{path} isn't a serial port (COM1, COM2, ...)")));
        }
        Ok(())
    }
}

/// Consoles, virtual terminals and pseudo-terminals: `/dev/tty`, `/dev/console`, `/dev/tty1`,
/// `/dev/pts/0`, `/dev/ptmx`, `/dev/vcs1`.
#[cfg_attr(not(unix), allow(dead_code, reason = "Windows names COM ports instead"))]
fn is_terminal(real: &str) -> bool {
    let name = real.rsplit('/').next().unwrap_or(real);
    let vt = name.strip_prefix("tty").is_some_and(|n| n.is_empty() || n.chars().all(|c| c.is_ascii_digit()));
    vt || real.contains("/pts/")
        || ["console", "ptmx", "tty"].contains(&name)
        || name.starts_with("vcs")
        || name.starts_with("pty")
}

fn open_err(path: &str, settings: &Settings, e: std::io::Error) -> SerialError {
    // ENOTTY: a character device that isn't a terminal at all.
    #[cfg(unix)]
    if e.raw_os_error() == Some(25) {
        return SerialError::Invalid(format!("{path} isn't a serial port"));
    }
    match e.kind() {
        ErrorKind::NotFound => SerialError::NotFound(format!("no serial port at {path}")),
        // Windows says "access denied" for a port another program has open.
        ErrorKind::PermissionDenied if cfg!(windows) => {
            SerialError::Busy(format!("{path} is open in another program, or Runewatt may not use it"))
        }
        ErrorKind::PermissionDenied => SerialError::Unavailable(format!(
            "Runewatt may not open {path}: add its user to the port's group (often dialout), or in Docker pass the device (docs/docker.md)"
        )),
        ErrorKind::ResourceBusy => SerialError::Busy(format!("another program has {path} open")),
        ErrorKind::InvalidInput => SerialError::Invalid(format!("{path} can't be set to {settings}")),
        // serial2: "failed to apply some or all settings".
        ErrorKind::Other if e.to_string().contains("settings") => {
            SerialError::Invalid(format!("{path} can't be set to {settings}"))
        }
        _ => SerialError::Unavailable(format!("opening {path}: {e}")),
    }
}

struct SystemPort {
    port: serial2::SerialPort,
    path: String,
}

impl SystemPort {
    fn io(&self, what: &str, e: std::io::Error) -> SerialError {
        SerialError::Unavailable(format!("{what} {}: {e}", self.path))
    }
}

impl Port for SystemPort {
    fn write(&mut self, data: &[u8], timeout: Duration) -> SerialResult<()> {
        let deadline = Instant::now() + timeout;
        let mut rest = data;
        while !rest.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            let late = || SerialError::Timeout(format!("{} didn't take the data in time", self.path));
            if left.is_zero() {
                return Err(late());
            }
            self.port.set_write_timeout(left).map_err(|e| self.io("writing to", e))?;
            match self.port.write(rest) {
                Ok(0) => return Err(SerialError::Unavailable(format!("{} closed (unplugged?)", self.path))),
                Ok(n) => rest = &rest[n..],
                Err(e) if e.kind() == ErrorKind::TimedOut || e.kind() == ErrorKind::WouldBlock => return Err(late()),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(self.io("writing to", e)),
            }
        }
        Ok(())
    }

    fn read(&mut self, max: usize, timeout: Duration) -> SerialResult<Vec<u8>> {
        self.port.set_read_timeout(timeout).map_err(|e| self.io("reading", e))?;
        let mut buf = vec![0; max.max(1)];
        match self.port.read(&mut buf) {
            // Ready to read, but nothing there: the device went away.
            Ok(0) => Err(SerialError::Unavailable(format!("{} closed (unplugged?)", self.path))),
            Ok(n) => {
                buf.truncate(n);
                Ok(buf)
            }
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                Ok(vec![])
            }
            Err(e) => Err(self.io("reading", e)),
        }
    }

    fn set_signals(&mut self, dtr: bool, rts: bool) -> SerialResult<()> {
        self.port.set_dtr(dtr).map_err(|e| self.io("setting DTR on", e))?;
        self.port.set_rts(rts).map_err(|e| self.io("setting RTS on", e))
    }

    fn clear_input(&mut self) -> SerialResult<()> {
        self.port.discard_input_buffer().map_err(|e| self.io("clearing", e))
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use crate::PortInfo;
    use std::path::Path;

    fn read(dir: &Path, file: &str) -> Option<String> {
        let s = std::fs::read_to_string(dir.join(file)).ok()?;
        let s = s.trim();
        (!s.is_empty()).then(|| s.to_string())
    }

    fn hex(dir: &Path, file: &str) -> Option<u16> {
        u16::from_str_radix(&read(dir, file)?, 16).ok()
    }

    /// Every tty under `class` (`/sys/class/tty`) backed by hardware, with a node in one of
    /// `dev_dirs`.
    pub fn ports(class: &Path, dev_dirs: &[&Path]) -> Vec<PortInfo> {
        let Ok(rd) = std::fs::read_dir(class) else { return vec![] };
        let mut out = vec![];
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            // Virtual terminals and pseudo-terminals have no device behind them.
            let Ok(device) = std::fs::canonicalize(e.path().join("device")) else { continue };
            let Some(node) = dev_dirs.iter().map(|d| d.join(&name)).find(|p| p.exists()) else { continue };
            let mut info = PortInfo { path: node.to_string_lossy().into_owned(), ..Default::default() };
            // Up from the interface to the USB device, which has the ids.
            let mut dir = Some(device.as_path());
            for _ in 0..4 {
                let Some(d) = dir else { break };
                if let (Some(v), Some(p)) = (hex(d, "idVendor"), hex(d, "idProduct")) {
                    info.vid = Some(v);
                    info.pid = Some(p);
                    info.serial_number = read(d, "serial");
                    info.product = read(d, "product");
                    break;
                }
                dir = d.parent();
            }
            out.push(info);
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::os::unix::fs::symlink;

        #[test]
        fn usb_ids_from_sysfs() {
            let t = tempfile::tempdir().unwrap();
            let root = t.path();
            // /sys/devices/.../1-1.2 (the USB device) / 1-1.2:1.0 (its interface) / ttyUSB0
            let usb = root.join("devices/usb1/1-1.2");
            let iface = usb.join("1-1.2:1.0");
            std::fs::create_dir_all(iface.join("ttyUSB0")).unwrap();
            std::fs::write(usb.join("idVendor"), "0403\n").unwrap();
            std::fs::write(usb.join("idProduct"), "6001\n").unwrap();
            std::fs::write(usb.join("serial"), "FT5ABCDE\n").unwrap();
            std::fs::write(usb.join("product"), "EnOcean USB 300 DC\n").unwrap();
            let class = root.join("class/tty");
            for n in ["ttyUSB0", "ttyS0", "tty1"] {
                std::fs::create_dir_all(class.join(n)).unwrap();
            }
            symlink(&iface, class.join("ttyUSB0/device")).unwrap();
            let serial8250 = root.join("devices/platform/serial8250");
            std::fs::create_dir_all(&serial8250).unwrap();
            symlink(&serial8250, class.join("ttyS0/device")).unwrap();
            // tty1 has no device: a virtual terminal.
            let dev = root.join("dev");
            std::fs::create_dir_all(&dev).unwrap();
            for n in ["ttyUSB0", "ttyS0", "tty1"] {
                std::fs::write(dev.join(n), b"").unwrap();
            }
            let got = ports(&class, &[Path::new("/nonexistent"), &dev]);
            assert_eq!(got.len(), 2, "{got:?}");
            assert!(got[0].path.ends_with("/ttyS0") && got[0].vid.is_none());
            assert!(got[1].path.ends_with("/ttyUSB0"));
            assert_eq!(got[1].usb_ids(), Some((0x0403, 0x6001)));
            assert_eq!(got[1].serial_number.as_deref(), Some("FT5ABCDE"));
            assert_eq!(got[1].product.as_deref(), Some("EnOcean USB 300 DC"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_never_open() {
        for t in ["/dev/tty", "/dev/tty1", "/dev/tty63", "/dev/console", "/dev/pts/0", "/dev/ptmx", "/dev/vcs1"] {
            assert!(is_terminal(t), "{t}");
        }
        for s in ["/dev/ttyUSB0", "/dev/ttyACM0", "/dev/ttyS0", "/dev/ttyAMA0", "/dev/cu.usbserial-1410"] {
            assert!(!is_terminal(s), "{s}");
        }
    }

    #[test]
    fn only_serial_ports_open() {
        let mut s = serial();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("secrets.yaml");
        std::fs::write(&file, b"x").unwrap();
        let f = file.to_string_lossy();
        assert!(matches!(s.open(&f, &Settings::default()), Err(SerialError::Invalid(_))));
        let missing = dir.path().join("ttyUSB9");
        let r = s.open(&missing.to_string_lossy(), &Settings::default());
        if cfg!(unix) {
            assert!(matches!(r, Err(SerialError::NotFound(_))), "{:?}", r.err());
        } else {
            assert!(matches!(r, Err(SerialError::Invalid(_))), "{:?}", r.err());
        }
        assert!(matches!(s.open("COM3", &Settings::baud(0)), Err(SerialError::Invalid(_))));
    }
}
