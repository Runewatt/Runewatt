//! Off-site copies of backups (docs/backups.md, Off-site copies): after each backup, a copy goes
//! to an S3-compatible bucket (Backblaze B2, Cloudflare R2, Wasabi, MinIO, Amazon S3), a WebDAV
//! folder (Nextcloud, most NASes) or a plugin that keeps backups (`runewatt:backup`,
//! plugins/backup_store.rs), and the oldest there beyond `keep` are deleted. Backups are
//! encrypted before they leave (backup.rs), and the key never goes with them, so the storage
//! only ever holds files it can't open.
//!
//! S3 requests are signed with AWS Signature Version 4, path-style
//! (`https://<endpoint>/<bucket>/<folder>/<name>`), which every S3-compatible service takes.
//! WebDAV uses Basic authentication. Neither follows redirects, so credentials only go where
//! the address says.

use crate::backups::is_backup_name;
use crate::plugins::PluginSystem;
use crate::plugins::backup_store::PluginStore;
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Where off-site copies go (the `backup_offsite*` settings).
#[derive(Clone, PartialEq, Eq)]
pub struct OffsiteOptions {
    /// `off`, `s3`, `webdav`, or `plugin:<id>` for a plugin that keeps backups.
    pub kind: String,
    /// S3: the endpoint, bucket and an optional folder (`https://s3.example.com/bucket/folder`).
    /// WebDAV: the folder's address.
    pub url: String,
    /// S3's region; empty: worked out from the address.
    pub region: String,
    /// S3's access key id, or WebDAV's user name.
    pub user: String,
    /// S3's secret access key, or WebDAV's password. Never logged or shown.
    pub secret: String,
    /// The newest this many copies are kept there.
    pub keep: u32,
}

impl Default for OffsiteOptions {
    fn default() -> Self {
        Self {
            kind: "off".into(),
            url: String::new(),
            region: String::new(),
            user: String::new(),
            secret: String::new(),
            keep: 7,
        }
    }
}

impl fmt::Debug for OffsiteOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OffsiteOptions")
            .field("kind", &self.kind)
            .field("url", &self.url)
            .field("region", &self.region)
            .field("user", &self.user)
            .field("secret", &if self.secret.is_empty() { "" } else { "(saved)" })
            .field("keep", &self.keep)
            .finish()
    }
}

enum Remote {
    S3 {
        /// `https://host[:port]`.
        origin: String,
        /// `host[:port]`, as signed.
        host: String,
        bucket: String,
        /// `""`, or a folder ending in `/`.
        prefix: String,
        region: String,
        access: String,
        secret: String,
    },
    WebDav {
        /// The folder, ending in `/`.
        base: url::Url,
        user: String,
        pass: String,
    },
    Plugin(PluginStore),
}

/// A place off-site copies go.
pub struct Offsite {
    remote: Remote,
    client: reqwest::Client,
    /// The newest this many copies are kept.
    pub keep: usize,
}

/// How long a request may wait to connect, or between bytes.
const PATIENCE: Duration = Duration::from_secs(120);

