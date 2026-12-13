// Exercise the actual pinned server, including persistent fabric identity.
// No device commissioning or access to an existing fabric is performed.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createServer } from 'node:net'

const root = resolve(process.argv[2] ?? 'pack')
const app = join(root, 'app/node_modules/matter-server')
const manifest = JSON.parse(await readFile(join(app, 'package.json'), 'utf8'))
assert.equal(manifest.version, '1.6.1')
const data = await mkdtemp(join(tmpdir(), 'runewatt-matter-pack-'))
const listener = createServer()
await new Promise((ok, fail) => listener.once('error', fail).listen(0, '127.0.0.1', ok))
const port = listener.address().port
await new Promise(ok => listener.close(ok))
let child
let output = ''

async function stop() {
  if (!child || child.exitCode !== null) return
  const stopped = new Promise(ok => child.once('exit', ok))
  child.kill('SIGTERM')
  let timer
  await Promise.race([stopped, new Promise((_, fail) => {
    timer = setTimeout(() => { child.kill('SIGKILL'); fail(new Error('Matter Server did not stop cleanly')) }, 20_000)
  })]).finally(() => clearTimeout(timer))
  assert.equal(child.exitCode, 0, output)
}

async function start() {
  output = ''
  child = spawn(join(root, 'node/bin/node'), [
    join(app, 'dist/esm/MatterServer.js'), '--storage-path', data,
    '--listen-address', '127.0.0.1', '--port', String(port),
    '--default-fabric-label', 'Runewatt', '--disable-dashboard', '--disable-ota', '--dcl-offline',
  ], { cwd: data, env: { PATH: '/usr/bin:/bin', HOME: data, NO_COLOR: '1' }, stdio: ['ignore', 'pipe', 'pipe'] })
  child.stdout.on('data', chunk => { output = (output + chunk).slice(-32_768) })
  child.stderr.on('data', chunk => { output = (output + chunk).slice(-32_768) })
  let started = false
  for (let attempt = 0; attempt < 90; attempt++) {
    assert.equal(child.exitCode, null, output)
    try {
      const response = await fetch(`http://127.0.0.1:${port}/health`, { signal: AbortSignal.timeout(1000) })
      if (response.ok) { await response.json(); started = true; break }
    } catch { /* startup continues */ }
    await new Promise(ok => setTimeout(ok, 1000))
  }
  assert.ok(started, `Matter health endpoint did not become ready: ${output}`)
  return await new Promise((ok, fail) => {
    const ws = new WebSocket(`ws://127.0.0.1:${port}/ws`)
    let info
    const timer = setTimeout(() => { ws.close(); fail(new Error('Matter WebSocket timed out')) }, 10_000)
    const finish = (error, value) => { clearTimeout(timer); ws.close(); error ? fail(error) : ok(value) }
    ws.onerror = () => finish(new Error('Matter WebSocket failed'))
    ws.onmessage = ({ data: message }) => {
      try {
        const value = JSON.parse(message)
        if (!info) {
          assert.ok(Number.isInteger(value.schema_version) && value.schema_version >= 9)
          assert.ok(value.min_supported_schema_version <= 11, 'Runewatt client schema is too old')
          assert.ok(value.fabric_id != null && value.compressed_fabric_id != null)
          info = value
          ws.send(JSON.stringify({ message_id: 'pack-smoke', command: 'start_listening' }))
        } else if (value.message_id === 'pack-smoke') {
          assert.deepEqual(value.result, [], 'A new test fabric must have no commissioned devices')
          finish(null, info)
        }
      } catch (error) { finish(error) }
    }
  })
}

try {
  const first = await start()
  await stop()
  const second = await start()
  assert.equal(second.fabric_id, first.fabric_id)
  assert.equal(second.compressed_fabric_id, first.compressed_fabric_id)
  await stop()
  console.log(`Matter Server ${manifest.version}: health, client schema, empty inventory, clean stop and persistent fabric verified.`)
} finally {
  if (child?.exitCode === null) { child.kill('SIGKILL'); await new Promise(ok => child.once('exit', ok)) }
  await rm(data, { recursive: true, force: true })
}
