//! Runewatt server wiring: load core, onboard, mount the API, run until shutdown.

pub mod adhoc;
pub mod area_photos;
pub mod automations;
pub mod backup;
pub mod backups;
pub mod camera;
pub mod code_cards;
pub mod conversation;
pub mod coordinates;
pub mod dashboard_pictures;
pub(crate) mod dashboard_replies;
pub mod dashboards;
pub mod demo;
pub mod device_sources_ws;
pub mod dir_lock;
pub mod eink;
pub mod energy;
pub mod entity_services;
pub mod floor_label_ws;
pub mod geo;
pub mod ha_bridge;
pub mod ha_import;
pub mod ha_yaml;
pub mod health;
pub mod helpers;
pub mod home_mode;
pub mod icons;
pub mod images;
pub mod logbook;
pub mod media_art;
pub mod mobile_app;
pub mod mqtt_broker;
mod mqtt_diagnostics;
pub mod notify;
pub mod offsite;
pub mod performance;
pub mod persistent_notification;
pub mod person;
pub mod picture_sources;
pub mod pipelines;
pub mod plugins;
pub mod radio_ui;
mod radio_ui_access;
pub mod radios;
pub mod recorder;
pub mod registry_ws;
pub mod restore;
pub mod run_as;
pub mod run_log;
pub mod scenes;
pub mod scripts;
pub mod self_update;
pub mod server_log;
pub mod settings;
mod sqlite_db;
pub mod statistics;
pub mod sun;
pub mod templates;
mod temporal;
pub mod trash;
pub mod user_data;
mod vacuum_rooms;
#[cfg(test)]
mod web_types;
pub mod webhooks;
pub mod wyoming;
pub mod zigbee;
pub mod zone;
pub mod zwave;

use anyhow::{Context as _, Result};
use entity_services::EntityServiceRouter;
use plugins::{PluginOptions, PluginSystem, PluginsExt};
use recorder::{HistoryExt, Recorder};
use runewatt_api::auth::{AuthStore, write_secret_file};
use runewatt_api::{ApiOptions, AppState};
use runewatt_core::Runewatt;
use runewatt_core::event::event_types;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub config_dir: PathBuf,
    pub bind: SocketAddr,
    pub web_dir: Option<PathBuf>,
    pub cors_origins: Vec<String>,
    pub demo: bool,
    pub plugins: PluginOptions,
    /// How long state history is kept on disk (`history.db` in the config dir); 0 keeps it in
    /// memory only (48 hours, lost on restart).
    pub history_days: u32,
    /// Largest the history database may grow; the oldest days go first.
    pub history_max_mb: u32,
    /// How long automation runs are kept on disk (`traces.db`); 0 keeps each automation's
    /// last 20 in memory only.
    pub trace_days: u32,
    /// Largest the runs database may grow; the oldest runs go first.
    pub trace_max_mb: u32,
    /// Cameras: WebRTC on or off, the address it offers, viewers per camera.
    pub cameras: camera::CameraOptions,
    /// Bridge mode: mirror a running Home Assistant (off unless turned on in Settings).
    pub ha: ha_bridge::HaOptions,
    /// Connection limits: most sockets open at once, time allowed for a request's head.
    pub http: runewatt_api::serve::ServeOptions,
    /// Scheduled backups: how often, how many are kept, where (`backups.rs`).
    pub backups: backups::BackupOptions,
    /// How long after starting the backup schedule is first checked.
    pub backup_first_check: std::time::Duration,
    /// The built-in MQTT broker (`mqtt_broker.rs`).
    pub mqtt: mqtt_broker::MqttOptions,
    /// Whether and when Runewatt updates itself (`self_update.rs`).
    pub updates: self_update::UpdateOptions,
    /// Code cards run on dashboards (docs/code-cards.md). Off until their independent review.
    pub code_cards: bool,
    /// The location picker looks up places and shows street maps from OpenStreetMap, through
    /// the server (`geo/`). On unless turned off in Settings › Local network.
    pub online_maps: bool,
    /// Folders picture sources may be in, besides the config folder's `pictures/`
    /// (`picture_sources/`; Settings › Server › Pictures).
    pub picture_folders: Vec<PathBuf>,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            config_dir: PathBuf::from("./runewatt-config"),
            bind: SocketAddr::from(([127, 0, 0, 1], 9288)),
            web_dir: None,
            cors_origins: vec![],
            demo: true,
            plugins: PluginOptions::default(),
            history_days: 10,
            history_max_mb: 1024,
            trace_days: 30,
            trace_max_mb: 256,
            cameras: camera::CameraOptions::default(),
            ha: ha_bridge::HaOptions::default(),
            http: runewatt_api::serve::ServeOptions::default(),
            backups: backups::BackupOptions::default(),
            backup_first_check: backups::FIRST_CHECK,
            mqtt: mqtt_broker::MqttOptions::default(),
            updates: self_update::UpdateOptions::default(),
            code_cards: false,
            online_maps: true,
            picture_folders: Vec::new(),
        }
    }
}

