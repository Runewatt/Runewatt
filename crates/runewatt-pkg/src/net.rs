//! Network fetchers: `https` release assets and OCI registries (ghcr.io), plus
//! `rwp push` (publish a package as a CNCF wasm OCI artifact).
//!
//! Everything fetched is verified by digest before it's returned:
//!
//! * **OCI** sources must be pinned by digest (`registry/repo@sha256:…`). The
//!   manifest is fetched by that digest and its bytes are hashed; the Runewatt
//!   package layer (`application/vnd.runewatt.package.v1+zip`) is selected by
//!   media type, size-capped, and its digest checked. Anonymous bearer-token
//!   auth (the `WWW-Authenticate: Bearer realm=…` dance ghcr.io uses) is built in.
//! * **https** sources are size-capped; redirects are followed only to the same
//!   host or to an explicit allowlist (GitHub release-asset CDNs by default).
//!   The installer then checks the bytes against the index's `package_sha256`.
//!
//! Requests never go to private/loopback/link-local addresses unless
//! `allow_insecure_loopback` is set (tests, local registries). When an HTTP(S)
//! proxy is configured the proxy resolves names, so the pre-check runs on our
//! own resolution when available and is otherwise best-effort.

use crate::error::{Error, Result};
use crate::index::{OCI_CONFIG_MEDIA_TYPE, OCI_PACKAGE_LAYER_MEDIA_TYPE, OCI_WASM_LAYER_MEDIA_TYPE, Source};
use crate::package::{Package, PackageLimits};
use crate::util::sha256_digest;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

pub const OCI_MANIFEST_MEDIA_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";
const MAX_REDIRECTS: usize = 5;

/// Fetcher configuration.
#[derive(Debug, Clone)]
pub struct NetConfig {
    /// Hard cap on a package download (default: the `.rwp` archive limit, 64 MiB).
    pub max_package_bytes: u64,
    /// Cap on OCI manifests, token responses, index files (default 4 MiB).
    pub max_metadata_bytes: u64,
    /// Per-request timeout.
    pub timeout: Duration,
    /// Allow `http://` and private addresses for loopback hosts only
    /// (`127.0.0.1`, `::1`, `localhost`). Tests and local registries.
    pub allow_insecure_loopback: bool,
    /// Extra hosts an `https` source may redirect to.
    pub https_redirect_hosts: Vec<String>,
    /// Honor `HTTPS_PROXY`/`NO_PROXY` from the environment. Through a proxy the address
    /// policy can't be enforced locally (the proxy resolves names), so only https and
    /// IP-literal checks apply; the server leaves this off by default (gate L-7).
    pub use_env_proxy: bool,
    /// Base directory for `file` sources (None = refuse file sources).
    pub file_base: Option<PathBuf>,
    /// Optional registry credentials (`username`, `password`/token) by registry host,
    /// used for `push` and private pulls.
    pub credentials: HashMap<String, (String, String)>,
}

impl Default for NetConfig {
    fn default() -> Self {
        NetConfig {
            max_package_bytes: PackageLimits::default().max_archive_bytes,
            max_metadata_bytes: 4 << 20,
            timeout: Duration::from_secs(60),
            allow_insecure_loopback: false,
            https_redirect_hosts: vec![
                "objects.githubusercontent.com".into(),
                "release-assets.githubusercontent.com".into(),
                "github-releases.githubusercontent.com".into(),
            ],
            use_env_proxy: true,
            file_base: None,
            credentials: HashMap::new(),
        }
    }
}

/// Async fetcher for `file`, `https` and `oci` sources.
pub struct NetFetcher {
    cfg: NetConfig,
    client: reqwest::Client,
    proxied: bool,
    tokens: Mutex<HashMap<String, String>>,
}

/// Install rustls' ring provider if none is installed yet (no-op otherwise).
pub fn ensure_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

