import fs from 'node:fs'
import { validateDashboardTheme, validateDashboard } from './bundle.mjs'
const out = {}
const tc = JSON.parse(fs.readFileSync('theme_cases.json','utf8'))
for (const [k,v] of Object.entries(tc)) { const r = validateDashboardTheme(v); out[k] = r.ok ? 'ACCEPT' : 'REJECT ' + r.errors[0] }
const raw = JSON.parse(fs.readFileSync('theme_raw.json','utf8'))
for (const [k,v] of Object.entries(raw)) { const r = validateDashboardTheme(JSON.parse(v)); out[k] = r.ok ? 'ACCEPT' : 'REJECT ' + r.errors[0] }
const dc = JSON.parse(fs.readFileSync('dash_cases.json','utf8'))
for (const [k,v] of Object.entries(dc)) { const r = validateDashboard(v); out[k] = r.ok ? 'ACCEPT' : 'REJECT ' + r.errors[0] }
fs.writeFileSync('ts_results.json', JSON.stringify(out, null, 1))