/// S3's region for an endpoint: `s3.<region>.<provider>` (Amazon, Backblaze, Wasabi, ...),
/// `auto` for Cloudflare R2, else `us-east-1` (Amazon's default, and MinIO's).
pub fn region_for(host: &str) -> String {
    let host = host.split(':').next().unwrap_or(host).to_ascii_lowercase();
    if host.ends_with(".r2.cloudflarestorage.com") {
        return "auto".into();
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() >= 4 && labels[0] == "s3" {
        return labels[1].to_owned();
    }
    if let Some(r) = labels.first().and_then(|l| l.strip_prefix("s3-")) {
        return r.to_owned();
    }
    "us-east-1".into()
}

impl Offsite {
    /// The configured place, or `None` when copies are off. `plugins` is the plugin system, if
    /// it's on, for a plugin that keeps them.
    pub fn from_options(o: &OffsiteOptions, plugins: Option<&Arc<PluginSystem>>) -> Result<Option<Self>> {
        let kind = o.kind.trim();
        if kind.is_empty() || kind == "off" {
            return Ok(None);
        }
        if let Some(id) = kind.strip_prefix("plugin:") {
            let sys = plugins.ok_or_else(|| anyhow!("plugins are turned off on this server"))?;
            let store = PluginStore::new(sys.clone(), id)?;
            return Ok(Some(Self { remote: Remote::Plugin(store), client: client()?, keep: o.keep.max(1) as usize }));
        }
        let url = url::Url::parse(o.url.trim()).context("the off-site address isn't a web address")?;
        if !matches!(url.scheme(), "https" | "http") || url.host_str().is_none() {
            bail!("the off-site address must start with https://");
        }
        // The password goes with every request: in the clear only on this machine or your own
        // network (a NAS's WebDAV), never across the internet (v0.4 review).
        if url.scheme() == "http" && !on_own_network(&url) {
            bail!(
                "plain http:// sends the password in the clear, so it's only for storage on your own network (an \
                 address like 192.168.1.10 or nas.local): use https:// for anywhere else"
            );
        }
        if !url.username().is_empty() || url.password().is_some() {
            bail!("put the user name and password in their own settings, not in the address");
        }
        if o.user.trim().is_empty() || o.secret.is_empty() {
            bail!("the off-site copy needs a user name (or access key) and a password (or secret key)");
        }
        let host = match url.port() {
            Some(p) => format!("{}:{p}", url.host_str().unwrap_or_default()),
            None => url.host_str().unwrap_or_default().to_owned(),
        };
        let remote = match kind {
            "s3" => {
                let mut segs = url.path_segments().into_iter().flatten().filter(|s| !s.is_empty());
                let bucket =
                    segs.next().ok_or_else(|| anyhow!("put the bucket in the address: https://{host}/<bucket>"))?;
                let bucket = decode(bucket);
                let folder: Vec<String> = segs.map(decode).collect();
                let prefix = if folder.is_empty() { String::new() } else { format!("{}/", folder.join("/")) };
                let region = if o.region.trim().is_empty() { region_for(&host) } else { o.region.trim().to_owned() };
                Remote::S3 {
                    origin: format!("{}://{host}", url.scheme()),
                    host,
                    bucket,
                    prefix,
                    region,
                    access: o.user.trim().to_owned(),
                    secret: o.secret.clone(),
                }
            }
            "webdav" => {
                let mut base = url.clone();
                if !base.path().ends_with('/') {
                    base.set_path(&format!("{}/", base.path()));
                }
                base.set_query(None);
                base.set_fragment(None);
                Remote::WebDav { base, user: o.user.trim().to_owned(), pass: o.secret.clone() }
            }
            k => bail!("off-site copies go to s3 or webdav, not {k:?}"),
        };
        Ok(Some(Self { remote, client: client()?, keep: o.keep.max(1) as usize }))
    }

    /// Where copies go, for people: the address without credentials.
    pub fn place(&self) -> String {
        match &self.remote {
            Remote::S3 { origin, bucket, prefix, .. } => format!("{origin}/{bucket}/{prefix}"),
            Remote::WebDav { base, .. } => base.to_string(),
            Remote::Plugin(p) => p.place(),
        }
    }

    /// The backups there, newest first.
    pub async fn list(&self) -> Result<Vec<String>> {
        let mut names = match &self.remote {
            Remote::S3 { prefix, .. } => {
                let mut names = Vec::new();
                let mut token: Option<String> = None;
                for _ in 0..1000 {
                    let mut query =
                        vec![("list-type".to_owned(), "2".to_owned()), ("prefix".to_owned(), prefix.clone())];
                    if let Some(t) = &token {
                        query.push(("continuation-token".to_owned(), t.clone()));
                    }
                    let body = text_of(self.s3("GET", None, &query, None).await?, MAX_LIST)
                        .await
                        .context("reading the bucket's list")?;
                    for key in tags(&body, "Key") {
                        if let Some(name) = key.strip_prefix(prefix.as_str()) {
                            names.push(name.to_owned());
                        }
                    }
                    token = (tags(&body, "IsTruncated").first().map(String::as_str) == Some("true"))
                        .then(|| tags(&body, "NextContinuationToken").into_iter().next())
                        .flatten();
                    if token.is_none() {
                        break;
                    }
                }
                names
            }
            Remote::WebDav { base, .. } => {
                let body = r#"<?xml version="1.0" encoding="utf-8"?><propfind xmlns="DAV:"><prop><resourcetype/></prop></propfind>"#;
                let resp = self
                    .dav(reqwest::Method::from_bytes(b"PROPFIND").expect("a method"), base.clone())
                    .header("Depth", "1")
                    .header("Content-Type", "application/xml")
                    .body(body)
                    .send()
                    .await
                    .with_context(|| format!("reaching {base}"))?;
                if resp.status() == reqwest::StatusCode::NOT_FOUND {
                    return Ok(Vec::new()); // no folder yet: nothing copied yet
                }
                let text = text_of(checked(resp).await?, MAX_LIST).await.context("reading the folder's list")?;
                tags(&text, "href")
                    .into_iter()
                    .filter_map(|h| h.trim_end_matches('/').rsplit('/').next().map(decode))
                    .collect()
            }
            Remote::Plugin(p) => p.list().await?,
        };
        names.retain(|n| is_backup_name(n));
        names.sort();
        names.dedup();
        names.reverse();
        Ok(names)
    }

    /// Copy the backup at `path` there as `name`.
    pub async fn put(&self, name: &str, path: &Path) -> Result<()> {
        let len = tokio::fs::metadata(path).await.with_context(|| format!("reading {}", path.display()))?.len();
        match &self.remote {
            Remote::S3 { .. } => {
                // Amazon takes at most 5 GiB in one go.
                if len > 5 << 30 {
                    bail!(
                        "the backup is larger than 5 GiB, more than S3 takes in one go; leave history out of scheduled backups"
                    );
                }
                let p = path.to_path_buf();
                let hash = tokio::task::spawn_blocking(move || -> Result<String> {
                    let mut f = std::fs::File::open(&p)?;
                    let mut h = Sha256::new();
                    std::io::copy(&mut f, &mut h)?;
                    Ok(hex::encode(h.finalize()))
                })
                .await
                .map_err(|e| anyhow!("{e}"))??;
                let body = body_of(path).await?;
                self.s3("PUT", Some(name), &[], Some((body, len, hash))).await?;
            }
            Remote::WebDav { base, .. } => {
                let to = base.join(&encode(name, false))?;
                let send = || async {
                    self.dav(reqwest::Method::PUT, to.clone())
                        .header("Content-Length", len)
                        .header("Content-Type", "application/octet-stream")
                        .body(body_of(path).await?)
                        .send()
                        .await
                        .with_context(|| format!("reaching {}", self.place()))
                };
                let mut resp = send().await?;
                // The folder isn't there yet: make it, then try again.
                if matches!(resp.status().as_u16(), 404 | 409) {
                    let made = self
                        .dav(reqwest::Method::from_bytes(b"MKCOL").expect("a method"), base.clone())
                        .send()
                        .await
                        .with_context(|| format!("reaching {}", self.place()))?;
                    if !made.status().is_success() && made.status().as_u16() != 405 {
                        checked(made).await.context("making the folder")?;
                    }
                    resp = send().await?;
                }
                checked(resp).await?;
            }
            Remote::Plugin(p) => p.put(name, path).await?,
        }
        Ok(())
    }

    /// Bring the copy `name` back, into `out`.
    pub async fn get(&self, name: &str, mut out: tokio::fs::File) -> Result<()> {
        use futures::StreamExt;
        use tokio::io::AsyncWriteExt;
        let resp = match &self.remote {
            Remote::Plugin(p) => return p.get(name, out).await,
            Remote::S3 { .. } => self.s3("GET", Some(name), &[], None).await?,
            Remote::WebDav { base, .. } => {
                let from = base.join(&encode(name, false))?;
                checked(
                    self.dav(reqwest::Method::GET, from)
                        .send()
                        .await
                        .with_context(|| format!("reaching {}", self.place()))?,
                )
                .await?
            }
        };
        let mut stream = resp.bytes_stream();
        let mut total = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| anyhow!("the download was cut off: {e}"))?;
            total += chunk.len() as u64;
            if total > crate::backups::MAX_UPLOAD {
                bail!("that file is larger than any backup");
            }
            out.write_all(&chunk).await?;
        }
        out.flush().await?;
        out.sync_all().await?;
        Ok(())
    }

    /// Delete the copy `name`.
    pub async fn delete(&self, name: &str) -> Result<()> {
        match &self.remote {
            Remote::S3 { .. } => {
                self.s3("DELETE", Some(name), &[], None).await?;
            }
            Remote::WebDav { base, .. } => {
                let at = base.join(&encode(name, false))?;
                let resp = self
                    .dav(reqwest::Method::DELETE, at)
                    .send()
                    .await
                    .with_context(|| format!("reaching {}", self.place()))?;
                if resp.status() != reqwest::StatusCode::NOT_FOUND {
                    checked(resp).await?;
                }
            }
            Remote::Plugin(p) => p.delete(name).await?,
        }
        Ok(())
    }

    fn dav(&self, method: reqwest::Method, url: url::Url) -> reqwest::RequestBuilder {
        let Remote::WebDav { user, pass, .. } = &self.remote else { unreachable!("a WebDAV request to S3") };
        self.client.request(method, url).basic_auth(user, Some(pass))
    }

    /// A signed S3 request: on the bucket, or on the object `name` in the folder.
    async fn s3(
        &self,
        method: &str,
        name: Option<&str>,
        query: &[(String, String)],
        body: Option<(reqwest::Body, u64, String)>,
    ) -> Result<reqwest::Response> {
        let Remote::S3 { origin, host, bucket, prefix, region, access, secret } = &self.remote else {
            unreachable!("an S3 request to WebDAV")
        };
        let path = match name {
            Some(n) => format!("/{}/{}", encode(bucket, false), encode(&format!("{prefix}{n}"), true)),
            None => format!("/{}", encode(bucket, false)),
        };
        let (body, len, hash) = match body {
            Some((b, len, hash)) => (Some(b), Some(len), hash),
            None => (None, None, hex::encode(Sha256::digest(b""))),
        };
        let signed = sign(
            &Request { method, host, path: &path, query, headers: &[], payload: &hash },
            region,
            access,
            secret,
            Utc::now(),
        );
        let qs = canonical_query(query);
        let url = if qs.is_empty() { format!("{origin}{path}") } else { format!("{origin}{path}?{qs}") };
        let mut req = self.client.request(reqwest::Method::from_bytes(method.as_bytes())?, url);
        for (k, v) in signed {
            req = req.header(k, v);
        }
        if let Some(len) = len {
            req = req.header("Content-Length", len).header("Content-Type", "application/octet-stream");
        }
        if let Some(b) = body {
            req = req.body(b);
        }
        let resp = req.send().await.with_context(|| format!("reaching {origin}"))?;
        if method == "DELETE" && resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(resp);
        }
        checked(resp).await
    }
}

