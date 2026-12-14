use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use runewatt_api::auth::AuthStore;
use runewatt_server::{INITIAL_TOKEN_FILE, ServerOptions};
use std::net::SocketAddr;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

/// mimalloc, not the system allocator: under sustained load glibc's malloc kept freed memory in
/// its per-thread arenas, so rss climbed to three or four times the live heap (tests/soak.rs).
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Runewatt — a fast, sandboxed, Home Assistant–compatible home automation server.
///
/// Apart from the config folder, the address, the web folder and --allow-unsigned, every option is only a
/// starting value: change it in the web app under Settings, where a saved setting wins over
/// its flag (and Reset goes back to the flag).
#[derive(Parser, Debug)]
#[command(version, about, long_about)]
struct Cli {
    /// Configuration / state directory.
    #[arg(long, short = 'c', env = "RUNEWATT_CONFIG_DIR", default_value = "./runewatt-config", global = true)]
    config_dir: PathBuf,

    /// Address to listen on. Defaults to loopback only; expose deliberately.
    #[arg(long, env = "RUNEWATT_BIND", default_value = "127.0.0.1:9288")]
    bind: SocketAddr,

    /// Serve a built web UI (e.g. web/dist) at `/`.
    #[arg(long, env = "RUNEWATT_WEB_DIR")]
    web_dir: Option<PathBuf>,

    /// Allow cross-origin requests from this origin (repeatable). Default: none.
    #[arg(long = "cors-origin")]
    cors_origins: Vec<String>,

    /// Folders picture sources may be in, besides the config folder's pictures/ (comma
    /// separated; Settings › Server › Pictures overrides it).
    #[arg(long = "picture-folder", env = "RUNEWATT_PICTURE_FOLDERS", value_delimiter = ',')]
    picture_folders: Vec<PathBuf>,

    /// Disable the built-in demo entities.
    #[arg(long)]
    no_demo: bool,

    /// Don't start the plugin runtime.
    #[arg(long)]
    no_plugins: bool,

    /// Extra local plugin catalog (`index.json`) to browse in the UI (repeatable).
    #[arg(long = "plugin-index")]
    plugin_indexes: Vec<PathBuf>,

    /// Read-only first-party plugin bundle. Defaults to plugins/ beside the executable.
    #[arg(long, env = "RUNEWATT_BUNDLED_PLUGINS")]
    bundled_plugins: Option<PathBuf>,

    /// Network plugin catalog: URL of a signed `index.json` (its `.sig` is fetched alongside).
    /// Trust its signing key with `runewatt-server trust add --index <key>`.
    #[arg(long = "plugin-catalog-url", requires = "plugin_catalog_name")]
    plugin_catalog_url: Option<String>,

    /// Name of that catalog (must match the index's `name` and the key's `index:<name>` scope).
    #[arg(long = "plugin-catalog-name")]
    plugin_catalog_name: Option<String>,

    /// Community plugin catalog: URL of a signed `community.json`. Defaults to Runewatt's own
    /// (found on GitHub every day, checked by machine, not reviewed); an empty value turns it off.
    #[arg(long = "plugin-community-catalog-url")]
    plugin_community_catalog_url: Option<String>,

    /// Fetch the catalog and packages through HTTP(S)_PROXY. Off by default: through a proxy
    /// Runewatt can't enforce its public-address policy (the proxy resolves names).
    #[arg(long = "plugin-catalog-use-proxy")]
    plugin_catalog_use_proxy: bool,

    /// How plugin code runs: `cranelift` (native code, default) or `pulley` (wasmtime's
    /// portable interpreter: no native code generated from plugin input; slower). See
    /// docs/security.md.
    #[arg(long = "plugin-engine", default_value = "cranelift")]
    plugin_engine: runewatt_plugin_host::EngineKind,