impl NetFetcher {
    pub fn new(cfg: NetConfig) -> Result<Self> {
        ensure_crypto_provider();
        let mut b = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(cfg.timeout)
            .connect_timeout(Duration::from_secs(15))
            .user_agent(concat!("runewatt-pkg/", env!("CARGO_PKG_VERSION")));
        let proxied = cfg.use_env_proxy
            && ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]
                .iter()
                .any(|k| std::env::var(k).is_ok_and(|v| !v.is_empty()));
        if !cfg.use_env_proxy {
            b = b.no_proxy();
        }
        b = b.dns_resolver(std::sync::Arc::new(PublicOnly { allow_loopback: cfg.allow_insecure_loopback }));
        let client = b.build().map_err(|e| Error::Fetch(e.to_string()))?;
        Ok(NetFetcher { cfg, client, proxied, tokens: Mutex::new(HashMap::new()) })
    }

    pub fn config(&self) -> &NetConfig {
        &self.cfg
    }

    /// Fetch package bytes for any source.
    pub async fn fetch(&self, source: &Source) -> Result<Vec<u8>> {
        source.validate()?;
        match source {
            Source::File { path } => {
                let base =
                    self.cfg.file_base.as_ref().ok_or_else(|| Error::Fetch("file sources are disabled".into()))?;
                let p = base.join(path);
                let meta = std::fs::metadata(&p)?;
                if meta.len() > self.cfg.max_package_bytes {
                    return Err(Error::Limit(format!("{} is {} bytes", p.display(), meta.len())));
                }
                Ok(std::fs::read(p)?)
            }
            Source::Https { url } => self.fetch_https(url, self.cfg.max_package_bytes).await,
            Source::Oci { reference } => self.pull_oci(reference).await,
        }
    }

    // ---------------------------------------------------------------- https

    /// GET an https URL with the redirect allowlist and a size cap.
    pub async fn fetch_https(&self, url: &str, cap: u64) -> Result<Vec<u8>> {
        self.fetch_https_with(url, cap, &[]).await
    }

    /// [`fetch_https`](Self::fetch_https) with extra request headers (an API token, say). They
    /// go to the starting host only: a redirect to another host (a CDN with a signed link)
    /// is followed without them.
    pub async fn fetch_https_with(&self, url: &str, cap: u64, headers: &[(&str, &str)]) -> Result<Vec<u8>> {
        let start = reqwest::Url::parse(url).map_err(|e| Error::Fetch(format!("bad url {url}: {e}")))?;
        let origin_host = start.host_str().unwrap_or_default().to_ascii_lowercase();
        let mut url = start;
        for _ in 0..=MAX_REDIRECTS {
            self.check_url(&url).await?;
            let mut req = self.client.get(url.clone());
            if url.host_str().is_some_and(|h| h.eq_ignore_ascii_case(&origin_host)) {
                for (k, v) in headers {
                    req = req.header(*k, *v);
                }
            }
            let resp = req.send().await.map_err(|e| Error::Fetch(format!("GET {url}: {e}")))?;
            if resp.status().is_redirection() {
                let next = redirect_target(&url, &resp)?;
                let host = next.host_str().unwrap_or_default().to_ascii_lowercase();
                if host != origin_host && !self.cfg.https_redirect_hosts.iter().any(|h| h.eq_ignore_ascii_case(&host)) {
                    return Err(Error::Fetch(format!("refusing redirect from {origin_host} to {host}")));
                }
                url = next;
                continue;
            }
            if !resp.status().is_success() {
                return Err(Error::Fetch(format!("GET {url}: HTTP {}", resp.status())));
            }
            return read_capped(resp, cap).await;
        }
        Err(Error::Fetch(format!("too many redirects fetching {url}")))
    }

    /// Scheme and address policy for every request we make.
    async fn check_url(&self, url: &reqwest::Url) -> Result<()> {
        let host = url.host_str().ok_or_else(|| Error::Fetch(format!("no host in {url}")))?;
        let loopback = is_loopback_host(host);
        match url.scheme() {
            "https" => {}
            "http" if loopback && self.cfg.allow_insecure_loopback => {}
            s => return Err(Error::Fetch(format!("scheme {s} not allowed for {url}"))),
        }
        if loopback && self.cfg.allow_insecure_loopback {
            return Ok(());
        }
        let host_trim = host.trim_start_matches('[').trim_end_matches(']');
        let addrs: Vec<IpAddr> = match host_trim.parse::<IpAddr>() {
            Ok(ip) => vec![ip],
            Err(_) => {
                let port = url.port_or_known_default().unwrap_or(443);
                match tokio::net::lookup_host((host_trim, port)).await {
                    Ok(it) => it.map(|sa| sa.ip()).collect(),
                    // Behind a proxy we may have no local DNS; the proxy resolves.
                    Err(_) if self.proxied => return Ok(()),
                    Err(e) => return Err(Error::Fetch(format!("resolving {host}: {e}"))),
                }
            }
        };
        if let Some(bad) = addrs.iter().find(|ip| !is_public(ip)) {
            return Err(Error::Fetch(format!("{host} resolves to non-public address {bad}")));
        }
        Ok(())
    }

    // ------------------------------------------------------------------ oci

    /// Pull the Runewatt package layer of a digest-pinned OCI artifact.
    pub async fn pull_oci(&self, reference: &str) -> Result<Vec<u8>> {
        let r = OciRef::parse(reference)?;
        let digest = r
            .digest
            .clone()
            .ok_or_else(|| Error::Fetch(format!("OCI reference must be pinned by digest: {reference}")))?;
        let manifest_bytes = self.oci_get_manifest(&r, &digest).await?;
        let manifest: OciManifest =
            serde_json::from_slice(&manifest_bytes).map_err(|e| Error::Fetch(format!("bad OCI manifest: {e}")))?;
        if manifest.schema_version != 2 {
            return Err(Error::Fetch(format!("unsupported OCI schemaVersion {}", manifest.schema_version)));
        }
        if manifest.media_type.as_deref().is_some_and(|m| m != OCI_MANIFEST_MEDIA_TYPE) {
            return Err(Error::Fetch(format!("not an OCI image manifest: {:?}", manifest.media_type)));
        }
        if manifest.config.media_type != OCI_CONFIG_MEDIA_TYPE {
            return Err(Error::Fetch(format!(
                "not a wasm artifact (config media type {})",
                manifest.config.media_type
            )));
        }
        let layers: Vec<&OciDescriptor> =
            manifest.layers.iter().filter(|l| l.media_type == OCI_PACKAGE_LAYER_MEDIA_TYPE).collect();
        let layer = match layers.as_slice() {
            [one] => *one,
            [] => return Err(Error::Fetch(format!("artifact has no {OCI_PACKAGE_LAYER_MEDIA_TYPE} layer"))),
            _ => return Err(Error::Fetch("artifact has more than one Runewatt package layer".into())),
        };
        if layer.size > self.cfg.max_package_bytes {
            return Err(Error::Limit(format!("package layer is {} bytes", layer.size)));
        }
        valid_digest(&layer.digest)?;
        let bytes = self.oci_get_blob(&r, &layer.digest, layer.size).await?;
        Ok(bytes)
    }

    async fn oci_get_manifest(&self, r: &OciRef, digest: &str) -> Result<Vec<u8>> {
        let url = format!("{}/v2/{}/manifests/{digest}", r.base(self.insecure(&r.registry)), r.repository);
        let resp = self
            .oci_send(r, "pull", |c, auth| {
                let mut q = c.get(&url).header("Accept", OCI_MANIFEST_MEDIA_TYPE);
                if let Some(a) = auth {
                    q = q.bearer_auth(a);
                }
                q
            })
            .await?;
        if !resp.status().is_success() {
            return Err(Error::Fetch(format!("GET manifest {}: HTTP {}", r, resp.status())));
        }
        let bytes = read_capped(resp, self.cfg.max_metadata_bytes).await?;
        let actual = sha256_digest(&bytes);
        if actual != digest {
            return Err(Error::Digest { what: format!("OCI manifest {r}"), expected: digest.into(), actual });
        }
        Ok(bytes)
    }

    async fn oci_get_blob(&self, r: &OciRef, digest: &str, size: u64) -> Result<Vec<u8>> {
        let url = format!("{}/v2/{}/blobs/{digest}", r.base(self.insecure(&r.registry)), r.repository);
        let resp = self
            .oci_send(r, "pull", |c, auth| {
                let mut q = c.get(&url);
                if let Some(a) = auth {
                    q = q.bearer_auth(a);
                }
                q
            })
            .await?;
        // Registries commonly redirect blobs to a CDN (ghcr -> pkg-containers).
        // Content is digest-checked, so any public https host is acceptable, but
        // credentials are never forwarded.
        let mut resp = resp;
        let mut current = reqwest::Url::parse(&url).map_err(|e| Error::Fetch(e.to_string()))?;
        for _ in 0..MAX_REDIRECTS {
            if !resp.status().is_redirection() {
                break;
            }
            let next = redirect_target(&current, &resp)?;
            self.check_url(&next).await?;
            resp = self.client.get(next.clone()).send().await.map_err(|e| Error::Fetch(format!("GET {next}: {e}")))?;
            current = next;
        }
        if !resp.status().is_success() {
            return Err(Error::Fetch(format!("GET blob {digest}: HTTP {}", resp.status())));
        }
        let bytes = read_capped(resp, size.min(self.cfg.max_package_bytes)).await?;
        if bytes.len() as u64 != size {
            return Err(Error::Fetch(format!("blob {digest} is {} bytes, manifest says {size}", bytes.len())));
        }
        let actual = sha256_digest(&bytes);
        if actual != digest {
            return Err(Error::Digest { what: format!("OCI blob in {r}"), expected: digest.into(), actual });
        }
        Ok(bytes)
    }

    fn insecure(&self, registry: &str) -> bool {
        self.cfg.allow_insecure_loopback
            && is_loopback_host(registry.rsplit_once(':').map(|(h, _)| h).unwrap_or(registry))
    }

    /// Send a registry request, doing the bearer-token challenge on 401.
    async fn oci_send(
        &self,
        r: &OciRef,
        action: &str,
        build: impl Fn(&reqwest::Client, Option<&str>) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response> {
        let base = reqwest::Url::parse(&r.base(self.insecure(&r.registry))).map_err(|e| Error::Fetch(e.to_string()))?;
        self.check_url(&base).await?;
        let scope = format!("repository:{}:{action}", r.repository);
        let cached = self.tokens.lock().unwrap().get(&format!("{}|{scope}", r.registry)).cloned();
        let resp =
            build(&self.client, cached.as_deref()).send().await.map_err(|e| Error::Fetch(format!("{r}: {e}")))?;
        if resp.status() != reqwest::StatusCode::UNAUTHORIZED {
            return Ok(resp);
        }
        let challenge = resp
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| Error::Fetch(format!("{r}: 401 without WWW-Authenticate")))?
            .to_string();
        let token = self.fetch_token(r, &challenge, &scope).await?;
        self.tokens.lock().unwrap().insert(format!("{}|{scope}", r.registry), token.clone());
        let resp = build(&self.client, Some(&token)).send().await.map_err(|e| Error::Fetch(format!("{r}: {e}")))?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED || resp.status() == reqwest::StatusCode::FORBIDDEN {
            return Err(Error::Fetch(format!("{r}: registry refused credentials ({})", resp.status())));
        }
        Ok(resp)
    }

    async fn fetch_token(&self, r: &OciRef, challenge: &str, scope: &str) -> Result<String> {
        let params = parse_bearer_challenge(challenge)
            .ok_or_else(|| Error::Fetch(format!("unsupported auth challenge: {challenge}")))?;
        let realm = params.get("realm").ok_or_else(|| Error::Fetch("auth challenge has no realm".into()))?;
        let mut url = reqwest::Url::parse(realm).map_err(|e| Error::Fetch(format!("bad realm {realm}: {e}")))?;
        self.check_url(&url).await?;
        {
            let mut q = url.query_pairs_mut();
            if let Some(s) = params.get("service") {
                q.append_pair("service", s);
            }
            q.append_pair("scope", scope);
        }
        let mut req = self.client.get(url.clone());
        if let Some((u, p)) = self.cfg.credentials.get(&r.registry) {
            let origin = reqwest::Url::parse(&r.base(self.cfg.allow_insecure_loopback))
                .map_err(|_| Error::Fetch("invalid registry origin".into()))?;
            if !credential_realm_allowed(&origin, &url) {
                return Err(Error::Fetch("registry requested credentials at an untrusted token endpoint".into()));
            }
            req = req.basic_auth(u, Some(p));
        }
        let resp = req.send().await.map_err(|e| Error::Fetch(format!("token {url}: {e}")))?;
        if !resp.status().is_success() {
            return Err(Error::Fetch(format!(
                "token endpoint {}: HTTP {}",
                url.host_str().unwrap_or(""),
                resp.status()
            )));
        }
        let body = read_capped(resp, 1 << 20).await?;
        #[derive(Deserialize)]
        struct Tok {
            token: Option<String>,
            access_token: Option<String>,
        }
        let t: Tok = serde_json::from_slice(&body).map_err(|e| Error::Fetch(format!("bad token response: {e}")))?;
        t.token
            .or(t.access_token)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| Error::Fetch("token response has no token".into()))
    }

    // ----------------------------------------------------------------- push

    /// Publish `.rwp` bytes as a CNCF wasm OCI artifact at `repo_ref`
    /// (`registry/owner/name`, optionally `:tag`; default tag = package version).
    /// Returns the digest-pinned reference to put in an index.
    pub async fn push_package(&self, repo_ref: &str, rwp: &[u8]) -> Result<PushResult> {
        let pkg = Package::from_bytes(rwp, &PackageLimits::default())?;
        let m = pkg.manifest();
        let mut r = OciRef::parse(repo_ref)?;
        if r.digest.is_some() {
            return Err(Error::Fetch("push target must be a repository or tag, not a digest".into()));
        }
        let tag = r.tag.take().unwrap_or_else(|| m.version.to_string());
        if !valid_tag(&tag) {
            return Err(Error::Fetch(format!("invalid OCI tag {tag:?}")));
        }
        let wasm = pkg.wasm().to_vec();
        let wasm_digest = sha256_digest(&wasm);
        let config = WasmConfig {
            architecture: "wasm".into(),
            os: "wasip2".into(),
            layer_digests: vec![wasm_digest.clone()],
            component: WasmComponent { target: format!("runewatt:plugin/plugin@{}", m.api) },
        };
        let config_bytes = serde_json::to_vec(&config)?;
        let mut annotations = BTreeMap::new();
        annotations.insert("org.opencontainers.image.title".to_string(), m.name.clone());
        annotations.insert("org.opencontainers.image.version".to_string(), m.version.to_string());
        if let Some(src) = &m.repository {
            annotations.insert("org.opencontainers.image.source".to_string(), src.clone());
        }
        annotations.insert("dev.runewatt.plugin.id".to_string(), m.id.clone());
        annotations.insert("dev.runewatt.plugin.manifest-digest".to_string(), pkg.digest().to_string());
        let desc = |media: &str, bytes: &[u8], title: Option<String>| OciDescriptor {
            media_type: media.into(),
            digest: sha256_digest(bytes),
            size: bytes.len() as u64,
            annotations: title
                .map(|t| BTreeMap::from([("org.opencontainers.image.title".to_string(), t)]))
                .unwrap_or_default(),
        };
        let manifest = OciManifest {
            schema_version: 2,
            media_type: Some(OCI_MANIFEST_MEDIA_TYPE.into()),
            config: desc(OCI_CONFIG_MEDIA_TYPE, &config_bytes, None),
            layers: vec![
                desc(OCI_WASM_LAYER_MEDIA_TYPE, &wasm, Some(m.entry.clone())),
                desc(OCI_PACKAGE_LAYER_MEDIA_TYPE, rwp, Some(format!("{}-{}.rwp", m.id, m.version))),
            ],
            annotations,
        };
        let manifest_bytes = serde_json::to_vec(&manifest)?;
        for (bytes, label) in [(&config_bytes, "config"), (&wasm, "wasm"), (&rwp.to_vec(), "package")] {
            self.push_blob(&r, bytes).await.map_err(|e| Error::Fetch(format!("uploading {label}: {e}")))?;
        }
        let url = format!("{}/v2/{}/manifests/{tag}", r.base(self.insecure(&r.registry)), r.repository);
        let resp = self
            .oci_send(&r, "pull,push", |c, auth| {
                let mut q = c.put(&url).header("Content-Type", OCI_MANIFEST_MEDIA_TYPE).body(manifest_bytes.clone());
                if let Some(a) = auth {
                    q = q.bearer_auth(a);
                }
                q
            })
            .await?;
        if !resp.status().is_success() {
            return Err(Error::Fetch(format!("PUT manifest: HTTP {}", resp.status())));
        }
        let digest = sha256_digest(&manifest_bytes);
        if let Some(server) = resp.headers().get("Docker-Content-Digest").and_then(|v| v.to_str().ok())
            && server != digest
        {
            return Err(Error::Fetch(format!("registry stored manifest as {server}, expected {digest}")));
        }
        Ok(PushResult {
            reference: format!("{}/{}@{digest}", r.registry, r.repository),
            tag_reference: format!("{}/{}:{tag}", r.registry, r.repository),
            manifest_digest: digest,
            package_sha256: sha256_digest(rwp),
            package_manifest_digest: pkg.digest().to_string(),
        })
    }

    async fn push_blob(&self, r: &OciRef, bytes: &[u8]) -> Result<()> {
        let digest = sha256_digest(bytes);
        let base = r.base(self.insecure(&r.registry));
        let head_url = format!("{base}/v2/{}/blobs/{digest}", r.repository);
        let head = self
            .oci_send(r, "pull,push", |c, auth| {
                let mut q = c.head(&head_url);
                if let Some(a) = auth {
                    q = q.bearer_auth(a);
                }
                q
            })
            .await?;
        if head.status().is_success() {
            return Ok(());
        }
        let start_url = format!("{base}/v2/{}/blobs/uploads/", r.repository);
        let start = self
            .oci_send(r, "pull,push", |c, auth| {
                let mut q = c.post(&start_url).header("Content-Length", "0");
                if let Some(a) = auth {
                    q = q.bearer_auth(a);
                }
                q
            })
            .await?;
        if start.status() != reqwest::StatusCode::ACCEPTED {
            return Err(Error::Fetch(format!("start upload: HTTP {}", start.status())));
        }
        let loc = start
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| Error::Fetch("upload without Location".into()))?;
        let mut put = reqwest::Url::parse(&base)
            .and_then(|b| b.join(loc))
            .map_err(|e| Error::Fetch(format!("bad upload location: {e}")))?;
        if put.host_str() != reqwest::Url::parse(&base).ok().as_ref().and_then(|b| b.host_str()) {
            return Err(Error::Fetch("upload location points to another host".into()));
        }
        put.query_pairs_mut().append_pair("digest", &digest);
        let body = bytes.to_vec();
        let resp = self
            .oci_send(r, "pull,push", |c, auth| {
                let mut q = c.put(put.clone()).header("Content-Type", "application/octet-stream").body(body.clone());
                if let Some(a) = auth {
                    q = q.bearer_auth(a);
                }
                q
            })
            .await?;
        if resp.status() != reqwest::StatusCode::CREATED {
            return Err(Error::Fetch(format!("finish upload: HTTP {}", resp.status())));
        }
        Ok(())
    }
}