/// A running server.
pub struct Server {
    pub settings: Arc<settings::Settings>,
    pub runewatt: Runewatt,
    config_dir: PathBuf,
    pub auth: Arc<AuthStore>,
    pub local_addr: SocketAddr,
    /// Plaintext owner token if this start performed first-run onboarding.
    pub initial_token: Option<String>,
    /// The plugin runtime (None when plugins are disabled).
    pub plugins: Option<Arc<PluginSystem>>,
    pub recorder: Arc<Recorder>,
    pub automations: Arc<automations::AutomationSystem>,
    pub scripts: Arc<scripts::ScriptSystem>,
    pub scenes: Arc<scenes::SceneSystem>,
    /// Entity-service router. Services hold it weakly, so the server keeps it alive (without
    /// this, `--no-plugins` left nothing holding it and every entity service failed).
    router: Arc<EntityServiceRouter>,
    /// Camera streams and snapshots.
    pub cameras: Arc<camera::Cameras>,
    /// Bridge mode (Home Assistant's entities, mirrored).
    pub bridge: Arc<ha_bridge::HaBridge>,
    /// Backups the server makes (on a schedule, and from the web app).
    pub backups: Arc<backups::Backups>,
    /// Long-term statistics of sensors.
    pub statistics: Arc<statistics::Statistics>,
    /// Voice satellites, kept connected.
    pub satellites: Arc<wyoming::satellite::Satellites>,
    /// The built-in MQTT broker, and the address devices reach it at (None: not listening).
    pub mqtt: Arc<mqtt_broker::Broker>,
    pub mqtt_addr: Option<SocketAddr>,
    pub zigbee: Arc<zigbee::Zigbee>,
    pub zwave: Arc<zwave::Zwave>,
    /// Downloads newer releases and asks for a restart into them (`self_update.rs`).
    pub updates: Arc<self_update::Updater>,
    /// Settings › Health, and its Restart Runewatt button (`health.rs`).
    pub health: Arc<health::Health>,
    shutdown: Option<oneshot::Sender<()>>,
    join: JoinHandle<()>,
    background: Vec<JoinHandle<()>>,
    /// The config directory is ours until the server is dropped (`dir_lock.rs`).
    _lock: dir_lock::DirLock,
}

/// Name of the file (inside the config dir) holding the first-run owner token.
pub const INITIAL_TOKEN_FILE: &str = "initial_token";