    /// Run plugins in a separate, locked-down process (Linux only, experimental): no files, no
    /// network of its own, a short list of system calls, and a memory cap where Runewatt's
    /// cgroup is delegated. See docs/process-isolation.md.
    #[arg(
        long = "plugin-isolation",
        env = "RUNEWATT_PLUGIN_ISOLATION",
        value_parser = clap::builder::BoolishValueParser::new()
    )]
    plugin_isolation: bool,

    /// Extra host names or IP addresses to treat as part of the LAN for `runewatt:lan`
    /// plugins (containers, tunnels, a device on another routed subnet). Hard blocks
    /// (loopback, cloud metadata, this host) still apply. Repeat or comma-separate.
    #[arg(long = "lan-extra-host", value_delimiter = ',')]
    lan_extra_hosts: Vec<String>,

    /// Address announced in plugin mDNS records (e.g. the HomeKit bridge) when Runewatt
    /// can't tell its own LAN address, such as behind Docker bridge networking.
    #[arg(long = "lan-advertise-ip")]
    lan_advertise_ip: Option<std::net::IpAddr>,

    /// Reach the LAN through the LAN agent at this address: a Unix socket path, or
    /// tcp://ip:port (docs/lan-deployment.md, option C). Plugins then use no network of
    /// this machine's own.
    #[arg(long = "lan-agent")]
    lan_agent: Option<String>,

    /// DEV ONLY: run unsigned/untrusted plugins (invalid signatures are still refused).
    #[arg(long, global = true)]
    allow_unsigned: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Run the server (default).
    Serve,
    /// Manage long-lived access tokens.
    Token {
        #[command(subcommand)]
        action: TokenCmd,
    },
    /// Manage installed plugins (takes effect on next start; the UI applies changes live).
    Plugin {
        #[command(subcommand)]
        action: PluginCmd,
    },
    /// Manage trusted plugin publisher keys.
    Trust {
        #[command(subcommand)]
        action: TrustCmd,
    },
    /// Back up the config directory, or restore it from a backup.
    Backup {
        #[command(subcommand)]
        action: BackupCmd,
    },
    /// Bring areas, devices and entities over from Home Assistant. Shows what it would add;
    /// --apply adds it (stop the server first). The Home Assistant folder is only read.
    ImportHa {
        /// Home Assistant's config folder (the one holding configuration.yaml and .storage).
        ha_dir: PathBuf,
        /// Add them. Without it, nothing changes.
        #[arg(long)]
        apply: bool,
        /// List every entry left out, not only how many.
        #[arg(long)]
        verbose: bool,
    },
    /// The plugin worker process (docs/process-isolation.md). The server starts it itself,
    /// with the protocol socket as fd 3; Linux only.
    #[command(hide = true)]
    PluginWorker {
        /// Lock down as the worker does, then try what the lockdown forbids.
        #[arg(long)]
        self_test: bool,
    },
}

#[derive(Subcommand, Debug)]
enum BackupCmd {
    /// Write an encrypted backup (works while the server runs).
    Create {
        /// Where to write it: a file, or a directory for a dated file. Default: backups/ in the
        /// config directory.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Include history and automation runs (history.db, traces.db).
        #[arg(long)]
        history: bool,
    },
    /// Replace the config directory with a backup. Stop the server first. The old directory is
    /// kept next to it as <dir>.before-restore-<time>.
    Restore {
        file: PathBuf,
        /// The backup key. Default: the config directory's own key (backup.key).
        #[arg(long, env = "RUNEWATT_BACKUP_KEY", hide_env_values = true)]
        key: Option<String>,
    },
    /// Show what a backup holds (no key needed).
    Info { file: PathBuf },
    /// Show the backup key, making one if there isn't one yet. Keep a copy somewhere other than
    /// this machine: restoring on another needs it.
    Key,
}