/// Result of [`NetFetcher::push_package`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushResult {
    /// `registry/repo@sha256:…` — what goes in the index.
    pub reference: String,
    pub tag_reference: String,
    /// Digest of the OCI manifest (what GitHub attestations with
    /// `push-to-registry` attest).
    pub manifest_digest: String,
    /// sha256 of the `.rwp` bytes (the index's `package_sha256`).
    pub package_sha256: String,
    /// The package's own identity (manifest digest).
    pub package_manifest_digest: String,
}

/// A synchronous [`crate::Fetcher`] over [`NetFetcher`] for CLIs. Owns a small
/// runtime; do not call from inside a tokio runtime.
pub struct BlockingFetcher {
    inner: NetFetcher,
    rt: tokio::runtime::Runtime,
}

impl BlockingFetcher {
    pub fn new(cfg: NetConfig) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        Ok(BlockingFetcher { inner: NetFetcher::new(cfg)?, rt })
    }
    pub fn net(&self) -> &NetFetcher {
        &self.inner
    }
    pub fn block_on<F: Future>(&self, f: F) -> F::Output {
        self.rt.block_on(f)
    }
}

impl crate::install::Fetcher for BlockingFetcher {
    fn fetch(&self, source: &Source) -> Result<Vec<u8>> {
        self.rt.block_on(self.inner.fetch(source))
    }
}