/// Delete the first-run token's file, its token revoked.
fn forget_first_run_token(path: &std::path::Path) {
    match std::fs::remove_file(path) {
        Ok(()) => tracing::info!(path = %path.display(), "the first-run token was revoked: deleted its file"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(path = %path.display(), "the first-run token was revoked, but its file stays: {e}"),
    }
}

/// [`forget_first_run_token`] once token `id` is revoked. (A missed revocation is caught at the
/// next start.)
async fn forget_when_revoked(mut revoked: tokio::sync::broadcast::Receiver<String>, id: String, path: PathBuf) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match revoked.recv().await {
            Ok(r) if r == id => break,
            Ok(_) | Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
    forget_first_run_token(&path);
}

/// Load state, onboard if needed, bind, and start serving in the background.
pub async fn start(mut flags: ServerOptions) -> Result<Server> {
    // Settings saved from the web sit on top of the flags.
    let config_dir = flags.config_dir.clone();
    let lock = dir_lock::acquire(&config_dir)?;
    // The MQTT broker's password, made up on first start, is the default Settings shows.
    if flags.mqtt.password.is_empty() {
        flags.mqtt.password = mqtt_broker::password(&config_dir).context("making the MQTT broker's password")?;
    }
    // A restore from the web app goes in before anything is read (backup::apply_staged).
    match backup::apply_staged(&config_dir) {
        Ok(Some(a)) => tracing::warn!(
            made = %a.header.created.format("%Y-%m-%d %H:%M UTC"),
            previous = %a.previous.display(),
            "restored the backup; what was here before is kept in `previous`"
        ),
        Ok(None) => {}
        Err(e) => tracing::error!("{e:#}"),
    }
    let (settings, opts) = settings::Settings::load(&config_dir, flags);
    if opts.plugins.enabled && opts.plugins.policy.engine == runewatt_plugin_host::EngineKind::Pulley {
        tracing::info!("plugins run on the Pulley interpreter (no native code generated from plugin input)");
    }
    // TLS for plugin HTTP; a no-op if a provider was already installed.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let runewatt = Runewatt::load(&opts.config_dir).context("loading core state")?;
    runewatt.set_run_state("STARTING");
    let auth = Arc::new(AuthStore::load(Some(&opts.config_dir)).context("loading auth store")?);

    let initial_token = auth.ensure_owner().context("creating owner")?;
    if let Some(token) = &initial_token {
        let path = opts.config_dir.join(INITIAL_TOKEN_FILE);
        write_secret_file(&path, &format!("{token}\n")).context("writing initial token")?;
        tracing::warn!(path = %path.display(), "first run: created owner account and access token");
    }

    for c in ["api", "websocket_api", "http"] {
        runewatt.add_component(c);
    }
    let mut background = Vec::new();
    // The first-run token's file goes with the token: revoked (Settings › Accounts offers it once
    // the owner has a password), it isn't left in the config folder (v0.4 review).
    let first_run = opts.config_dir.join(INITIAL_TOKEN_FILE);
    match std::fs::read_to_string(&first_run).map(|t| auth.token_id_of(&t)) {
        Ok(Some(id)) => background.push(tokio::spawn(forget_when_revoked(auth.subscribe_revocations(), id, first_run))),
        Ok(None) => forget_first_run_token(&first_run),
        Err(_) => {}
    }
    // Entities come back as `unavailable` placeholders until their integration re-asserts them.
    restore::restore(&runewatt, &opts.config_dir);
    background.push(restore::spawn_saver(runewatt.clone(), opts.config_dir.clone()));
    // Owners get the plugin service-call deadline plus a little slack (plugins enforce their
    // own deadline first; this one also covers built-in integrations).
    let owner_deadline = opts.plugins.policy.service_call_deadline.min(opts.plugins.policy.call_timeout)
        + std::time::Duration::from_secs(1);
    let router = EntityServiceRouter::with_deadline(runewatt.clone(), owner_deadline);
    let disk = (opts.history_days > 0).then(|| recorder::DiskOptions {
        path: opts.config_dir.join(recorder::HISTORY_DB),
        keep_days: opts.history_days,
        max_bytes: u64::from(opts.history_max_mb) << 20,
    });
    let (recorder, rec_task) = Recorder::start_with(&runewatt, disk);
    background.push(rec_task);
    runewatt.add_component("history");
    // Long-term statistics (docs/statistics.md), from states as they change.
    let statistics = statistics::Statistics::open(runewatt.clone(), &opts.config_dir).context("opening statistics")?;
    background.push(statistics.spawn());
    runewatt.add_component("recorder");
    // The energy dashboard's meters (`energy/*`), read from long-term statistics.
    let energy = energy::Energy::load(
        runewatt.clone(),
        statistics.clone(),
        Some(recorder.clone()),
        Some(opts.config_dir.clone()),
    );
    home_mode::setup(&runewatt, &router, Some(&opts.config_dir));
    // Before plugins, so helpers keep their entity ids.
    let helpers = helpers::setup(&runewatt, &router, Some(&opts.config_dir));
    // Scenes too, before plugins, so saved scenes keep their entity ids.
    let scenes = scenes::SceneSystem::start(&runewatt, &router, Some(&opts.config_dir));
    background.push(helpers.watch());
    background.push(helpers.follow_schedules());
    background.push(helpers.follow_templates());
    // Zones (zone.*): home from Settings, the rest from Settings › Zones.
    let zones = zone::Zones::load(runewatt.clone(), Some(&opts.config_dir));
    background.push(zones.watch());
    // People (person.*), before plugins so they keep their entity ids.
    let people = person::People::load(runewatt.clone(), auth.clone(), Some(&opts.config_dir));
    background.push(people.watch());
    background.extend(sun::setup(&runewatt));
    if opts.demo {
        background.push(demo::setup(&runewatt, &router).context("demo setup")?);
    }
    // Plugins reach the broker as `runewatt`; devices over TCP once the listener is up.
    let mqtt =
        mqtt_broker::Broker::open(opts.mqtt.clone(), &opts.config_dir).context("opening MQTT retained storage")?;
    // Zigbee2MQTT, run by Runewatt on the broker for a USB stick (Settings › Radios).
    let zigbee = zigbee::Zigbee::new(&opts.config_dir, mqtt.clone());
    let zwave = zwave::Zwave::new(&opts.config_dir, mqtt.clone(), opts.mqtt.clone());
    let mut state = AppState::new(runewatt.clone(), auth.clone())
        .with_extension(Arc::new(HistoryExt(recorder.clone())))
        .with_extension(Arc::new(logbook::LogbookExt { recorder: recorder.clone(), runewatt: runewatt.clone() }));
    // Who changed what, kept with history (the durable logbook). Set up before plugins start:
    // their first catalog check may update some, which the audit log notes.
    state.activity.set_store(recorder.clone());
    record_start(&state.activity, recorder.as_ref());
    let broker_login = plugins::discovery::BrokerLogin::default();
    let plugins = if opts.plugins.enabled {
        let mut popts = opts.plugins.clone();
        popts.activity = plugins::AuditLog(Some(state.activity.clone()));
        popts.local_services.0.push(Arc::new(mqtt_broker::Internal(mqtt.clone())));
        let broker = mqtt.clone();
        popts.mqtt_retained =
            plugins::discovery::Retained(Some(Arc::new(move |f, max, bytes| broker.retained_under(f, max, bytes))));
        popts.broker_login = broker_login.clone();
        popts.serial_reserved.0.push(Arc::new(radios::RadioSticks { zigbee: zigbee.clone(), zwave: zwave.clone() }));
        let (sys, task) = PluginSystem::start(&runewatt, router.clone(), &opts.config_dir, popts)
            .await
            .context("starting plugin runtime")?;
        background.push(task);
        Some(sys)
    } else {
        None
    };

    let mut extra_routes = recorder::history_routes(recorder.clone());
    extra_routes.extend(mqtt_diagnostics::routes(mqtt.clone()));
    // Automations run as the actor the activity log knows them by, so they start after it.
    let automations = automations::AutomationSystem::start(&runewatt, state.activity.clone(), Some(&opts.config_dir));
    automations.set_recorder(recorder.clone());
    if opts.trace_days > 0 {
        let o = run_log::RunLogOptions {
            path: opts.config_dir.join(run_log::TRACES_DB),
            keep_days: opts.trace_days,
            max_bytes: u64::from(opts.trace_max_mb) << 20,
        };
        match sqlite_db::open_or_reset(&o.path, || run_log::RunLog::open(&o)) {
            Ok(log) => automations.set_run_log(Arc::new(log)),
            Err(e) => tracing::error!("automation runs won't be kept on disk: {e}"),
        }
    }
    state = state.with_extension(Arc::new(automations::AutomationsExt(automations.clone())));
    extra_routes.extend(automations::routes(automations.clone()));
    // Home Assistant's phone apps: registering a phone, and its webhook.
    let phones =
        mobile_app::MobileApps::load(runewatt.clone(), auth.clone(), state.activity.clone(), Some(&opts.config_dir));
    phones.set_people(people.clone());
    state = state.with_extension(Arc::new(mobile_app::MobileAppsExt(phones.clone())));
    state = state.with_extension(Arc::new(person::PeopleExt(people.clone())));
    state = state.with_extension(Arc::new(zone::ZonesExt(zones.clone())));
    let voice_services = wyoming::services::Services::load(Some(&opts.config_dir));
    voice_services.with_bundled_tts();
    voice_services.with_entities(&runewatt);
    state = state.with_extension(Arc::new(wyoming::services::ServicesExt(voice_services.clone())));
    extra_routes.extend(mobile_app::routes(phones.clone()));
    extra_routes.extend(webhooks::routes(automations.clone(), Some(phones)));
    // Scripts run as the actor the activity log knows them by, as automations do.
    let scripts = scripts::ScriptSystem::start(&runewatt, state.activity.clone(), Some(&opts.config_dir));
    state = state.with_extension(Arc::new(scripts::ScriptsExt(scripts.clone())));
    // `execute_script` and `subscribe_trigger`.
    let adhoc = adhoc::AdHoc::start(&runewatt, state.activity.clone());
    state = state.with_extension(Arc::new(adhoc::AdHocExt(adhoc)));
    extra_routes.extend(scripts::routes(scripts.clone()));
    extra_routes.extend(templates::routes(runewatt.clone()));
    state = state.with_extension(Arc::new(scenes::ScenesExt(scenes.clone())));
    extra_routes.extend(scenes::routes(scenes.clone()));
    // Voice's conversation agent (docs/voice.md): conversation.process, REST and WebSocket.
    let conversation = conversation::Agent::new(&runewatt);
    conversation.with_automations(automations.engine().clone());
    conversation.register_service();
    let brain = conversation::brain::Brain::load(Some(&opts.config_dir));
    conversation.with_brain(brain.clone());
    state = state.with_extension(Arc::new(conversation::brain::BrainExt(brain)));
    state = state.with_extension(Arc::new(conversation::ConversationExt(conversation.clone())));
    let pipelines =
        pipelines::Pipelines::load(Some(&opts.config_dir), voice_services.clone(), conversation.languages());
    pipelines.with_agent(conversation.clone());
    pipelines.register_speak(runewatt.clone());
    let satellites = wyoming::satellite::Satellites::load(
        Some(&opts.config_dir),
        runewatt.clone(),
        voice_services.clone(),
        pipelines.clone(),
    );
    satellites.with_activity(state.activity.clone());
    satellites.start(router.clone());
    extra_routes.extend(pipelines::run::routes(pipelines.clone()));
    state = state.with_extension(Arc::new(pipelines::PipelinesExt(pipelines.clone())));
    extra_routes.extend(conversation::routes(conversation));
    // Notifications on phones and computers: notify.runewatt, and turning them on from the web app.
    let notifier = notify::Notifier::new(runewatt.clone(), auth.clone(), Some(&opts.config_dir))
        .context("starting notifications")?;
    notifier.register();
    extra_routes.extend(notify::routes(notifier.clone()));
    state = state.with_extension(Arc::new(notify::NotifyExt(notifier)));
    // Notifications that stay in the web app until dismissed: persistent_notification.*.
    let notes = persistent_notification::Notes::load(runewatt.clone(), Some(&opts.config_dir));
    notes.register();
    state = state.with_extension(Arc::new(persistent_notification::NotesExt(notes)));
    // Bridge mode: Home Assistant's entities, mirrored (does nothing until turned on).
    let bridge = ha_bridge::HaBridge::new(runewatt.clone(), router.clone(), Some(opts.config_dir.clone()));
    bridge.configure(opts.ha.clone());
    state = state.with_extension(Arc::new(ha_bridge::HaBridgeExt(bridge.clone())));
    // Bringing a Home Assistant setup over from the web app: its files, or a running one.
    ha_import::sweep(&opts.config_dir);
    extra_routes.extend(ha_import::routes(Arc::new(ha_import::Live {
        runewatt: runewatt.clone(),
        config_dir: opts.config_dir.clone(),
        helpers: helpers.clone(),
        automations: automations.clone(),
        scripts: scripts.clone(),
        scenes: scenes.clone(),
        bridge: Some(bridge.clone()),
        energy: Some(energy.clone()),
        busy: parking_lot::Mutex::new(()),
    })));
    if let Some(p) = &plugins {
        state = state.with_extension(Arc::new(PluginsExt(p.clone())));
        extra_routes.extend(plugins::plugin_routes(p.clone()));
    }
    let cameras = camera::Cameras::new(
        runewatt.clone(),
        router.clone(),
        plugins.clone(),
        Some(auth.clone()),
        opts.cameras.clone(),
    );
    state = state.with_extension(Arc::new(camera::CameraExt(cameras.clone())));
    extra_routes.extend(camera::routes(cameras.clone()));
    state = state.with_extension(Arc::new(media_art::MediaArtExt(media_art::MediaArt::new(
        runewatt.clone(),
        router.clone(),
        plugins.clone(),
    ))));
    state = state.with_extension(Arc::new(images::ImagesExt(images::Images::new(
        runewatt.clone(),
        router.clone(),
        plugins.clone(),
    ))));
    // Backups on a schedule and from the web app (`runewatt/backups/*`).
    let backups = backups::Backups::new(&opts.config_dir, settings.clone(), runewatt.clone());
    if let Some(p) = &plugins {
        backups.set_plugins(p.clone());
    }
    backups.sweep();
    backups.adopt_made();
    background.push(backups.spawn(opts.backup_first_check));
    state = state.with_extension(Arc::new(backups::BackupsExt(backups.clone())));
    let updates = self_update::Updater::new(
        opts.config_dir.clone(),
        settings.clone(),
        plugins.clone(),
        state.activity.clone(),
        runewatt.clone(),
    );
    background.push(updates.spawn());
    state = state.with_extension(Arc::new(self_update::UpdatesExt(updates.clone())));
    let health = health::Health::new(
        opts.config_dir.clone(),
        runewatt.clone(),
        settings.clone(),
        backups.clone(),
        updates.clone(),
        plugins.clone(),
        mqtt.clone(),
    );
    state = state.with_extension(Arc::new(health::HealthExt(health.clone())));
    state = state.with_extension(Arc::new(radios::RadiosExt { zigbee: zigbee.clone(), zwave: zwave.clone() }));
    state = state.with_extension(Arc::new(helpers::HelpersExt(helpers.clone())));
    state = state.with_extension(Arc::new(statistics::StatisticsExt(statistics.clone())));
    // `render_template` and `/api/template`.
    state = state.with_extension(Arc::new(templates::TemplatesExt(runewatt.clone())));
    state = state.with_extension(Arc::new(energy::EnergyExt(energy.clone())));
    // Each account's own app settings (What's new, ...), as Home Assistant keeps them.
    state = state.with_extension(Arc::new(user_data::UserDataExt(user_data::UserData::load(Some(&opts.config_dir)))));
    // One photo per area, shown on its cards (`runewatt/areas/*photo`).
    state = state.with_extension(Arc::new(area_photos::AreaPhotosExt(area_photos::AreaPhotos::new(
        runewatt.clone(),
        Some(&opts.config_dir),
    ))));
    state = state.with_extension(Arc::new(registry_ws::RegistryExt {
        runewatt: runewatt.clone(),
        router: router.clone(),
        helpers: helpers.clone(),
    }));
    extra_routes.extend(backups::routes(backups.clone()));
    // Places and street maps for the location picker, from OpenStreetMap (`runewatt/geo/*`).
    let geo = {
        let settings = settings.clone();
        geo::Geo::new(
            geo::GeoOptions { tile_dir: Some(geo::tiles::cache_dir(&opts.config_dir)), ..Default::default() },
            Arc::new(move || settings.online_maps()),
        )
    };
    extra_routes.extend(geo::routes(geo.clone()));
    state = state.with_extension(Arc::new(geo::GeoExt(geo)));
    // The land around the home, for the sky theme's hills (`runewatt/geo/skyline`).
    let skyline = {
        let (settings, config) = (settings.clone(), runewatt.config.clone());
        geo::horizon::Horizon::new(
            geo::horizon::SOURCE.into(),
            Arc::new(move || settings.online_maps()),
            Arc::new(move || {
                let c = config.read();
                Some((c.latitude, c.longitude))
            }),
            Some(opts.config_dir.join("skyline.json")),
            geo::client(),
        )
    };
    state = state.with_extension(Arc::new(geo::horizon::SkylineExt(skyline)));
    // E-ink frames: TRMNL's device protocol and picture links (`runewatt/eink/*`).
    let frames = eink::Frames::load(Some(&opts.config_dir), Some(runewatt.clone()));
    extra_routes.extend(eink::routes(frames.clone()));
    background.push(tokio::spawn(eink::push_to_tags(frames.clone())));
    state = state.with_extension(Arc::new(eink::FramesExt(frames.clone())));
    extra_routes.extend(radio_ui::routes(zigbee.clone(), zwave.clone()));
    extra_routes.extend(code_cards::frame_routes());
    extra_routes.extend(plugins::ui::routes());
    if let Some(p) = &plugins {
        state =
            state.with_extension(Arc::new(plugins::ui::UiExt(plugins::ui::PluginUi::new(p.clone(), runewatt.clone()))));
    }
    state = state.with_extension(Arc::new(settings::SettingsExt {
        settings: settings.clone(),
        auth: auth.clone(),
        runewatt: runewatt.clone(),
        plugins: plugins.clone(),
        bridge: Some(bridge.clone()),
    }));
    state = state.with_extension(performance::Performance::start());
    // The server's own log, kept in memory (main.rs fills it), for Settings › Logs.
    state = state.with_extension(Arc::new(server_log::LogsExt(server_log::global())));
    extra_routes.extend(server_log::routes(server_log::global()));
    state = state.with_extension(Arc::new(icons::IconsExt::new(&opts.config_dir)));
    // Dashboards, dashboard themes and theme packs (`runewatt/dashboards/*`).
    let dash = dashboards::DashboardSystem::load(&opts.config_dir, plugins.clone());
    dash.set_runewatt(runewatt.clone());
    dash.set_auth(auth.clone());
    auth.set_share_resolver(dash.clone());
    // Picture sources (`runewatt/pictures/sources/*`): albums, server folders and image
    // addresses that slideshow cards and e-ink frames show.
    let picture_sources = {
        let settings = settings.clone();
        picture_sources::PictureSources::load(Some(&opts.config_dir), Box::new(move || settings.picture_folders()))
    };
    picture_sources.set_dashboards(dash.clone());
    picture_sources.set_frames(frames);
    extra_routes.extend(picture_sources::routes(picture_sources.clone()));
    background.push(tokio::spawn(picture_sources.clone().run()));
    state = state.with_extension(Arc::new(picture_sources::PictureSourcesExt(picture_sources)));
    state = state.with_extension(Arc::new(dashboards::DashboardsExt(dash)));
    // Code cards (`runewatt/code_cards/*`, docs/code-cards.md). Off at startup, whatever turned
    // them off, no card token from before still works.
    if !settings.effective().code_cards {
        code_cards::revoke(&auth, None);
    }
    state = state.with_extension(Arc::new(code_cards::CodeCardsExt {
        cards: code_cards::CodeCards::load(Some(&opts.config_dir)),
        auth: auth.clone(),
        settings: settings.clone(),
    }));
    let api_opts = ApiOptions {
        cors_origins: opts.cors_origins.clone(),
        web_dir: opts.web_dir.clone(),
        ws_heartbeat: opts.http.ws_heartbeat,
        ..Default::default()
    };
    let app = runewatt_api::router_with(state, &api_opts, extra_routes);

    let listener = tokio::net::TcpListener::bind(opts.bind).await.with_context(|| format!("binding {}", opts.bind))?;
    let local_addr = listener.local_addr()?;
    pipelines.serving_at(local_addr);
    if let Some(p) = &plugins {
        p.bridge.media_relay.serving_at(local_addr);
    }
    // Devices reach the broker at the same address as the web app. A port in use (a broker of
    // your own) leaves it to plugins.
    let mut mqtt_addr = None;
    if opts.mqtt.enabled {
        let at = SocketAddr::new(opts.bind.ip(), opts.mqtt.port);
        match tokio::net::TcpListener::bind(at).await {
            Ok(l) => {
                mqtt_addr = l.local_addr().ok();
                if let Some(a) = mqtt_addr {
                    health.set_mqtt_addr(a);
                    let login = plugins::discovery::Login {
                        port: a.port(),
                        username: opts.mqtt.username.clone(),
                        password: opts.mqtt.password.clone(),
                    };
                    let _ = broker_login.0.set(login);
                }
                tracing::info!(address = %at, "MQTT broker listening");
                background.push(tokio::spawn(mqtt.clone().serve(l)));
            }
            Err(e) => tracing::warn!(
                "the MQTT broker can't listen on {at}: {e}. Devices can't reach it; plugins still can. Is another broker using the port? Change it in Settings › Local network"
            ),
        }
    }
    background.push(zigbee.spawn(mqtt_addr));
    background.push(zwave.spawn(mqtt_addr));
    let (tx, rx) = oneshot::channel::<()>();
    let mut http = opts.http.clone();
    if http.shared.0.is_none() {
        // Everyone a trusted proxy lets in connects from its address.
        let config = runewatt.config.clone();
        http.shared = runewatt_api::serve::SharedAddresses(Some(Arc::new(move |ip| {
            runewatt_api::proxy::trusted(&config.read()).iter().any(|n| n.contains(ip))
        })));
    }
    let join = tokio::spawn(async move {
        runewatt_api::serve::serve(listener, app, http, async {
            let _ = rx.await;
        })
        .await;
    });

    runewatt.set_run_state("RUNNING");
    runewatt.bus.fire(event_types::HOMEASSISTANT_START, serde_json::json!({}), Default::default());
    runewatt.bus.fire(event_types::HOMEASSISTANT_STARTED, serde_json::json!({}), Default::default());
    tracing::info!(addr = %local_addr, "Runewatt is running");

    Ok(Server {
        runewatt,
        config_dir: opts.config_dir.clone(),
        auth,
        local_addr,
        initial_token,
        plugins,
        recorder,
        automations,
        scripts,
        scenes,
        router,
        cameras,
        bridge,
        backups,
        statistics,
        satellites,
        mqtt,
        mqtt_addr,
        zigbee,
        zwave,
        updates,
        health,
        settings,
        shutdown: Some(tx),
        join,
        background,
        _lock: lock,
    })
}

impl Server {
    /// Routes entity services to their owners (for built-in integrations and tests).
    pub fn entity_router(&self) -> &Arc<EntityServiceRouter> {
        &self.router
    }

    /// Graceful shutdown: stop accepting, drain connections, stop background tasks.
    pub async fn shutdown(mut self) -> Result<()> {
        self.runewatt.set_run_state("STOPPING");
        self.runewatt.bus.fire(event_types::HOMEASSISTANT_STOP, serde_json::json!({}), Default::default());
        // Save last states before plugins stop (which marks their entities unavailable).
        restore::save(&self.runewatt, &self.config_dir);
        self.bridge.stop();
        // Zigbee2MQTT saves its state as it stops.
        tokio::join!(self.zigbee.shutdown(), self.zwave.shutdown());
        if let Some(p) = &self.plugins {
            // Lets plugins run `shutdown` (and persist their state) before we exit.
            p.shutdown().await;
        }
        // A backup being made finishes first: cut short, it would leave nothing.
        self.backups.stop(backups::SHUTDOWN_WAIT).await;
        for b in &self.background {
            b.abort();
        }
        self.mqtt.close();
        // History is written in batches; wait for the last one, then close the databases, so
        // the files are released even while something (a lingering connection, an automation
        // task) still holds the recorder.
        let rec = self.recorder.clone();
        let _ = tokio::task::spawn_blocking(move || rec.close(std::time::Duration::from_secs(5))).await;
        if let Some(log) = self.automations.run_log().cloned() {
            let _ = tokio::task::spawn_blocking(move || log.close(std::time::Duration::from_secs(5))).await;
        }
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        // WebSocket connections are long-lived; don't wait forever for them.
        match tokio::time::timeout(std::time::Duration::from_secs(5), &mut self.join).await {
            Ok(r) => r?,
            Err(_) => {
                tracing::warn!("timed out waiting for connections to close");
                self.join.abort();
            }
        }
        // Registry writes are debounced; persist whatever is pending and end the save threads
        // (they'd outlive this server in a process that starts another, as tests do).
        self.runewatt.registries.close();
        self.runewatt.set_run_state("NOT_RUNNING");
        Ok(())
    }
}

/// Put this start in the audit trail, as `updated` (with the version before) when the last
/// start the log remembers ran a different version.
/// The version the newest `started` or `updated` entry names, from system entries newest first.
fn last_start_version<'a>(details: impl IntoIterator<Item = &'a serde_json::Value>) -> Option<String> {
    details
        .into_iter()
        .filter(|d| matches!(d["event"].as_str(), Some("started" | "updated")))
        .find_map(|d| d["detail"]["version"].as_str().map(str::to_owned))
}