#[derive(Subcommand, Debug)]
enum PluginCmd {
    /// Install a .rwp package file.
    Install {
        file: PathBuf,
        /// Approve one requested capability (repeatable).
        #[arg(long = "grant")]
        grants: Vec<String>,
        /// Approve every capability the package requests.
        #[arg(long, conflicts_with = "grants")]
        grant_all: bool,
        /// JSON config file for the plugin.
        #[arg(long)]
        config: Option<PathBuf>,
        /// Approve an upgrade that asks for more than the installed version was granted
        /// (new capabilities, hosts, plain HTTP, domains, entity types). Without --grant /
        /// --grant-all an upgrade keeps the existing grants and refuses any widening.
        #[arg(long)]
        accept_changes: bool,
    },
    /// List installed plugins.
    List,
    /// Uninstall a plugin by id.
    Remove { id: String },
}

#[derive(Subcommand, Debug)]
enum TrustCmd {
    /// Trust a publisher key file (`<name>.pub.json` from `rwp keygen`).
    Add {
        key_file: PathBuf,
        /// Accept a key whose scope covers every plugin id (`*`).
        #[arg(long)]
        allow_wildcard_scope: bool,
        /// Trust it to sign plugin *catalogs* (`index:<name>` scopes) instead of packages.
        #[arg(long)]
        index: bool,
    },
    /// List trusted keys.
    List,
}

#[derive(Subcommand, Debug)]
enum TokenCmd {
    /// Create a token for the owner and print it once.
    Create {
        #[arg(long)]
        name: String,
        /// Scope to grant (repeatable), e.g. --scope states:read:light.* --scope services:call:light.
        /// Default: admin.
        #[arg(long = "scope")]
        scopes: Vec<String>,
        /// Lifetime in days, or "never". Default: never for admin tokens, 90 days otherwise.
        #[arg(long)]
        expires: Option<String>,
        /// user, mcp or card.
        #[arg(long, default_value = "user")]
        kind: String,
    },
    /// List tokens (secrets are never stored).
    List,
    /// Revoke a token by id.
    Revoke { id: String },
}

fn main() -> Result<()> {
    use tracing_subscriber::prelude::*;
    // The console shows what RUST_LOG says; Settings › Logs keeps info and up whatever it says
    // (runewatt_server::server_log).
    let console = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,tower_http=warn"));
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(console))
        .with(runewatt_server::server_log::layer())
        .init();
    let cli = Cli::parse();
    // Before anything touches the config folder: the worker reads and writes only fd 3.
    if let Some(Command::PluginWorker { self_test }) = cli.command {
        let ipc = if self_test {
            runewatt_plugin_host::ipc::worker_self_test
        } else {
            runewatt_plugin_host::ipc::worker_main
        };
        std::process::exit(ipc());
    }
    // In the image: give the config folder to PUID:PGID and stop being root, before any thread
    // starts (runewatt_server::run_as). Every command, not only the server, so `docker exec`
    // never leaves files root owns.
    runewatt_server::run_as::private_files();
    runewatt_server::run_as::drop_root(&cli.config_dir)?;
    let mut cli = cli;
    if matches!(cli.command, None | Some(Command::Serve)) {
        use runewatt_server::self_update;
        // A newer release Runewatt downloaded runs in place of this program (self_update.rs).
        // Not as root: it is no more trusted than the server that downloaded it.
        self_update::launch(&cli.config_dir);
        if let Some(dir) = self_update::running_staged() {
            cli.web_dir = Some(dir.join("web"));
            if dir.join("plugins").join("index.json").is_file() {
                cli.bundled_plugins = Some(dir.join("plugins"));
            }
            let config_dir = cli.config_dir.clone();
            std::thread::spawn(move || {
                std::thread::sleep(self_update::STAYS_UP);
                self_update::mark_good(&config_dir);
            });
        }
    }
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(run(cli))
}

async fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Some(Command::Token { action }) => token_cmd(&cli.config_dir, action),
        Some(Command::Plugin { action }) => plugin_cmd(&cli.config_dir, action, cli.allow_unsigned),
        Some(Command::Trust { action }) => trust_cmd(&cli.config_dir, action),
        Some(Command::Backup { action }) => backup_cmd(&cli.config_dir, action),
        Some(Command::ImportHa { ha_dir, apply, verbose }) => import_ha_cmd(&cli.config_dir, &ha_dir, apply, verbose),
        None | Some(Command::Serve) => serve(cli).await,
        Some(Command::PluginWorker { .. }) => unreachable!("handled in main"),
    }
}