// ------------------------------------------------------------------ helpers

/// A parsed `registry/repository[:tag][@sha256:hex]` reference. The registry
/// must be explicit (contain a `.` or `:` or be `localhost`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OciRef {
    pub registry: String,
    pub repository: String,
    pub tag: Option<String>,
    pub digest: Option<String>,
}

impl OciRef {
    pub fn parse(s: &str) -> Result<Self> {
        let bad = |m: &str| Error::Fetch(format!("bad OCI reference {s:?}: {m}"));
        let (rest, digest) = match s.split_once('@') {
            Some((r, d)) => {
                valid_digest(d).map_err(|_| bad("digest must be sha256:<64 hex>"))?;
                (r, Some(d.to_string()))
            }
            None => (s, None),
        };
        let (registry, path) = rest.split_once('/').ok_or_else(|| bad("missing repository"))?;
        if !(registry.contains('.') || registry.contains(':') || registry == "localhost") {
            return Err(bad("registry host must be explicit, e.g. ghcr.io/owner/name"));
        }
        let (repository, tag) = match path.rsplit_once(':') {
            Some((p, t)) if !t.contains('/') => (p, Some(t.to_string())),
            _ => (path, None),
        };
        let repo_ok = !repository.is_empty()
            && repository.len() <= 255
            && repository.split('/').all(|seg| {
                !seg.is_empty()
                    && seg.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
                    && seg.starts_with(|c: char| c.is_ascii_alphanumeric())
            });
        if !repo_ok {
            return Err(bad("repository must be lowercase path segments"));
        }
        if let Some(t) = &tag
            && !valid_tag(t)
        {
            return Err(bad("invalid tag"));
        }
        Ok(OciRef { registry: registry.to_ascii_lowercase(), repository: repository.into(), tag, digest })
    }

