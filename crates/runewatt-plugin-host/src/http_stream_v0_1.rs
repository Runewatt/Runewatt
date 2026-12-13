//! Optional bounded internet response streams, independent of the core WIT ABI.
use crate::host_call::HostCall;
use crate::runtime::PluginState;
use wasmtime::component::Resource;
pub struct Response(pub(crate) u64);
wasmtime::component::bindgen!({
    path: ["../../wit/http-stream/v0.1.0"],
    world: "runewatt:http-stream/imports",
    imports: { default: async },
    with: { "runewatt:http-stream/http-stream.response": Response },
});
pub(crate) use self::Imports as World;
use self::runewatt::http_stream::http_stream as w;
impl w::Host for PluginState {}
impl w::HostResponse for PluginState {
    async fn open(
        &mut self,
        url: String,
        headers: Vec<(String, String)>,
        timeout_ms: u32,
    ) -> Result<Resource<Response>, String> {
        let id = self
            .link
            .call(HostCall::HttpStreamOpen { url, headers, timeout_ms })
            .await
            .into_timer_id()
            .map_err(|e| e.to_string())?;
        match self.table.push(Response(id)) {
            Ok(resource) => Ok(resource),
            Err(_) => {
                let _ = self.link.call(HostCall::HttpStreamClose { id }).await;
                Err("HTTP response resource limit exceeded".into())
            }
        }
    }
    async fn head(&mut self, response: Resource<Response>) -> w::ResponseHead {
        let Ok(id) = self.table.get(&response).map(|r| r.0) else {
            return w::ResponseHead { status: 0, headers: vec![] };
        };
        match self.link.call(HostCall::HttpStreamHead { id }).await.into_http() {
            Ok(r) => w::ResponseHead { status: r.status, headers: r.headers },
            Err(_) => w::ResponseHead { status: 0, headers: vec![] },
        }
    }
    async fn read(
        &mut self,
        response: Resource<Response>,
        max_bytes: u32,
        timeout_ms: u32,
    ) -> Result<Option<Vec<u8>>, String> {
        let id = self.table.get(&response).map_err(|_| "HTTP response is closed")?.0;
        self.link
            .call(HostCall::HttpStreamRead { id, max_bytes, timeout_ms })
            .await
            .into_maybe_bytes()
            .map_err(|e| e.to_string())
    }
    async fn drop(&mut self, response: Resource<Response>) -> wasmtime::Result<()> {
        let id = self.table.delete(response)?.0;
        let _ = self.link.call(HostCall::HttpStreamClose { id }).await;
        Ok(())
    }
}