fn import_ha_cmd(dir: &std::path::Path, ha_dir: &std::path::Path, apply: bool, verbose: bool) -> Result<()> {
    use runewatt_server::ha_import;
    let r = if apply { ha_import::apply(ha_dir, dir)? } else { ha_import::preview(ha_dir, dir)? };
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let three = |a: usize, d: usize, e: usize| {
        format!(
            "{}, {} and {}",
            count(a, "area", "areas"),
            count(d, "device", "devices"),
            count(e, "entity", "entities")
        )
    };
    let (areas, devices, entities) = r.found;
    println!("Home Assistant has {}.", three(areas, devices, entities));
    let verb = if apply { "Added" } else { "Would add" };
    println!("{verb} {} to {}.", three(r.areas.len(), r.devices.len(), r.entities.len()), dir.display());
    if r.found_helpers > 0 {
        println!("{verb} {} of Home Assistant's {}.", r.helpers.len(), count(r.found_helpers, "helper", "helpers"));
    }
    if r.found_automations > 0 {
        let drafts = if r.automation_drafts.is_empty() {
            String::new()
        } else {
            format!(", {} of them as drafts with problems to fix", r.automation_drafts.len())
        };
        println!(
            "{verb} {} of Home Assistant's {}{drafts}. They're off until you turn them on, so they don't run \
             twice while Home Assistant still runs them.",
            r.automations.len(),
            count(r.found_automations, "automation", "automations"),
        );
    }
    if r.found_scripts > 0 {
        println!("{verb} {} of Home Assistant's {}.", r.scripts.len(), count(r.found_scripts, "script", "scripts"));
    }
    if r.found_scenes > 0 {
        println!("{verb} {} of Home Assistant's {}.", r.scenes.len(), count(r.found_scenes, "scene", "scenes"));
    }
    if r.states > 0 {
        println!(
            "{} {} as unavailable, with names, icons and units, until an integration or plugin that provides \
             {} starts ({} from Home Assistant's last saved state).",
            count(r.states, "entity", "entities"),
            match (apply, r.states == 1) {
                (true, true) => "shows",
                (true, false) => "show",
                (false, _) => "would show",
            },
            if r.states == 1 { "it" } else { "them" },
            r.states_from_ha
        );
    }
    if !r.platforms.is_empty() {
        println!("\nBy integration:");
        let mut p: Vec<_> = r.platforms.iter().collect();
        p.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        for (name, n) in p {
            println!("  {name:<24} {n}");
        }
    }
    if !r.skipped.is_empty() {
        println!("\nLeft out: {}", r.skipped.len());
        let mut why: std::collections::BTreeMap<(&str, &str), usize> = Default::default();
        for s in &r.skipped {
            *why.entry((s.kind, s.why.as_str())).or_default() += 1;
        }
        if verbose {
            for s in &r.skipped {
                println!("  {} {}: {}", s.kind, s.what, s.why);
            }
        } else {
            for ((kind, reason), n) in why {
                println!("  {n} {kind}: {reason}");
            }
            println!("  (--verbose lists each one)");
        }
    }
    if !apply {
        println!("\nNothing has changed. Stop the server and run again with --apply to add them.");
    }
    Ok(())
}