    fn base(&self, insecure: bool) -> String {
        format!("{}://{}", if insecure { "http" } else { "https" }, self.registry)
    }
}

impl std::fmt::Display for OciRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.registry, self.repository)?;
        if let Some(t) = &self.tag {
            write!(f, ":{t}")?;
        }
        if let Some(d) = &self.digest {
            write!(f, "@{d}")?;
        }
        Ok(())
    }
}

fn credential_realm_allowed(registry: &reqwest::Url, realm: &reqwest::Url) -> bool {
    realm.username().is_empty()
        && realm.password().is_none()
        && (registry.origin() == realm.origin()
            || (registry.as_str() == "https://registry-1.docker.io/"
                && realm.origin() == reqwest::Url::parse("https://auth.docker.io").unwrap().origin()))
}

fn valid_tag(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 128
        && t.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn valid_digest(d: &str) -> Result<()> {
    let ok = d
        .strip_prefix("sha256:")
        .is_some_and(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)));
    if ok { Ok(()) } else { Err(Error::Fetch(format!("bad digest {d}"))) }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OciManifest {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    pub config: OciDescriptor,
    pub layers: Vec<OciDescriptor>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub annotations: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OciDescriptor {
    pub media_type: String,
    pub digest: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub annotations: BTreeMap<String, String>,
}

/// CNCF TAG-Runtime wasm OCI artifact config (`application/vnd.wasm.config.v0+json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WasmConfig {
    pub architecture: String,
    pub os: String,
    pub layer_digests: Vec<String>,
    pub component: WasmComponent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WasmComponent {
    pub target: String,
}

fn redirect_target(current: &reqwest::Url, resp: &reqwest::Response) -> Result<reqwest::Url> {
    let loc = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| Error::Fetch(format!("redirect without Location from {current}")))?;
    current.join(loc).map_err(|e| Error::Fetch(format!("bad redirect {loc}: {e}")))
}

