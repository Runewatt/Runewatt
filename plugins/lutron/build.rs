//! Embed Lutron's published pairing credential if scripts/fetch-lutron-lap.sh
//! fetched it; otherwise embed a clearly marked placeholder.
use std::{env, fs, path::Path};

const PLACEHOLDER_CERT: &str = "-----BEGIN CERTIFICATE-----\nUExBQ0VIT0xERVI=\n-----END CERTIFICATE-----\n";
const PLACEHOLDER_KEY: &str = "-----BEGIN PRIVATE KEY-----\nUExBQ0VIT0xERVI=\n-----END PRIVATE KEY-----\n";

fn main() {
    println!("cargo:rerun-if-changed=assets");
    let out = env::var("OUT_DIR").unwrap();
    let mut real = true;
    for (src, placeholder) in
        [("lap-cert.pem", PLACEHOLDER_CERT), ("lap-key.pem", PLACEHOLDER_KEY), ("lutron-root-ca.pem", "")]
    {
        let p = Path::new("assets").join(src);
        let body = fs::read_to_string(&p).unwrap_or_else(|_| {
            real = false;
            placeholder.to_string()
        });
        fs::write(Path::new(&out).join(src), body).unwrap();
    }
    fs::write(Path::new(&out).join("lap_real.rs"), format!("pub const LAP_IS_REAL: bool = {real};\n")).unwrap();
    if !real {
        println!(
            "cargo:warning=lutron: using a placeholder pairing credential (fine for tests); run scripts/fetch-lutron-lap.sh to pair a real Smart Bridge"
        );
    }
}