fn backup_cmd(dir: &std::path::Path, action: BackupCmd) -> Result<()> {
    use runewatt_server::backup;
    let say_key = |key: &backup::BackupKey| {
        println!("Backup key: {}", key.show());
        println!("Keep a copy somewhere other than this machine: restoring on another one needs it.");
        // Shown, so the web app doesn't offer to show it.
        let _ = runewatt_server::backups::mark_key_shown(dir);
    };
    match action {
        BackupCmd::Create { out, history } => {
            let (key, made) = backup::load_or_create_key(dir)?;
            if made {
                say_key(&key);
            }
            let now = chrono::Utc::now();
            let name = backup::file_name(now);
            let out = match out {
                None => dir.join(backup::BACKUP_DIR).join(name),
                Some(p) if p.is_dir() => p.join(name),
                Some(p) => p,
            };
            let h = backup::create(dir, &out, &key, &backup::Options { history, created: Some(now) })?;
            println!("{} ({} files, {} bytes before compression, key {})", out.display(), h.files, h.bytes, h.key_id);
        }
        BackupCmd::Restore { file, key } => {
            let key = match key {
                Some(k) => backup::BackupKey::parse(&k)?,
                None => backup::load_or_create_key(dir)?.0,
            };
            let r = backup::restore(&file, dir, &key)?;
            println!(
                "Restored the backup from {} (Runewatt {}) into {}.",
                r.header.created.format("%Y-%m-%d %H:%M UTC"),
                r.header.runewatt,
                dir.display()
            );
            if let Some(p) = r.previous {
                println!("The directory it replaced is at {}.", p.display());
            }
        }
        BackupCmd::Info { file } => {
            let h = backup::read_header(&file)?;
            println!("Made {} by Runewatt {}", h.created.format("%Y-%m-%d %H:%M UTC"), h.runewatt);
            println!("{} files, {} bytes before compression", h.files, h.bytes);
            println!("History and automation runs: {}", if h.history { "yes" } else { "no" });
            println!("Opens with key {}", h.key_id);
        }
        BackupCmd::Key => {
            let (key, _) = backup::load_or_create_key(dir)?;
            say_key(&key);
            println!("Key id: {}", key.id());
        }
    }
    Ok(())
}

fn token_cmd(dir: &std::path::Path, action: TokenCmd) -> Result<()> {
    let auth = AuthStore::load(Some(dir)).context("loading auth store")?;
    match action {
        TokenCmd::Create { name, scopes, expires, kind } => {
            use runewatt_api::auth::{DEFAULT_TOKEN_DAYS, MAX_TOKEN_DAYS, TokenKind};
            use runewatt_api::scope::ScopeSet;
            let Some(owner) = auth.users().into_iter().find(|u| u.is_owner) else {
                bail!("no owner yet — start the server once to onboard");
            };
            let scopes = if scopes.is_empty() { vec!["admin".to_owned()] } else { scopes };
            let set = ScopeSet::parse_all(&scopes).map_err(|e| anyhow::anyhow!(e.0))?;
            let kind = TokenKind::parse(&kind).context("--kind must be user, mcp or card")?;
            let days = match expires.as_deref() {
                Some("never") => None,
                Some(d) => {
                    let d: f64 = d.parse().context("--expires must be a number of days or \"never\"")?;
                    if !(d > 0.0 && d <= MAX_TOKEN_DAYS) {
                        bail!("--expires must be between 0 and {MAX_TOKEN_DAYS} days, or \"never\"");
                    }
                    Some(d)
                }
                None if set.is_admin() => None,
                None => Some(DEFAULT_TOKEN_DAYS),
            };
            let expires_at =
                days.map(|d| runewatt_core::time::now() + chrono::TimeDelta::milliseconds((d * 86_400_000.0) as i64));
            let (rec, token) = auth.create_token_with(&owner.id, &name, &set, kind, expires_at)?;
            eprintln!(
                "Created token {} ({name}) with scopes: {}. It will not be shown again:",
                rec.id,
                rec.scopes.join(" ")
            );
            println!("{token}");
        }
        TokenCmd::List => {
            println!("ID\tCREATED\tEXPIRES\tKIND\tNAME\tSCOPES");
            for t in auth.tokens() {
                let exp = t.expires_at.as_ref().map(runewatt_core::time::isoformat).unwrap_or_else(|| "never".into());
                println!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    t.id,
                    runewatt_core::time::isoformat(&t.created_at),
                    exp,
                    t.kind.as_str(),
                    t.name,
                    t.scopes.join(" ")
                );
            }
        }
        TokenCmd::Revoke { id } => {
            if !auth.revoke(&id)? {
                bail!("no token with id {id}");
            }
            eprintln!("Revoked {id}");
        }
    }
    Ok(())
}

