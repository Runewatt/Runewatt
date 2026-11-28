//! EXPERIMENTAL: `runewatt:lan@0.2.0-draft` (`wit/lan/experimental/v0.2.0-draft`), the async
//! LAN extension for `runewatt:plugin@0.3.0-draft` plugins. Linked only on the async engine.
//!
//! The interfaces that never wait (`keystore`, `wake`, `advertise`) and every type are
//! 0.1's, reused through `with:`. The async calls go through [`Shared::lan`], so no
//! `&mut PluginState` is held across an await.
//!
//! Waiting: the LAN session is one mutex per plugin, and its reads block. A read or accept
//! here is a loop of short bounded steps ([`STEP_MS`]) with the session released between
//! them, so a task waiting on a quiet device doesn't hold up the plugin's other LAN calls.
//! Connect, HTTP and discovery hold the session for their duration (the session does the
//! policy checks and the I/O in one call).

use crate::lan_v0_1::{LanConn, LanServer, runewatt::lan as l1, tls_from};
use crate::runtime::{PluginState, Shared};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wasmtime::component::{Accessor, HasSelf, Linker, Resource};

wasmtime::component::bindgen!({
    path: ["../../wit/lan/v0.1.0", "../../wit/lan/experimental/v0.2.0-draft"],
    world: "runewatt:lan/imports@0.2.0-draft",
    imports: { default: async },
    with: {
        "runewatt:lan/types@0.1.0": crate::lan_v0_1::runewatt::lan::types,
        "runewatt:lan/tls@0.1.0": crate::lan_v0_1::runewatt::lan::tls,
        "runewatt:lan/keystore@0.1.0": crate::lan_v0_1::runewatt::lan::keystore,
        "runewatt:lan/wake@0.1.0": crate::lan_v0_1::runewatt::lan::wake,
        "runewatt:lan/advertise@0.1.0": crate::lan_v0_1::runewatt::lan::advertise,
        "runewatt:lan/http-local@0.1.0": crate::lan_v0_1::runewatt::lan::http_local,
        "runewatt:lan/tcp@0.1.0": crate::lan_v0_1::runewatt::lan::tcp,
        "runewatt:lan/discovery@0.1.0": crate::lan_v0_1::runewatt::lan::discovery,
        "runewatt:lan/tcp@0.2.0-draft.connection": crate::lan_v0_1::LanConn,
        "runewatt:lan/listener@0.2.0-draft.server": crate::lan_v0_1::LanServer,
    },
});

use self::runewatt::lan0_2_0_draft as d;
use l1::types::Error;

/// The longest a read or accept holds the plugin's LAN session at a time.
const STEP_MS: u32 = 25;

type D = HasSelf<PluginState>;

/// Link the draft interfaces. The 0.1 ones they reuse are linked by `lan_v0_1`.
pub(crate) fn add_to_linker(linker: &mut Linker<PluginState>) -> wasmtime::Result<()> {
    runewatt::lan0_2_0_draft::http_local::add_to_linker::<PluginState, D>(linker, |s| s)?;
    runewatt::lan0_2_0_draft::tcp::add_to_linker::<PluginState, D>(linker, |s| s)?;
    runewatt::lan0_2_0_draft::listener::add_to_linker::<PluginState, D>(linker, |s| s)?;
    runewatt::lan0_2_0_draft::discovery::add_to_linker::<PluginState, D>(linker, |s| s)?;
    Ok(())
}

fn shared(acc: &Accessor<PluginState, D>) -> Arc<Shared> {
    acc.with(|mut a| a.get().shared.clone())
}

fn table_err(e: wasmtime::component::ResourceTableError) -> Error {
    Error::Internal(format!("resource table: {e}"))
}

fn conn_id(acc: &Accessor<PluginState, D>, c: &Resource<LanConn>) -> Result<u32, Error> {
    acc.with(|mut a| a.get().table.get(c).map(|c| c.0).map_err(table_err))
}

