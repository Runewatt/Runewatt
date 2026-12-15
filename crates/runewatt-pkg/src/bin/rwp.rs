//! `rwp` — build, sign, publish, inspect, verify and install Runewatt plugin packages.

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use runewatt_pkg::index::{IndexPolicy, IndexSignature, unix_now, verify_index};
use runewatt_pkg::net::{BlockingFetcher, NetConfig};
use runewatt_pkg::sign::{Verifier, verify_with_policy};
use runewatt_pkg::{
    Approval, CommitOptions, Error, Index, IndexPlugin, IndexVersion, Installer, LocalFetcher, Package, PluginSource,
    PluginStats, ProvenancePolicy, SecretKeyFile, Source, TrustStore, TrustedKey, VerifyPolicy,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Contract versions `rwp install` accepts: every stable one this release supports plus the
/// experimental draft (a developer tool; the server checks its own setting when loading).
const SUPPORTED_API: &str = ">=0.1.0, <=0.3.0-draft";

#[derive(Parser)]
#[command(name = "rwp", version, about = "Runewatt plugin package tool")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Args, Clone)]
struct NetArgs {
    /// Allow http:// and loopback addresses for 127.0.0.1/localhost (local registries, tests).
    #[arg(long, global = true)]
    insecure_loopback: bool,
    /// Registry username (or $RWP_REGISTRY_USER). For ghcr.io: your GitHub user or `x-access-token`.
    #[arg(long, env = "RWP_REGISTRY_USER", global = true, hide_env_values = true)]
    registry_user: Option<String>,
    /// Registry password/token (or $RWP_REGISTRY_PASSWORD). For ghcr.io: a token with write:packages.
    #[arg(long, env = "RWP_REGISTRY_PASSWORD", global = true, hide_env_values = true)]
    registry_password: Option<String>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Generate an ed25519 signing key (writes NAME.key.json and NAME.pub.json).
    Keygen {
        name: String,
        /// Plugin-id globs the public key may vouch for, or `index:<name>` for index keys.
        #[arg(long = "scope", required = true)]
        scopes: Vec<String>,
        #[arg(long, default_value = ".")]
        out: PathBuf,
    },
    /// Pack a directory containing runewatt-plugin.json into a .rwp.
    Pack {
        dir: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
        /// Sign with this key file while packing.
        #[arg(long)]
        key: Option<PathBuf>,
    },
    /// Add a signature to a package (in place).
    Sign {
        package: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    /// Print a package's identity as JSON: id, version, manifest_digest, package_sha256 (for CI).
    Digest { package: PathBuf },
    /// Embed a Sigstore bundle (attesting the manifest digest) into a package, in place.
    AttachProvenance { package: PathBuf, bundle: PathBuf },
    /// Show a package's manifest, digests, capabilities and signatures.
    Inspect {
        package: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Validate a package and verify its signatures against a trust store.
    Verify {
        package: PathBuf,
        /// Directory of trusted *.pub.json keys.
        #[arg(long)]
        trust: Option<PathBuf>,
        #[arg(long)]
        allow_unsigned: bool,
    },
    /// Verify keyless build provenance (Sigstore bundle) for a package or digest.
    VerifyProvenance {
        /// A .rwp (uses its embedded bundle, or --bundle against its digests), or a `sha256:` digest.
        target: String,
        #[arg(long)]
        bundle: Option<PathBuf>,
        /// Pinned repository, `owner/repo`.
        #[arg(long)]
        repo: String,
        /// Pinned workflow path, e.g. `.github/workflows/release.yml`. Without it, any workflow of
        /// the repository will do, from a tag (a package with an embedded bundle only), as when
        /// installing from GitHub; the output names the workflow that built it.
        #[arg(long)]
        workflow: Option<String>,
        /// Allowed refs (globs). Default `refs/tags/*`.
        #[arg(long = "ref")]
        refs: Vec<String>,
    },
    /// Push a .rwp to an OCI registry as a wasm artifact; prints the digest-pinned reference.
    Push {
        package: PathBuf,
        /// `ghcr.io/owner/name` or `ghcr.io/owner/name:tag` (default tag: the package version).
        target: String,
        /// Write an index entry snippet (JSON) here.
        #[arg(long)]
        entry_out: Option<PathBuf>,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Download a package from a source (`ghcr.io/…@sha256:…` or `https://…`) and verify its digest.
    Fetch {
        source: String,
        #[arg(short, long)]
        out: PathBuf,
        /// Expected `sha256:` of the .rwp bytes (required for https).
        #[arg(long)]
        sha256: Option<String>,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Install a package file, or a plugin id from an index.
    Install {
        /// A .rwp file, or a plugin id when --index is given.
        target: String,
        #[command(flatten)]
        idx: IndexArgs,
        #[arg(long, default_value = "plugins")]
        plugins_dir: PathBuf,
        #[arg(long)]
        trust: Option<PathBuf>,
        #[arg(long)]
        allow_unsigned: bool,
        /// Approve all requested capabilities (otherwise none are granted).
        #[arg(long)]
        approve_all: bool,
        /// Approve a specific capability (repeatable).
        #[arg(long = "approve")]
        approve: Vec<String>,
        /// Accept an upgrade that widens what an installed plugin may do (new capabilities,
        /// network hosts, plain http, domains, entity domains, larger limits). Without it,
        /// `install` refuses and prints what changed (gate N4).
        #[arg(long)]
        accept_changes: bool,
        #[arg(long)]
        allow_downgrade: bool,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Update an installed plugin from an index, keeping grants (stops if it asks for more).
    Update {
        id: String,
        #[command(flatten)]
        idx: IndexArgs,
        #[arg(long, default_value = "plugins")]
        plugins_dir: PathBuf,
        #[arg(long)]
        trust: Option<PathBuf>,
        #[command(flatten)]
        net: NetArgs,
    },
    /// List installed plugins.
    List {
        #[arg(long, default_value = "plugins")]
        plugins_dir: PathBuf,
    },
    /// Uninstall a plugin by id.
    Remove {
        id: String,
        #[arg(long, default_value = "plugins")]
        plugins_dir: PathBuf,
    },
    /// Build, sign or verify a registry index. `rwp index <pkgs> -o out` builds (legacy form).
    #[command(args_conflicts_with_subcommands = true)]
    Index {
        #[command(subcommand)]
        cmd: Option<IndexCmd>,
        #[command(flatten)]
        build: IndexBuildArgs,
    },
    /// Search an index.
    Search {
        query: String,
        #[command(flatten)]
        idx: IndexArgs,
        #[command(flatten)]
        net: NetArgs,
    },
}

#[derive(Args, Clone)]
struct IndexArgs {
    /// Index file path or https URL. `<index>.sig` is read alongside it if present.
    #[arg(long)]
    index: Option<String>,
    /// Trust directory with keys scoped `index:<name>` (verifies the index signature).
    #[arg(long)]
    index_trust: Option<PathBuf>,
    /// Accept unsigned / expired indexes (development only).
    #[arg(long)]
    dev_index: bool,
}

#[derive(Subcommand)]
enum IndexCmd {
    /// Build an index from package files and/or entry snippets (from `rwp push --entry-out`).
    Build(IndexBuildArgs),
    /// Sign an index (writes <index>.sig).
    Sign {
        index: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    /// Verify an index signature and freshness.
    Verify {
        index: PathBuf,
        #[arg(long)]
        trust: PathBuf,
        #[arg(long)]
        dev: bool,
    },
    /// Print an entry snippet for a package published at an https address (a release asset),
    /// for `rwp index build --entry`.
    Entry {
        package: PathBuf,
        /// Where the package is downloaded from (https).
        #[arg(long)]
        url: String,
        /// Where the Sigstore bundle can be downloaded on its own (https), if anywhere.
        #[arg(long)]
        attestation_url: Option<String>,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
}

#[derive(Args, Default)]
struct IndexBuildArgs {
    /// Package files (become `file` sources relative to the output).
    packages: Vec<PathBuf>,
    /// Entry snippets (JSON) with OCI/https sources.
    #[arg(long = "entry")]
    entries: Vec<PathBuf>,
    /// Pin provenance for plugins: `<plugin-id>=<owner/repo>:<workflow path>[@<ref glob>]`
    /// (repeatable). The ref defaults to `refs/tags/*`.
    #[arg(long = "provenance")]
    provenance: Vec<String>,
    /// Revocations file (JSON array of {id, version?, manifest_digest?, reason}).
    #[arg(long)]
    revoked: Option<PathBuf>,
    #[arg(long, default_value = "local")]
    name: String,
    /// Expiry from now, in days (0 = no expiry; strict clients refuse those).
    #[arg(long, default_value_t = 7)]
    expires_in_days: u64,
    #[arg(short, long)]
    out: Option<PathBuf>,
}

/// One version of one plugin, as produced by `rwp push --entry-out` in CI and
/// merged into an index by `rwp index build --entry`.
#[derive(Debug, Serialize, Deserialize)]
struct EntrySnippet {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    keywords: Vec<String>,
    version: IndexVersion,
    /// The repository the release was found in (community catalogs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<PluginSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stats: Option<PluginStats>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    similar_to: Vec<String>,
}

impl EntrySnippet {
    fn of(pkg: &Package, version: IndexVersion) -> Self {
        let m = pkg.manifest();
        EntrySnippet {
            id: m.id.clone(),
            name: m.name.clone(),
            description: m.description.clone(),
            repository: m.repository.clone(),
            keywords: m.keywords.clone(),
            version,
            source: None,
            stats: None,
            similar_to: vec![],
        }
    }
}

/// Add one snippet to the index ([`Index::add_release`]).
fn add_snippet(idx: &mut Index, snippet: EntrySnippet) -> Result<()> {
    idx.add_release(IndexPlugin {
        id: snippet.id,
        name: snippet.name,
        description: snippet.description,
        repository: snippet.repository,
        keywords: snippet.keywords,
        provenance: None,
        versions: vec![snippet.version],
        source: snippet.source,
        stats: snippet.stats,
        similar_to: snippet.similar_to,
    })?;
    Ok(())
}

fn read_key(path: &Path) -> Result<SecretKeyFile> {
    serde_json::from_slice(&std::fs::read(path).with_context(|| format!("reading {}", path.display()))?)
        .context("parsing key file")
}

fn trust(path: &Option<PathBuf>) -> Result<TrustStore> {
    Ok(match path {
        Some(p) => TrustStore::load_dir(p)?,
        None => TrustStore::default(),
    })
}

fn net_config(n: &NetArgs, file_base: Option<PathBuf>, target_registry: Option<&str>) -> NetConfig {
    let mut cfg = NetConfig { allow_insecure_loopback: n.insecure_loopback, file_base, ..NetConfig::default() };
    if n.insecure_loopback {
        cfg.use_env_proxy = false;
    }
    if let (Some(u), Some(p), Some(r)) = (&n.registry_user, &n.registry_password, target_registry) {
        cfg.credentials.insert(r.to_ascii_lowercase(), (u.clone(), p.clone()));
    }
    cfg
}

/// Load an index (path or URL) with its optional `.sig`, verifying per flags.
/// Returns the index and the base directory for `file` sources.
fn load_index(a: &IndexArgs, net: &NetArgs) -> Result<(Index, Option<PathBuf>)> {
    let loc = a.index.as_deref().context("--index is required")?;
    let policy = if a.dev_index { IndexPolicy::DEV } else { IndexPolicy::STRICT };
    let ts = trust(&a.index_trust)?;
    let (bytes, sig, base) = if loc.starts_with("https://") || loc.starts_with("http://") {
        let f = BlockingFetcher::new(net_config(net, None, None))?;
        let cap = 16 << 20;
        let bytes = f.block_on(f.net().fetch_https(loc, cap))?;
        let sig = f.block_on(f.net().fetch_https(&format!("{loc}.sig"), 1 << 16)).ok();
        (bytes, sig, None)
    } else {
        let p = PathBuf::from(loc);
        let sig_path = PathBuf::from(format!("{loc}.sig"));
        let sig = sig_path.exists().then(|| std::fs::read(&sig_path)).transpose()?;
        (std::fs::read(&p).with_context(|| format!("reading {loc}"))?, sig, p.parent().map(Path::to_path_buf))
    };
    let sig: Option<IndexSignature> =
        sig.map(|b| serde_json::from_slice(&b)).transpose().context("parsing index signature")?;
    let v = verify_index(&bytes, sig.as_ref(), &ts, unix_now(), policy).with_context(|| {
        if a.dev_index {
            "index invalid".to_string()
        } else {
            "index rejected (use --index-trust, or --dev-index for local testing)".into()
        }
    })?;
    if let Some(s) = &v.signer {
        eprintln!("index {} signed by {s}", v.index.name);
    }
    Ok((v.index, base))
}

fn print_consent_error(e: &Error) {
    if let Error::NeedsConsent { id, diff } = e {
        eprintln!("{id} asks for more than you approved:");
        for line in diff.summary() {
            eprintln!("  + {line}");
        }
        eprintln!("re-run `rwp install <file|id> --approve <cap>...` (or --approve-all) to accept.");
    }
}

fn build_index(a: IndexBuildArgs) -> Result<()> {
    let out = a.out.context("-o/--out is required")?;
    let base = out.parent().map(Path::to_path_buf).unwrap_or_default();
    let base = std::fs::canonicalize(if base.as_os_str().is_empty() { PathBuf::from(".") } else { base })?;
    let now = unix_now();
    let mut idx = Index {
        index_version: runewatt_pkg::index::INDEX_VERSION,
        name: a.name,
        generated_at: Some(now),
        expires_at: (a.expires_in_days > 0).then(|| now + a.expires_in_days * 86_400),
        plugins: vec![],
        revoked: match &a.revoked {
            Some(p) => serde_json::from_slice(&std::fs::read(p)?).context("parsing revocations")?,
            None => vec![],
        },
        server: None,
    };
    for path in a.packages {
        let bytes = std::fs::read(&path)?;
        let pkg = Package::from_bytes(&bytes, &Default::default())?;
        let abs = std::fs::canonicalize(&path)?;
        let rel = abs
            .strip_prefix(&base)
            .map(|p| p.to_string_lossy().to_string())
            .map_err(|_| anyhow::anyhow!("{} must be under the index directory", path.display()))?;
        let version = entry_version(&pkg, &bytes, Source::File { path: rel });
        add_snippet(&mut idx, EntrySnippet::of(&pkg, version))?;
    }
    for path in a.entries {
        let s: EntrySnippet =
            serde_json::from_slice(&std::fs::read(&path)?).with_context(|| format!("parsing {}", path.display()))?;
        add_snippet(&mut idx, s)?;
    }
    for p in a.provenance {
        let (id, rest) = p.split_once('=').context("--provenance id=owner/repo:workflow[@ref]")?;
        let (repo, workflow) = rest.split_once(':').context("--provenance id=owner/repo:workflow[@ref]")?;
        let (workflow, git_ref) = workflow.split_once('@').unwrap_or((workflow, "refs/tags/*"));
        let pol = ProvenancePolicy { repository: repo.into(), workflow: workflow.into(), refs: vec![git_ref.into()] };
        pol.validate()?;
        idx.plugins
            .iter_mut()
            .find(|x| x.id == id)
            .with_context(|| format!("--provenance for unknown plugin {id}"))?
            .provenance = Some(pol);
    }
    let bytes = serde_json::to_vec_pretty(&idx)?;
    Index::from_slice(&bytes)?; // round-trip validation
    std::fs::write(&out, bytes)?;
    println!("wrote {} ({} plugins, expires {:?})", out.display(), idx.plugins.len(), idx.expires_at);
    Ok(())
}

fn entry_version(pkg: &Package, bytes: &[u8], source: Source) -> IndexVersion {
    let m = pkg.manifest();
    IndexVersion {
        version: m.version.clone(),
        api: m.api.clone(),
        format: pkg.required_format(),
        source,
        package_sha256: runewatt_pkg::sha256_digest(bytes),
        manifest_digest: pkg.digest().to_string(),
        capabilities: m.capabilities.iter().map(|c| c.capability.clone()).collect(),
        yanked: false,
        attestation: None,
        discovery: m.discovery.clone(),
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Keygen { name, scopes, out } => {
            let key = SecretKeyFile::generate();
            std::fs::create_dir_all(&out)?;
            let kp = out.join(format!("{name}.key.json"));
            let pp = out.join(format!("{name}.pub.json"));
            if kp.exists() {
                bail!("{} already exists", kp.display());
            }
            let pubk: TrustedKey = key.trusted_key(&name, scopes);
            pubk.validate()?;
            if pubk.is_wildcard() {
                eprintln!("warning: scope {:?} trusts this key for every plugin and index", pubk.scopes);
            }
            std::fs::write(&kp, serde_json::to_vec_pretty(&key)?)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&kp, std::fs::Permissions::from_mode(0o600))?;
            }
            std::fs::write(&pp, serde_json::to_vec_pretty(&pubk)?)?;
            println!("key id {}\n  secret: {} (keep private)\n  public: {}", key.key_id, kp.display(), pp.display());
        }
        Cmd::Pack { dir, out, key } => {
            let mut pkg = Package::pack_dir(&dir).with_context(|| format!("packing {}", dir.display()))?;
            if let Some(k) = key {
                let sig = read_key(&k)?.sign(&pkg)?;
                pkg.add_signature(sig);
            }
            pkg.write_file(&out)?;
            println!("packed {} -> {}\n  digest {}", pkg.manifest().package_ref(), out.display(), pkg.digest());
        }
        Cmd::Sign { package, key } => {
            let mut pkg = Package::read_file(&package)?;
            let k = read_key(&key)?;
            pkg.add_signature(k.sign(&pkg)?);
            pkg.write_file(&package)?;
            println!("signed {} with key {}", pkg.manifest().package_ref(), k.key_id);
        }
        Cmd::Digest { package } => {
            let bytes = std::fs::read(&package)?;
            let pkg = Package::from_bytes(&bytes, &Default::default())?;
            let m = pkg.manifest();
            println!(
                "{}",
                serde_json::json!({
                    "id": m.id, "version": m.version.to_string(), "api": m.api.to_string(),
                    "manifest_digest": pkg.digest(), "package_sha256": runewatt_pkg::sha256_digest(&bytes),
                    "subject_name": m.package_ref(),
                })
            );
        }
        Cmd::AttachProvenance { package, bundle } => {
            let mut pkg = Package::read_file(&package)?;
            pkg.set_provenance_bundle(std::fs::read(&bundle)?);
            pkg.write_file(&package)?;
            println!(
                "embedded {} in {} (manifest digest unchanged: {})",
                bundle.display(),
                package.display(),
                pkg.digest()
            );
        }
        Cmd::Inspect { package, json } => {
            let bytes = std::fs::read(&package)?;
            let pkg = Package::from_bytes(&bytes, &Default::default())?;
            let m = pkg.manifest();
            if json {
                println!("{}", serde_json::to_string_pretty(m)?);
                return Ok(());
            }
            println!("{}  ({})", m.name, m.package_ref());
            if m.is_theme_pack() {
                // Full decode + re-encode, exactly as the server does at install.
                let content = runewatt_pkg::theme_pack::ThemePackContent::extract(&pkg)?;
                println!("  kind           theme pack — changes appearance only, no permissions");
                println!("  manifest       {}", pkg.digest());
                println!("  package sha256 {}", runewatt_pkg::sha256_digest(&bytes));
                for t in &content.themes {
                    println!(
                        "  theme          {} ({}, {})",
                        t["name"].as_str().unwrap_or(""),
                        t["id"].as_str().unwrap_or(""),
                        t["scheme"].as_str().unwrap_or("")
                    );
                }
                for d in &content.templates {
                    println!(
                        "  template       {} ({})",
                        d["title"].as_str().unwrap_or(""),
                        d["id"].as_str().unwrap_or("")
                    );
                }
                for (svc, sensitive) in &content.template_actions {
                    println!(
                        "  template action {svc}{}",
                        if *sensitive { "  ⚠ sensitive (asks for confirmation)" } else { "" }
                    );
                }
                for img in content.images.values() {
                    println!(
                        "  image          {}x{} {} ({} bytes after re-encoding)",
                        img.width,
                        img.height,
                        img.content_type,
                        img.bytes.len()
                    );
                }
                return Ok(());
            }
            println!("  api            runewatt:plugin@{}", m.api);
            println!("  domains        {}", m.domains.join(", "));
            if !m.entity_domains.is_empty() {
                let sens = m.sensitive_entity_domains();
                println!(
                    "  entity domains {}{}",
                    m.entity_domains.join(", "),
                    if sens.is_empty() { String::new() } else { format!("  ⚠ {}", sens.join(", ")) }
                );
            }
            println!("  manifest       {}", pkg.digest());
            println!("  package sha256 {}", runewatt_pkg::sha256_digest(&bytes));
            println!("  wasm           {} bytes", pkg.wasm().len());
            println!("  memory limit   {} MiB", m.limits.memory_mb);
            if m.capabilities.is_empty() {
                println!("  capabilities   (baseline only)");
            } else {
                println!("  capabilities:");
                for c in &m.capabilities {
                    let cap: runewatt_pkg::Capability = c.capability.parse().map_err(anyhow::Error::msg)?;
                    println!(
                        "    - {} [{:?}]\n        {}\n        why: {}",
                        c.capability,
                        cap.risk(),
                        cap.describe(),
                        c.reason
                    );
                }
            }
            if !m.network.allow.is_empty() {
                println!(
                    "  network allow  {}{}",
                    m.network.allow.join(", "),
                    if m.network.allow_insecure_http { "  ⚠ plain http allowed" } else { "" }
                );
            }
            if !m.translations.is_empty() {
                // What each translation still shows in English (docs/localization.md).
                let cat = runewatt_pkg::i18n::Catalog::from_package(&pkg);
                println!("  languages:");
                for lang in m.translations.keys().filter(|l| *l != runewatt_pkg::i18n::BASE_LANGUAGE) {
                    let missing = cat.missing(m, lang);
                    if missing.is_empty() {
                        println!("    {lang:<8} complete");
                    } else {
                        println!("    {lang:<8} {} untranslated: {}", missing.len(), missing.join(", "));
                    }
                }
            }
            println!("  files:");
            for (f, d) in &m.files {
                println!("    {f}  {d}");
            }
            println!("  signatures:");
            for s in pkg.signatures() {
                println!("    {} ({})", s.key_id, s.alg);
            }
            println!(
                "  provenance     {}",
                if pkg.provenance_bundle().is_some() { "Sigstore bundle embedded" } else { "none" }
            );
            println!(
                "  (authors/repository above are self-declared by the packager; trust comes from signatures/provenance)"
            );
        }
        Cmd::Verify { package, trust: t, allow_unsigned } => {
            let pkg = Package::read_file(&package)?;
            let ts = trust(&t)?;
            let policy = if allow_unsigned { VerifyPolicy::AllowUnsigned } else { VerifyPolicy::RequireTrusted };
            let v = verify_with_policy(&ts as &dyn Verifier, &pkg, policy)?;
            println!("OK {} {}", pkg.manifest().package_ref(), pkg.digest());
            for s in &v.trusted_signers {
                println!("  trusted signer: {s}");
            }
            for s in &v.untrusted_signers {
                println!("  untrusted signer: {s}");
            }
        }
        Cmd::VerifyProvenance { target, bundle, repo, workflow: None, refs } => {
            if bundle.is_some() || !refs.is_empty() || target.starts_with("sha256:") {
                bail!("without --workflow, give a package with an embedded bundle, and no --bundle or --ref");
            }
            let pkg = Package::read_file(Path::new(&target))?;
            let info = runewatt_pkg::provenance::verify_package_from_repo(&pkg, &repo)?
                .context("the package carries no build attestation")?;
            println!("{}", serde_json::to_string_pretty(&info)?);
        }
        Cmd::VerifyProvenance { target, bundle, repo, workflow: Some(workflow), refs } => {
            let policy = ProvenancePolicy {
                repository: repo,
                workflow,
                refs: if refs.is_empty() { vec!["refs/tags/*".into()] } else { refs },
            };
            let ext = bundle.map(std::fs::read).transpose()?;
            let info = if target.starts_with("sha256:") {
                runewatt_pkg::provenance::verify_bundle(
                    &target,
                    ext.as_deref().context("--bundle is required with a digest")?,
                    &policy,
                )?
            } else {
                let bytes = std::fs::read(&target)?;
                let pkg = Package::from_bytes(&bytes, &Default::default())?;
                runewatt_pkg::provenance::verify_package(
                    &pkg,
                    Some(&runewatt_pkg::sha256_digest(&bytes)),
                    ext.as_deref(),
                    &policy,
                )?
            };
            println!("{}", serde_json::to_string_pretty(&info)?);
        }
        Cmd::Push { package, target, entry_out, net } => {
            let bytes = std::fs::read(&package)?;
            let pkg = Package::from_bytes(&bytes, &Default::default())?;
            let registry = target.split('/').next().unwrap_or_default().to_string();
            let f = BlockingFetcher::new(net_config(&net, None, Some(&registry)))?;
            let r = f.block_on(f.net().push_package(&target, &bytes))?;
            println!(
                "pushed {}\n  reference      {}\n  manifest       {}\n  package sha256 {}",
                r.tag_reference, r.reference, r.manifest_digest, r.package_sha256
            );
            if let Some(p) = entry_out {
                let version = entry_version(&pkg, &bytes, Source::Oci { reference: r.reference.clone() });
                let snippet = EntrySnippet::of(&pkg, version);
                std::fs::write(&p, serde_json::to_vec_pretty(&snippet)?)?;
                println!("  index entry -> {}", p.display());
            }
        }
        Cmd::Fetch { source, out, sha256, net } => {
            let src = if source.starts_with("https://") || source.starts_with("http://") {
                Source::Https { url: source.clone() }
            } else {
                Source::Oci { reference: source.clone() }
            };
            let registry = source.split('/').next().map(str::to_string);
            let f = BlockingFetcher::new(net_config(&net, None, registry.as_deref()))?;
            let bytes = runewatt_pkg::Fetcher::fetch(&f, &src)?;
            let actual = runewatt_pkg::sha256_digest(&bytes);
            match (&src, sha256) {
                (_, Some(exp)) if exp != actual => bail!("digest mismatch: expected {exp}, got {actual}"),
                (Source::Https { .. }, None) => bail!("--sha256 is required for https sources (got {actual})"),
                _ => {}
            }
            let pkg = Package::from_bytes(&bytes, &Default::default())?;
            std::fs::write(&out, &bytes)?;
            println!("fetched {} -> {} ({actual})", pkg.manifest().package_ref(), out.display());
        }
        Cmd::Install {
            target,
            idx,
            plugins_dir,
            trust: t,
            allow_unsigned,
            approve_all,
            approve,
            accept_changes,
            allow_downgrade,
            net,
        } => {
            let ts = trust(&t)?;
            let policy = if allow_unsigned { VerifyPolicy::AllowUnsigned } else { VerifyPolicy::RequireTrusted };
            let inst = Installer::new(&plugins_dir, &ts, policy, SUPPORTED_API.parse()?);
            let plan = if idx.index.is_some() {
                let (index, base) = load_index(&idx, &net)?;
                let (_, v) = index.resolve(&target, &semver::VersionReq::STAR, &inst.supported_api)?;
                let fetcher = BlockingFetcher::new(net_config(&net, base, None))?;
                let bytes = runewatt_pkg::Fetcher::fetch(&fetcher, &v.source)?;
                inst.plan(bytes, Some(v.source.clone()), Some((&index, &target, v)))?
            } else {
                let bytes = std::fs::read(&target)?;
                inst.plan(bytes, None, None)?
            };
            // Gate N4: an upgrade that widens what the plugin may do needs explicit consent on
            // every path, like the server's install/update (M3).
            if let Some(d) = plan.consent_diff.as_ref().filter(|d| d.needs_consent()) {
                eprintln!("{} {} changes what it may do:", plan.manifest.id, plan.manifest.version);
                for line in d.summary() {
                    eprintln!("  + {line}");
                }
                if !accept_changes {
                    bail!(
                        "not installed: re-run with --accept-changes (and --approve <cap>... or --approve-all) to accept these changes"
                    );
                }
            }
            // Approve from the real manifest, never from an index's claim.
            let approved = if approve_all {
                plan.manifest.capabilities.iter().map(|c| c.capability.clone()).collect()
            } else {
                approve
            };
            let result = inst.commit(plan, CommitOptions { approval: Approval::Grants(approved), allow_downgrade });
            let entry = result.inspect_err(print_consent_error)?;
            println!("installed {}@{} ({})", entry.id, entry.version, entry.package_sha256);
            println!("  approved: {:?}", entry.approved_capabilities);
        }
        Cmd::Update { id, idx, plugins_dir, trust: t, net } => {
            let ts = trust(&t)?;
            let inst = Installer::new(&plugins_dir, &ts, VerifyPolicy::RequireTrusted, SUPPORTED_API.parse()?);
            let (index, base) = load_index(&idx, &net)?;
            let revoked = inst.apply_revocations(&index)?;
            for (rid, why) in &revoked {
                eprintln!("revoked and disabled {rid}: {why}");
            }
            let fetcher: Box<dyn runewatt_pkg::Fetcher> = match &base {
                Some(b)
                    if index
                        .plugins
                        .iter()
                        .all(|p| p.versions.iter().all(|v| matches!(v.source, Source::File { .. }))) =>
                {
                    Box::new(LocalFetcher { base: b.clone() })
                }
                _ => Box::new(BlockingFetcher::new(net_config(&net, base.clone(), None))?),
            };
            match inst.update(&index, fetcher.as_ref(), &id).inspect_err(print_consent_error)? {
                Some(e) => println!("updated {}@{}", e.id, e.version),
                None => println!("{id} is up to date"),
            }
        }
        Cmd::List { plugins_dir } => {
            let ts = TrustStore::default();
            let inst = Installer::new(&plugins_dir, &ts, VerifyPolicy::AllowUnsigned, SUPPORTED_API.parse()?);
            for e in inst.lockfile()?.plugins.values() {
                let state = match (&e.revoked, e.enabled) {
                    (Some(r), _) => format!(" (REVOKED: {r})"),
                    (None, false) => " (disabled)".into(),
                    _ => String::new(),
                };
                println!("{}@{}{state}  approved={:?}", e.id, e.version, e.approved_capabilities);
            }
        }
        Cmd::Remove { id, plugins_dir } => {
            let ts = TrustStore::default();
            let inst = Installer::new(&plugins_dir, &ts, VerifyPolicy::AllowUnsigned, SUPPORTED_API.parse()?);
            let e = inst.uninstall(&id)?;
            println!("removed {}@{}", e.id, e.version);
        }
        Cmd::Index { cmd, build } => match cmd {
            None => build_index(build)?,
            Some(IndexCmd::Build(a)) => build_index(a)?,
            Some(IndexCmd::Sign { index, key }) => {
                let bytes = std::fs::read(&index)?;
                let idx = Index::from_slice(&bytes)?;
                let k = read_key(&key)?;
                let sig = runewatt_pkg::index::sign_index(&bytes, &k)?;
                let out = PathBuf::from(format!("{}.sig", index.display()));
                std::fs::write(&out, serde_json::to_vec_pretty(&sig)?)?;
                println!(
                    "signed index {} with key {} -> {} (trust needs scope {})",
                    idx.name,
                    k.key_id,
                    out.display(),
                    runewatt_pkg::index::index_scope(&idx.name)
                );
            }
            Some(IndexCmd::Verify { index, trust: t, dev }) => {
                let bytes = std::fs::read(&index)?;
                let sp = PathBuf::from(format!("{}.sig", index.display()));
                let sig: Option<IndexSignature> = sp
                    .exists()
                    .then(|| std::fs::read(&sp))
                    .transpose()?
                    .map(|b| serde_json::from_slice(&b))
                    .transpose()?;
                let v = verify_index(
                    &bytes,
                    sig.as_ref(),
                    &TrustStore::load_dir(&t)?,
                    unix_now(),
                    if dev { IndexPolicy::DEV } else { IndexPolicy::STRICT },
                )?;
                println!(
                    "OK index {} ({} plugins), signer {:?}, expires {:?}",
                    v.index.name,
                    v.index.plugins.len(),
                    v.signer,
                    v.index.expires_at
                );
            }
            Some(IndexCmd::Entry { package, url, attestation_url, out }) => {
                let bytes = std::fs::read(&package)?;
                let pkg = Package::from_bytes(&bytes, &Default::default())?;
                let mut version = entry_version(&pkg, &bytes, Source::Https { url });
                version.attestation = attestation_url.map(|url| Source::Https { url });
                version.source.validate()?;
                if let Some(a) = &version.attestation {
                    a.validate()?;
                }
                let json = serde_json::to_vec_pretty(&EntrySnippet::of(&pkg, version))?;
                match out {
                    Some(p) => std::fs::write(p, json)?,
                    None => println!("{}", String::from_utf8_lossy(&json)),
                }
            }
        },
        Cmd::Search { query, idx, net } => {
            let (index, _) = load_index(&idx, &net)?;
            for p in index.search(&query) {
                let latest = p.versions.iter().filter(|v| !v.yanked).map(|v| &v.version).max();
                let tier = if p.provenance.is_some() { "verified-build" } else { "listed" };
                println!(
                    "{}  {}  [{tier}]  {}",
                    p.id,
                    latest.map(ToString::to_string).unwrap_or_default(),
                    p.description
                );
            }
        }
    }
    Ok(())
}