fn plugin_cmd(dir: &std::path::Path, action: PluginCmd, allow_unsigned: bool) -> Result<()> {
    use runewatt_server::plugins::{self, Grants};
    match action {
        PluginCmd::Install { file, grants, grant_all, config, accept_changes } => {
            let config = match config {
                Some(p) => Some(
                    serde_json::from_slice(&std::fs::read(&p)?).with_context(|| format!("parsing {}", p.display()))?,
                ),
                None => None,
            };
            let g = match (grant_all, grants.is_empty()) {
                (true, _) => Grants::All,
                (false, false) => Grants::Some(grants),
                (false, true) => Grants::Keep,
            };
            let e = plugins::cli_install_with(dir, &file, g, allow_unsigned, config, accept_changes)?;
            eprintln!(
                "Installed {} {} (signed by: {})",
                e.id,
                e.version,
                if e.signed_by.is_empty() { "nobody".into() } else { e.signed_by.join(", ") }
            );
            eprintln!(
                "Approved capabilities: {}",
                if e.approved_capabilities.is_empty() { "none".into() } else { e.approved_capabilities.join(", ") }
            );
        }
        PluginCmd::List => {
            for e in plugins::cli_list(dir)? {
                println!(
                    "{}\t{}\t{}\t{}",
                    e.id,
                    e.version,
                    if e.enabled { "enabled" } else { "disabled" },
                    e.approved_capabilities.join(",")
                );
            }
        }
        PluginCmd::Remove { id } => {
            let e = plugins::cli_remove(dir, &id)?;
            eprintln!("Removed {} {}", e.id, e.version);
        }
    }
    Ok(())
}

fn trust_cmd(dir: &std::path::Path, action: TrustCmd) -> Result<()> {
    use runewatt_server::plugins;
    match action {
        TrustCmd::Add { key_file, allow_wildcard_scope, index } => {
            let k = if index {
                plugins::cli_trust_add_index(dir, &key_file)?
            } else {
                plugins::cli_trust_add_with(dir, &key_file, allow_wildcard_scope)?
            };
            eprintln!("Trusting key {} ({}) for plugins matching: {}", k.key_id, k.name, k.scopes.join(", "));
        }
        TrustCmd::List => {
            for k in plugins::cli_trust_list(dir)? {
                println!("{}\t{}\t{}", k.key_id, k.name, k.scopes.join(","));
            }
        }
    }
    Ok(())
}