/// Repeat `step` (one bounded wait on the session) until it yields, an error, or `timeout_ms`.
async fn wait_steps<R: Send + 'static>(
    shared: &Shared,
    timeout_ms: u32,
    step: impl Fn(&mut runewatt_lan::LanSession, u32) -> runewatt_lan::LanResult<Option<R>> + Send + Sync + Clone + 'static,
) -> Result<Option<R>, Error> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
    loop {
        let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
        let slice = left.min(STEP_MS);
        let f = step.clone();
        if let Some(r) = shared.lan(move |s| f(s, slice)).await? {
            return Ok(Some(r));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        // Let other tasks' LAN calls in. Steps against a synchronous backend (simulators)
        // return at once, so this also keeps them from spinning.
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

// ------------------------------------------------------------------ http-local

impl d::http_local::Host for PluginState {}

impl d::http_local::HostWithStore<PluginState> for D {
    async fn fetch(
        acc: &Accessor<PluginState, Self>,
        r: l1::types::HttpRequest,
        options: l1::http_local::FetchOptions,
    ) -> Result<l1::types::HttpResponse, Error> {
        let req = runewatt_lan::HttpRequest {
            method: r.method,
            url: r.url,
            headers: r.headers,
            body: r.body,
            timeout_ms: r.timeout_ms,
        };
        let tls = tls_from(options.tls);
        let resp = shared(acc).lan(move |s| s.http_fetch(&req, &tls)).await?;
        Ok(l1::types::HttpResponse { status: resp.status, headers: resp.headers, body: resp.body })
    }
}

// ------------------------------------------------------------------ tcp

impl d::tcp::Host for PluginState {}

impl d::tcp::HostConnection for PluginState {
    async fn drop(&mut self, c: Resource<LanConn>) -> wasmtime::Result<()> {
        let h = self.table.delete(c)?.0;
        let _ = self
            .lan(move |s| {
                s.tcp_close(h);
                Ok(())
            })
            .await;
        Ok(())
    }
}

impl d::tcp::HostConnectionWithStore<PluginState> for D {
    async fn connect(
        acc: &Accessor<PluginState, Self>,
        host: String,
        port: u16,
        options: l1::tcp::ConnectOptions,
    ) -> Result<Resource<LanConn>, Error> {
        let tls = options.tls.map(tls_from);
        let timeout = options.connect_timeout_ms;
        let h = shared(acc).lan(move |s| s.tcp_connect(&host, port, tls.as_ref(), timeout)).await?;
        acc.with(|mut a| a.get().table.push(LanConn(h)).map_err(table_err))
    }

    async fn write(acc: &Accessor<PluginState, Self>, c: Resource<LanConn>, data: Vec<u8>) -> Result<(), Error> {
        let h = conn_id(acc, &c)?;
        Ok(shared(acc).lan(move |s| s.tcp_write(h, &data)).await?)
    }

    async fn read(
        acc: &Accessor<PluginState, Self>,
        c: Resource<LanConn>,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Vec<u8>, Error> {
        let h = conn_id(acc, &c)?;
        let got = wait_steps(&shared(acc), timeout_ms, move |s, slice| {
            let out = s.tcp_read(h, max, slice)?;
            Ok((!out.is_empty()).then_some(out))
        })
        .await?;
        Ok(got.unwrap_or_default())
    }

    async fn read_until(
        acc: &Accessor<PluginState, Self>,
        c: Resource<LanConn>,
        delimiter: Vec<u8>,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Vec<u8>, Error> {
        let h = conn_id(acc, &c)?;
        let delimiter: Arc<[u8]> = delimiter.into();
        wait_steps(&shared(acc), timeout_ms, move |s, slice| s.tcp_read_until_step(h, &delimiter, max, slice))
            .await?
            .ok_or_else(|| Error::Timeout(format!("delimiter not received within {timeout_ms} ms")))
    }
}

// ------------------------------------------------------------------ listener

impl d::listener::Host for PluginState {}

impl d::listener::HostServer for PluginState {
    async fn open(&mut self, name: String) -> Result<Resource<LanServer>, Error> {
        let h = self.lan(move |s| s.listen_open(&name)).await?;
        self.table.push(LanServer(h)).map_err(table_err)
    }

    async fn port(&mut self, l: Resource<LanServer>) -> u16 {
        let Ok(h) = self.table.get(&l).map(|l| l.0) else { return 0 };
        self.lan(move |s| Ok(s.listen_port(h))).await.unwrap_or(0)
    }

    async fn drop(&mut self, l: Resource<LanServer>) -> wasmtime::Result<()> {
        let h = self.table.delete(l)?.0;
        let _ = self
            .lan(move |s| {
                s.listen_close(h);
                Ok(())
            })
            .await;
        Ok(())
    }
}

impl d::listener::HostServerWithStore<PluginState> for D {
    async fn accept(
        acc: &Accessor<PluginState, Self>,
        l: Resource<LanServer>,
        timeout_ms: u32,
    ) -> Result<Option<d::listener::Inbound>, Error> {
        let h = acc.with(|mut a| a.get().table.get(&l).map(|l| l.0).map_err(table_err))?;
        let Some(got) = wait_steps(&shared(acc), timeout_ms, move |s, slice| s.listen_accept(h, slice)).await? else {
            return Ok(None);
        };
        let connection = acc.with(|mut a| a.get().table.push(LanConn(got.conn)).map_err(table_err))?;
        Ok(Some(d::listener::Inbound { connection, peer: got.peer }))
    }
}

// ------------------------------------------------------------------ discovery

impl d::discovery::Host for PluginState {}

impl d::discovery::HostWithStore<PluginState> for D {
    async fn browse_mdns(
        acc: &Accessor<PluginState, Self>,
        service_type: String,
        timeout_ms: u32,
    ) -> Result<Vec<l1::discovery::MdnsService>, Error> {
        let found = shared(acc).lan(move |s| s.browse_mdns(&service_type, timeout_ms)).await?;
        Ok(found
            .into_iter()
            .map(|m| l1::discovery::MdnsService {
                instance_name: m.instance_name,
                service_type: m.service_type,
                hostname: m.hostname,
                addresses: m.addresses,
                port: m.port,
                txt: m.txt,
            })
            .collect())
    }

    async fn search_ssdp(
        acc: &Accessor<PluginState, Self>,
        search_target: String,
        timeout_ms: u32,
    ) -> Result<Vec<l1::discovery::SsdpResponse>, Error> {
        let found = shared(acc).lan(move |s| s.search_ssdp(&search_target, timeout_ms)).await?;
        Ok(found
            .into_iter()
            .map(|r| l1::discovery::SsdpResponse {
                address: r.address,
                location: r.location,
                search_target: r.search_target,
                usn: r.usn,
                server: r.server,
                headers: r.headers,
            })
            .collect())
    }
}