fn record_start(activity: &runewatt_api::activity::ActivityLog, store: &dyn runewatt_api::activity::ActivityStore) {
    use runewatt_api::activity::{Filter, Via};
    let version = env!("CARGO_PKG_VERSION");
    // The last start, not the last system entry: a plugin that updated itself since names its
    // own version.
    let last = Filter { via: Some(Via::System), audit: true, limit: 50, ..Filter::default() };
    let previous = last_start_version(store.older(None, None, &last, 50).iter().map(|r| &r.detail));
    match previous {
        Some(previous) if previous != version => {
            activity.system("updated", serde_json::json!({"version": version, "previous": previous}));
        }
        _ => activity.system("started", serde_json::json!({"version": version})),
    }
}

/// A signed-in principal holding `scopes` (an admin user when they include `admin`), for tests.
#[cfg(test)]
pub(crate) fn test_principal(scopes: &[&str]) -> runewatt_api::auth::Principal {
    use runewatt_api::auth::{Principal, TokenKind, User};
    Principal {
        user: User {
            id: "u".into(),
            name: "Owner".into(),
            is_owner: true,
            is_admin: scopes.contains(&"admin"),
            system_generated: false,
            is_active: true,
        },
        token_id: "t".into(),
        token_name: "t".into(),
        kind: TokenKind::User,
        scopes: Arc::new(runewatt_api::scope::ScopeSet::parse_all(scopes).unwrap()),
        expires_at: None,
        via: runewatt_api::activity::Via::Rest,
    }
}

#[cfg(test)]
mod start_tests {
    use serde_json::json;

    /// A plugin that updated itself after the last start names its own version: the server's
    /// previous version is still the one its last start recorded.
    #[test]
    fn the_last_start_sets_the_previous_version_not_a_plugin_update() {
        let newest_first = [
            json!({"event": "plugin_updated", "detail": {"plugin": "runewatt.awair", "version": "0.1.2", "previous": "0.1.1"}}),
            json!({"event": "updated", "detail": {"version": "0.8.10", "previous": "0.8.9"}}),
            json!({"event": "started", "detail": {"version": "0.8.9"}}),
        ];
        assert_eq!(super::last_start_version(&newest_first).as_deref(), Some("0.8.10"));
        assert_eq!(super::last_start_version(&newest_first[..1]), None);
    }
}