async fn read_capped(mut resp: reqwest::Response, cap: u64) -> Result<Vec<u8>> {
    if let Some(len) = resp.content_length()
        && len > cap
    {
        return Err(Error::Limit(format!("response is {len} bytes (limit {cap})")));
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| Error::Fetch(e.to_string()))? {
        if out.len() as u64 + chunk.len() as u64 > cap {
            return Err(Error::Limit(format!("response exceeds {cap} bytes")));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Parse `Bearer realm="…",service="…",scope="…"`.
pub fn parse_bearer_challenge(h: &str) -> Option<HashMap<String, String>> {
    let rest = h.trim().strip_prefix("Bearer ").or_else(|| h.trim().strip_prefix("bearer "))?;
    let mut out = HashMap::new();
    let mut chars = rest.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| *c == ',' || c.is_whitespace()) {
            chars.next();
        }
        let key: String = chars.by_ref().take_while(|c| *c != '=').collect();
        if key.is_empty() {
            break;
        }
        let value: String = if chars.peek() == Some(&'"') {
            chars.next();
            let mut v = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => v.extend(chars.next()),
                    '"' => break,
                    c => v.push(c),
                }
            }
            v
        } else {
            chars.by_ref().take_while(|c| *c != ',').collect()
        };
        out.insert(key.trim().to_ascii_lowercase(), value);
    }
    Some(out)
}

