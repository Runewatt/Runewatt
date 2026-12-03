// Release smoke test against the actual packaged server, using the same API as Browse.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const manifest = JSON.parse(readFileSync(new URL('../plugins/release-plugins.json', import.meta.url)));
const expected = [...manifest.integrations.map(n => `../plugins/${n}/pkg/runewatt-plugin.json`),
  ...manifest.themes.map(n => `../plugins/themes/${n}/pkg/runewatt-plugin.json`)]
  .map(p => JSON.parse(readFileSync(new URL(p, import.meta.url))).id).sort();
const ws = new WebSocket(process.env.RUNEWATT_TEST_WS ?? 'ws://127.0.0.1:9288/api/websocket');
const timeout = setTimeout(() => { console.error('Plugin catalog smoke test timed out'); process.exit(1); }, 60000);
let id = 0;
const waiting = new Map();
const authenticated = new Promise((resolve, reject) => {
  ws.addEventListener('error', reject);
  ws.addEventListener('message', e => {
    const m = JSON.parse(e.data);
    if (m.type === 'auth_required') ws.send(JSON.stringify({type:'auth',access_token:process.env.RUNEWATT_TEST_TOKEN}));
    else if (m.type === 'auth_ok') resolve();
    else if (m.type === 'auth_invalid') reject(new Error('Authentication failed'));
    else if (waiting.has(m.id)) {
      const {resolve,reject} = waiting.get(m.id); waiting.delete(m.id);
      m.success ? resolve(m.result) : reject(new Error(JSON.stringify(m.error)));
    }
  });
});
const cmd = (type, fields = {}) => new Promise((resolve,reject) => {
  const n = ++id; waiting.set(n,{resolve,reject}); ws.send(JSON.stringify({id:n,type,...fields}));
});
try {
  await authenticated;
  const found = await cmd('runewatt/plugins/search', {query:''});
  assert.deepEqual(found.map(p => p.id).sort(), expected, 'Release catalog must contain exactly the approved packages');
  assert.ok(found.every(p => p.provenance.signed), 'Every bundled package must verify');
  const theme = found.find(p => p.id.endsWith('.theme_linen'));
  assert.ok(theme);
  const installed = await cmd('runewatt/plugins/install', {ref:theme.ref,grants:[]});
  assert.equal(installed.plugin_id,theme.id);
  await cmd('runewatt/plugins/uninstall', {plugin_id:theme.id});
  console.log(`${found.length} bundled packages discovered and verified; theme installed and removed through Browse API.`);
} finally { clearTimeout(timeout); ws.close(); }
