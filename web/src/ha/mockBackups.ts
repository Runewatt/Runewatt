// The demo house's backups (`runewatt/backups/*`): made in memory, never downloadable.

interface DemoBackup {
  name: string
  size: number
  created: string
  runewatt: string
  key_id: string
  history: boolean
}

const KEY_ID = '5e1f0a2b'
const pad = (n: number) => String(n).padStart(2, '0')
const fileName = (d: Date) =>
  `runewatt-${d.getUTCFullYear()}${pad(d.getUTCMonth() + 1)}${pad(d.getUTCDate())}-${pad(d.getUTCHours())}${pad(d.getUTCMinutes())}${pad(d.getUTCSeconds())}.rwbackup`

export class BackupsMock {
  private backups: DemoBackup[] = []
  private keyShown = false

  constructor() {
    const day = 24 * 3600 * 1000
    for (const back of [1, 2]) {
      const d = new Date(Date.now() - back * day)
      d.setUTCHours(3, 0, 0, 0)
      this.backups.push({ name: fileName(d), size: 184_320 + back * 2048, created: d.toISOString(), runewatt: 'demo', key_id: KEY_ID, history: false })
    }
  }

  handle(msg: Record<string, unknown>): unknown {
    switch (msg.type) {
      case 'runewatt/backups/list': {
        const next = new Date()
        next.setUTCHours(3, 0, 0, 0)
        if (next.getTime() <= Date.now()) next.setUTCDate(next.getUTCDate() + 1)
        return {
          folder: '/config/backups',
          backups: [...this.backups].sort((a, b) => b.name.localeCompare(a.name)),
          key: { saved: true, id: KEY_ID, shown: this.keyShown },
          next: next.toISOString(),
          due: false,
          last: null,
          offsite: { kind: 'off', place: null, problem: null, keep: 7, last: null },
        }
      }
      case 'runewatt/backups/create': {
        const d = new Date()
        const b = { name: fileName(d), size: 190_000, created: d.toISOString(), runewatt: 'demo', key_id: KEY_ID, history: msg.history === true }
        this.backups = [b, ...this.backups.filter((x) => x.name !== b.name)].slice(0, 7)
        return { name: b.name }
      }
      case 'runewatt/backups/delete':
        this.backups = this.backups.filter((b) => b.name !== msg.name)
        return {}
      case 'runewatt/backups/restore':
        throw Object.assign(new Error('The demo house can’t be restored: it lives in your browser. Your own Runewatt can.'), { code: 'not_allowed' })
      case 'runewatt/backups/key':
        if (this.keyShown) throw Object.assign(new Error('the backup key was already shown'), { code: 'not_allowed' })
        this.keyShown = true
        return { key: 'DEMO-KEYS-ARE-NOT-REAL-AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-GGGG-HHHH-IIII', id: KEY_ID }
      default:
        throw Object.assign(new Error(`Unknown command: ${String(msg.type)}`), { code: 'unknown_command' })
    }
  }
}