fn is_loopback_host(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    h.eq_ignore_ascii_case("localhost") || h.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Whether `ip` is a globally routable unicast address.
///
/// Conservative: anything special-purpose (IANA special registries) is refused, and IPv6
/// forms that embed an IPv4 address (mapped, compatible, NAT64, 6to4) are judged by the
/// embedded address. Shared by the package fetcher and the server's plugin HTTP client
/// (gate L-7: the fetcher had a weaker copy).
pub fn is_public(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || o[0] == 0
                || o[0] >= 240 // reserved 240.0.0.0/4 (incl. broadcast)
                || (o[0] == 100 && (64..128).contains(&o[1])) // CGNAT 100.64/10
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF protocol assignments 192.0.0/24
                || (o[0] == 192 && o[1] == 88 && o[2] == 99) // 6to4 relay anycast
                || (o[0] == 198 && (18..20).contains(&o[1]))) // benchmarking 198.18/15
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            let embedded =
                |a: u16, b: u16| IpAddr::V4(std::net::Ipv4Addr::new((a >> 8) as u8, a as u8, (b >> 8) as u8, b as u8));
            // ::ffff:a.b.c.d (mapped) and ::a.b.c.d (deprecated compatible form).
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(&IpAddr::V4(v4));
            }
            if seg[..6] == [0, 0, 0, 0, 0, 0] && !(seg[6] == 0 && seg[7] <= 1) {
                return is_public(&embedded(seg[6], seg[7]));
            }
            // NAT64 well-known prefix 64:ff9b::/96 and local-use 64:ff9b:1::/48.
            if seg[0] == 0x64 && seg[1] == 0xff9b {
                return seg[2] != 1 && is_public(&embedded(seg[6], seg[7]));
            }
            // 6to4 2002:AABB:CCDD::/48 embeds AA.BB.CC.DD.
            if seg[0] == 0x2002 {
                return is_public(&embedded(seg[1], seg[2]));
            }
            // Only global unicast 2000::/3 is reachable, minus special blocks inside it.
            (seg[0] & 0xe000) == 0x2000
                && !(seg[0] == 0x2001 && seg[1] == 0x0db8) // documentation
                && !(seg[0] == 0x2001 && seg[1] < 0x0200) // 2001::/23 (Teredo, ORCHID, ...)
                && !(seg[0] == 0x3fff && seg[1] < 0x1000) // 3fff::/20 documentation
        }
    }
}