async fn serve(cli: Cli) -> Result<()> {
    let bundled_dir = cli.bundled_plugins.clone().or_else(|| {
        let dir = std::env::current_exe().ok()?.parent()?.join("plugins");
        dir.join("index.json").is_file().then_some(dir)
    });
    let opts = ServerOptions {
        config_dir: cli.config_dir.clone(),
        bind: cli.bind,
        web_dir: cli.web_dir,
        cors_origins: cli.cors_origins,
        demo: !cli.no_demo,
        picture_folders: cli.picture_folders,
        plugins: runewatt_server::plugins::PluginOptions {
            enabled: !cli.no_plugins,
            isolation: cli.plugin_isolation,
            indexes: cli.plugin_indexes,
            bundled_dir: bundled_dir.clone(),
            allow_unsigned: cli.allow_unsigned,
            remote_index: cli
                .plugin_catalog_url
                .zip(cli.plugin_catalog_name)
                .map(|(url, name)| runewatt_server::plugins::RemoteIndex { name, url }),
            // With Runewatt's own plugin bundle, Runewatt's own community catalog (as the
            // official catalog defaults to Runewatt's own).
            community_index: cli
                .plugin_community_catalog_url
                .or_else(|| bundled_dir.is_some().then(|| runewatt_server::plugins::COMMUNITY_URL.to_string())),
            net: runewatt_pkg::net::NetConfig {
                use_env_proxy: cli.plugin_catalog_use_proxy,
                ..runewatt_server::plugins::PluginOptions::default().net
            },
            policy: runewatt_plugin_host::HostPolicy {
                engine: cli.plugin_engine,
                lan_extra_hosts: cli.lan_extra_hosts,
                lan_advertise_ip: cli.lan_advertise_ip,
                lan_agent: cli.lan_agent,
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };
    if cli.allow_unsigned {
        tracing::warn!("--allow-unsigned: untrusted plugins can be installed (development only)");
    }
    // Before the connection limit is worked out from it (runewatt_api::serve).
    if let Some(files) = runewatt_api::serve::raise_open_file_limit() {
        tracing::debug!("open-file limit: {files}");
    }
    loop {
        let next = opts.clone();
        let config_dir = cli.config_dir.clone();
        // Each generation owns its executor. Dropping it also cancels upgraded sockets and
        // detached integration tasks, so none can continue using the previous configuration.
        let action = tokio::task::spawn_blocking(move || -> Result<u8> {
            let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            let result = runtime.block_on(async move {
                let server = runewatt_server::start(next).await?;
                if let Some(token) = &server.initial_token {
                    println!(
                        "\n  Welcome to Runewatt! Your owner access token (also saved to {}):\n\n  {token}\n",
                        config_dir.join(INITIAL_TOKEN_FILE).display()
                    );
                }
                println!("  Listening on http://{}", server.local_addr);
                let backups = server.backups.clone();
                let updates = server.updates.clone();
                let health = server.health.clone();
                let action = tokio::select! {
                    () = shutdown_signal() => 0,
                    () = backups.restart_requested() => 1,
                    () = updates.restart_requested() => 1,
                    () = health.restart_requested() => 1,
                    () = server.settings.apply_requested.notified() => 2,
                };
                tracing::info!("shutting down");
                server.shutdown().await?;
                Ok(action)
            });
            runtime.shutdown_timeout(std::time::Duration::from_secs(5));
            result
        })
        .await??;
        if action == 2 {
            continue;
        }
        if action == 1 {
            restart_process()?;
        }
        return Ok(());
    }
}

/// Start this program again with the same arguments, to put a restore or a downloaded release
/// in place, or when an admin presses Restart Runewatt. On Unix it replaces this process (the same process id: Docker and systemd see one
/// server throughout); elsewhere it starts a new one and this one exits. A release from
/// `updates/` starts the program that started it, which picks the release to run again.
fn restart_process() -> Result<()> {
    tracing::info!("starting again");
    let mut cmd = runewatt_server::self_update::restart_command()?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(cmd.exec().into())
    }
    #[cfg(not(unix))]
    {
        cmd.spawn()?;
        Ok(())
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { () = ctrl_c => {}, () = term => {} }
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::{CommandFactory as _, Parser as _};

    /// `RUNEWATT_PLUGIN_ISOLATION=1` (as docs/systemd.md's drop-in sets it) must parse, not only
    /// `true`: a value clap refuses stops the server from starting at all.
    #[test]
    fn plugin_isolation_env_takes_1_and_true() {
        // The env var goes through the flag's own value parser. Taking a value here runs the
        // same parser without touching the process environment.
        let cmd = Cli::command().mut_arg("plugin_isolation", |a| a.action(clap::ArgAction::Set));
        for (raw, want) in [("1", true), ("true", true), ("yes", true), ("on", true), ("0", false), ("false", false)] {
            let m = cmd
                .clone()
                .try_get_matches_from(["runewatt-server", "--plugin-isolation", raw])
                .unwrap_or_else(|e| panic!("{raw}: {e}"));
            assert_eq!(m.get_one::<bool>("plugin_isolation"), Some(&want), "{raw}");
        }
        assert!(Cli::try_parse_from(["runewatt-server", "--plugin-isolation"]).is_ok_and(|c| c.plugin_isolation));
        assert!(Cli::try_parse_from(["runewatt-server"]).is_ok_and(|c| !c.plugin_isolation));
    }
}
