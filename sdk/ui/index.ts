/** Host-owned declarative UI client types and bounded job helpers. Never supplied by plugin packages. */
export interface UiEntity { entity_id: string; state: string; attributes: Record<string, unknown> }
export interface PluginUi {
  readonly context: { pluginId: string; pageId: string; entityId: string | null; placement: 'page' | 'entity' | 'card'; demo: boolean }
  call<T = Record<string, unknown>>(service: string, data?: Record<string, unknown>): Promise<T>
  entities(): Promise<UiEntity[]>
  /** Open this page full size: for this entity, or for another of the plugin's entities that has the page. */
  openPage(entityId?: string): Promise<void>
}

function bounded<T>(work: () => Promise<T>, signal: AbortSignal, milliseconds: number): Promise<T> {
  signal.throwIfAborted()
  return new Promise<T>((resolve, reject) => {
    const cleanup = () => { clearTimeout(timer); signal.removeEventListener('abort', abort) }
    const abort = () => { cleanup(); reject(signal.reason ?? new Error('Cancelled')) }
    const timer = setTimeout(() => { cleanup(); reject(new Error('The device is taking too long; refresh before retrying')) }, milliseconds)
    signal.addEventListener('abort', abort, {once:true})
    Promise.resolve().then(() => { signal.throwIfAborted(); return work() }).then(value => { cleanup(); resolve(value) }, error => { cleanup(); reject(error) })
  })
}

/** Generic cursor/chunk job reader for plugins using short service calls for background work. */
export async function readJob<T>(poll: (offset: number) => Promise<{status: string; bytes?: string; next?: number; total?: number; error?: string}>, signal: AbortSignal, timeout = 180_000): Promise<T> {
  const deadline = Date.now() + timeout
  let offset = 0
  let total: number | undefined
  let buffer: Uint8Array | undefined
  while (Date.now() < deadline) {
    signal.throwIfAborted()
    const r = await bounded(() => poll(offset), signal, Math.max(1, deadline - Date.now()))
    signal.throwIfAborted()
    if (r.status === 'error') throw new Error(r.error || 'The device rejected this request')
    if (r.status === 'working') { await new Promise(resolve => setTimeout(resolve, 350)); continue }
    if (r.status !== 'done' || typeof r.bytes !== 'string' || !r.bytes || r.bytes.length > 32768 || !Number.isSafeInteger(r.next) || !Number.isSafeInteger(r.total) || r.next! <= offset || r.next! > r.total! || r.total! > 3 * 1024 * 1024 || (total !== undefined && total !== r.total)) throw new Error('Invalid job response')
    total = r.total
    const bytes = Uint8Array.from(atob(r.bytes), c => c.charCodeAt(0))
    if (bytes.length !== r.next! - offset) throw new Error('Incomplete job response')
    buffer ??= new Uint8Array(total!)
    buffer.set(bytes, offset); offset = r.next!
    if (offset === r.total) {
      return JSON.parse(new TextDecoder('utf-8', {fatal:true}).decode(buffer)) as T
    }
  }
  throw new Error('The device is taking too long; refresh before retrying')
}