/// DNS resolver that only returns public addresses, so the address check happens at
/// connect time (gate L-7: a pre-check followed by reqwest's own lookup let DNS rebinding
/// through). Loopback is allowed only with `allow_insecure_loopback` (tests, local registries).
struct PublicOnly {
    allow_loopback: bool,
}

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let allow_loopback = self.allow_loopback;
        Box::pin(async move {
            let host = name.as_str().to_owned();
            let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let ok: Vec<std::net::SocketAddr> =
                addrs.into_iter().filter(|a| is_public(&a.ip()) || (allow_loopback && a.ip().is_loopback())).collect();
            if ok.is_empty() {
                return Err(format!("{host} does not resolve to a public address").into());
            }
            Ok(Box::new(ok.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[cfg(test)]
mod tests {

    /// Gate L-7: the fetcher uses the strict address policy (6to4/NAT64/Teredo/compat forms
    /// judged by their embedded address) ...
    #[test]
    fn strict_public_addresses() {
        for bad in [
            "10.0.0.1",
            "192.88.99.1",
            "100.64.0.1",
            "::ffff:127.0.0.1",
            "::127.0.0.1",
            "64:ff9b::a00:1",
            "2002:7f00:1::",
            "2001::1",
            "fec0::1",
            "fe80::1",
            "fd00::1",
            "3fff::1",
            "198.18.0.1",
        ] {
            assert!(!is_public(&bad.parse().unwrap()), "{bad}");
        }
        for good in ["1.1.1.1", "2606:4700:4700::1111", "64:ff9b::101:101", "2002:101:101::"] {
            assert!(is_public(&good.parse().unwrap()), "{good}");
        }
    }

    /// ... and checks addresses at connect time, so a name that resolves to a private
    /// address (or rebinds to one after a pre-check) is refused.
    #[tokio::test]
    async fn names_resolving_to_loopback_are_refused_at_connect() {
        let f = NetFetcher::new(NetConfig { use_env_proxy: false, ..Default::default() }).unwrap();
        let e = f.client.get("https://localhost:1/x").send().await.unwrap_err();
        assert!(format!("{e:?}").contains("public address"), "{e:?}");
    }

    use super::*;

    #[test]
    fn registry_passwords_are_confined_to_trusted_realms() {
        let ghcr = reqwest::Url::parse("https://ghcr.io").unwrap();
        for bad in [
            "https://attacker.example/token",
            "https://ghcr.io.attacker.example/token",
            "http://ghcr.io/token",
            "https://ghcr.io:444/token",
            "https://user@ghcr.io/token",
        ] {
            assert!(!credential_realm_allowed(&ghcr, &reqwest::Url::parse(bad).unwrap()), "{bad}");
        }
        assert!(credential_realm_allowed(&ghcr, &reqwest::Url::parse("https://ghcr.io/token").unwrap()));
        let docker = reqwest::Url::parse("https://registry-1.docker.io").unwrap();
        assert!(credential_realm_allowed(&docker, &reqwest::Url::parse("https://auth.docker.io/token").unwrap()));
        assert!(!credential_realm_allowed(&ghcr, &reqwest::Url::parse("https://auth.docker.io/token").unwrap()));
    }

    #[test]
    fn refs() {
        let d = format!("sha256:{}", "a".repeat(64));
        let r = OciRef::parse(&format!("ghcr.io/alice/thermo@{d}")).unwrap();
        assert_eq!(
            (r.registry.as_str(), r.repository.as_str(), r.digest.as_deref()),
            ("ghcr.io", "alice/thermo", Some(d.as_str()))
        );
        let r = OciRef::parse("127.0.0.1:5000/a/b:1.2.0").unwrap();
        assert_eq!((r.registry.as_str(), r.tag.as_deref()), ("127.0.0.1:5000", Some("1.2.0")));
        for bad in ["alice/thermo", "ghcr.io/Alice/x", "ghcr.io/a/b@sha256:zz", "ghcr.io/", "ghcr.io/a/../b"] {
            assert!(OciRef::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn challenge() {
        let p = parse_bearer_challenge(
            r#"Bearer realm="https://ghcr.io/token",service="ghcr.io",scope="repository:a/b:pull""#,
        )
        .unwrap();
        assert_eq!(p["realm"], "https://ghcr.io/token");
        assert_eq!(p["service"], "ghcr.io");
        assert_eq!(p["scope"], "repository:a/b:pull");
        assert!(parse_bearer_challenge("Basic realm=x").is_none());
    }

    #[test]
    fn public_ips() {
        for (s, want) in [
            ("8.8.8.8", true),
            ("10.0.0.1", false),
            ("192.168.1.1", false),
            ("100.64.0.1", false),
            ("169.254.169.254", false),
            ("127.0.0.1", false),
            ("::1", false),
            ("fd00::1", false),
            ("fe80::1", false),
            ("::ffff:10.0.0.1", false),
            ("2606:4700::1111", true),
        ] {
            assert_eq!(is_public(&s.parse().unwrap()), want, "{s}");
        }
    }
}