/// The HTTP client requests to storage go through: no redirects, so credentials only go to
/// the address given.
fn client() -> Result<reqwest::Client> {
    // The server installs it as it starts; this is for the command line and tests.
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(PATIENCE)
        .user_agent(concat!("Runewatt/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("making an HTTP client")
}

/// A file as a request body, read as it's sent.
async fn body_of(path: &Path) -> Result<reqwest::Body> {
    let file = tokio::fs::File::open(path).await.with_context(|| format!("opening {}", path.display()))?;
    Ok(reqwest::Body::wrap_stream(crate::backups::file_stream(file)))
}

/// Most of a list answer read: 64 MiB is hundreds of thousands of names.
const MAX_LIST: usize = 64 << 20;
/// Most of an error answer read.
const MAX_ERROR: usize = 64 << 10;

/// A response's text, up to `max` bytes; more is an error.
async fn text_of(resp: reqwest::Response, max: usize) -> Result<String> {
    use futures::StreamExt;
    let mut body = Vec::new();
    let mut s = resp.bytes_stream();
    while let Some(chunk) = s.next().await {
        let chunk = chunk?;
        if body.len() + chunk.len() > max {
            bail!("the storage's answer is larger than {} MiB", max >> 20);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// Whether `url` is on this machine or the local network: a loopback, private or link-local
/// address, or a name that only means something locally (`nas.local`, `nas.lan`, `nas`).
fn on_own_network(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        Some(url::Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            !d.contains('.')
                || [".local", ".lan", ".home.arpa", ".internal", ".localhost"].iter().any(|s| d.ends_with(s))
        }
        None => false,
    }
}

/// The response, or an error saying what the storage said.
async fn checked(resp: reqwest::Response) -> Result<reqwest::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = text_of(resp, MAX_ERROR).await.unwrap_or_default();
    // S3 says why in an <Error>'s <Message>. Other answers aren't repeated: the address may be
    // anything an admin typed, and this isn't a way to read what's there (v0.4 review).
    let why = if text.contains("<Error>") { tags(&text, "Message").into_iter().next() } else { None };
    let why: String = why.unwrap_or_default().chars().take(200).collect();
    let hint = match status.as_u16() {
        401 | 403 => " (check the user name or access key, and the password or secret key)",
        404 => " (check the address, and the bucket's name)",
        301 | 307 | 308 => " (the storage wants another address: for S3, check the region and endpoint)",
        _ => "",
    };
    let why = why.trim();
    if why.is_empty() {
        bail!("the storage answered {status}{hint}");
    }
    bail!("the storage answered {status}: {why}{hint}")
}

/// The text inside each `<tag>...</tag>` (any namespace prefix), with XML's escapes undone.
fn tags(xml: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(end) = rest.find('>') else { break };
        let head = rest[..end].split_whitespace().next().unwrap_or_default();
        let local = head.rsplit(':').next().unwrap_or(head);
        if local.eq_ignore_ascii_case(tag) && !head.starts_with('/') {
            let body = &rest[end + 1..];
            let close = format!("</{head}>");
            if let Some(stop) = body.find(&close) {
                out.push(unescape(&body[..stop]));
                rest = &body[stop..];
                continue;
            }
        }
        rest = &rest[end..];
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Percent-decoding of a path segment.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Percent-encoding as AWS wants it: everything but `A-Za-z0-9-_.~` (and `/`, if kept).
fn encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b'/' if keep_slash => out.push('/'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn canonical_query(query: &[(String, String)]) -> String {
    let mut q: Vec<(String, String)> = query.iter().map(|(k, v)| (encode(k, false), encode(v, false))).collect();
    q.sort();
    q.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
}

/// An S3 request to sign.
struct Request<'a> {
    method: &'a str,
    host: &'a str,
    /// Already encoded.
    path: &'a str,
    query: &'a [(String, String)],
    /// Headers to sign besides `host`, `x-amz-date` and `x-amz-content-sha256`.
    headers: &'a [(&'a str, &'a str)],
    /// The body's SHA-256, in hex.
    payload: &'a str,
}

/// AWS Signature Version 4: the headers to send (`x-amz-date`, `x-amz-content-sha256`,
/// `Authorization`).
fn sign(r: &Request<'_>, region: &str, access: &str, secret: &str, now: DateTime<Utc>) -> Vec<(String, String)> {
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let day = now.format("%Y%m%d").to_string();
    let mut headers: Vec<(String, String)> = vec![
        ("host".into(), r.host.to_owned()),
        ("x-amz-content-sha256".into(), r.payload.to_owned()),
        ("x-amz-date".into(), amz_date.clone()),
    ];
    headers.extend(r.headers.iter().map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned())));
    headers.sort();
    let canonical_headers: String = headers.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let signed_headers = headers.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
    let canonical = format!(
        "{}\n{}\n{}\n{canonical_headers}\n{signed_headers}\n{}",
        r.method,
        r.path,
        canonical_query(r.query),
        r.payload
    );
    let scope = format!("{day}/{region}/s3/aws4_request");
    let to_sign =
        format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}", hex::encode(Sha256::digest(canonical.as_bytes())));
    let mac = |key: &[u8], data: &str| {
        let mut m = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key");
        m.update(data.as_bytes());
        m.finalize().into_bytes().to_vec()
    };
    let k = mac(format!("AWS4{secret}").as_bytes(), &day);
    let k = mac(&k, region);
    let k = mac(&k, "s3");
    let k = mac(&k, "aws4_request");
    let signature = hex::encode(mac(&k, &to_sign));
    vec![
        ("x-amz-date".into(), amz_date),
        ("x-amz-content-sha256".into(), r.payload.to_owned()),
        (
            "Authorization".into(),
            format!(
                "AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
            ),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Amazon's own example ("Example: GET Object", Signature Version 4 for S3).
    #[test]
    fn signatures_match_amazons_example() {
        let now = DateTime::parse_from_rfc3339("2013-05-24T00:00:00Z").unwrap().with_timezone(&Utc);
        let empty = hex::encode(Sha256::digest(b""));
        let r = Request {
            method: "GET",
            host: "examplebucket.s3.amazonaws.com",
            path: "/test.txt",
            query: &[],
            headers: &[("Range", "bytes=0-9")],
            payload: &empty,
        };
        let h = sign(&r, "us-east-1", "AKIAIOSFODNN7EXAMPLE", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", now);
        let auth = &h.iter().find(|(k, _)| k == "Authorization").unwrap().1;
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
             SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
             Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn regions_come_from_the_address() {
        assert_eq!(region_for("s3.eu-central-003.backblazeb2.com"), "eu-central-003");
        assert_eq!(region_for("s3.us-west-1.amazonaws.com"), "us-west-1");
        assert_eq!(region_for("s3.amazonaws.com"), "us-east-1");
        assert_eq!(region_for("abc123.r2.cloudflarestorage.com"), "auto");
        assert_eq!(region_for("s3.eu-central-1.wasabisys.com"), "eu-central-1");
        assert_eq!(region_for("minio.local:9000"), "us-east-1");
    }

    #[test]
    fn settings_are_checked_and_secrets_never_shown() {
        let o = |kind: &str, url: &str| OffsiteOptions {
            kind: kind.into(),
            url: url.into(),
            user: "key".into(),
            secret: "s3cret".into(),
            ..Default::default()
        };
        assert!(Offsite::from_options(&OffsiteOptions::default(), None).unwrap().is_none());
        let s = Offsite::from_options(&o("s3", "https://s3.example.com/bucket/house/backups"), None).unwrap().unwrap();
        assert_eq!(s.place(), "https://s3.example.com/bucket/house/backups/");
        let Remote::S3 { bucket, prefix, region, .. } = &s.remote else { panic!() };
        assert_eq!((bucket.as_str(), prefix.as_str(), region.as_str()), ("bucket", "house/backups/", "us-east-1"));
        let d = Offsite::from_options(&o("webdav", "https://cloud.example.com/dav/Backups"), None).unwrap().unwrap();
        assert_eq!(d.place(), "https://cloud.example.com/dav/Backups/");
        let err = |kind: &str, url: &str| Offsite::from_options(&o(kind, url), None).err().unwrap().to_string();
        assert!(err("s3", "https://s3.example.com").contains("bucket"));
        assert!(err("s3", "ftp://x/y").contains("https"));
        assert!(err("webdav", "https://me:pw@x/y").contains("own settings"));
        assert!(err("plugin:acme.dropbox", "").contains("plugins are turned off"));
        // Plain http only on this machine or the local network.
        assert!(err("webdav", "http://cloud.example.com/dav").contains("in the clear"));
        assert!(err("s3", "http://8.8.8.8:9000/bucket").contains("in the clear"));
        for local in [
            "http://127.0.0.1:9000/b",
            "http://192.168.1.10:5005/dav",
            "http://nas.local/dav",
            "http://nas/dav",
            "http://[fd00::1]/b",
        ] {
            assert!(Offsite::from_options(&o("webdav", local), None).is_ok(), "{local}");
        }
        assert!(!format!("{:?}", o("s3", "https://x/b")).contains("s3cret"));
    }

    #[test]
    fn lists_are_read_from_s3_and_webdav_answers() {
        let s3 = "<ListBucketResult><IsTruncated>false</IsTruncated><Contents><Key>h/runewatt-20261128-030000.rwbackup</Key></Contents>\
                  <Contents><Key>h/a&amp;b</Key></Contents></ListBucketResult>";
        assert_eq!(tags(s3, "Key"), ["h/runewatt-20261128-030000.rwbackup", "h/a&b"]);
        assert_eq!(tags(s3, "IsTruncated"), ["false"]);
        let dav = "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>/dav/Backups/</d:href></d:response>\
                   <d:response><D:href>/dav/Backups/runewatt-20261128-030000.rwbackup</D:href></d:response></d:multistatus>";
        assert_eq!(tags(dav, "href"), ["/dav/Backups/", "/dav/Backups/runewatt-20261128-030000.rwbackup"]);
        assert_eq!(tags("<D:href>/x/runewatt-1.rwbackup</D:href>", "href"), ["/x/runewatt-1.rwbackup"]);
        assert_eq!(decode("My%20Backups"), "My Backups");
        assert_eq!(encode("a b/c", true), "a%20b/c");
    }
}
