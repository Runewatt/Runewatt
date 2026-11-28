import { describe, expect, it } from 'vitest'
import { fieldList, inputFor, runData, scriptPathLabel, selectOptions, startingValues, steps, toCards } from './model'
import type { ScriptDoc } from './types'

const dim: ScriptDoc = {
  alias: 'Dim',
  fields: {
    level: { name: 'Brightness', required: true, default: 80, selector: { number: { min: 1, max: 255 } } },
    room: { selector: { select: { options: ['kitchen', { value: 'den', label: 'The den' }] } } },
    extra: { selector: { object: {} } },
    quiet: { selector: { boolean: {} } },
  },
  sequence: { delay: 1 },
}

describe('scripts in the web app', () => {
  it('takes a single step as a list of one', () => {
    expect(steps(dim)).toEqual([{ delay: 1 }])
    expect(steps({})).toEqual([])
  })

  it('moves problem paths between the script and the step cards', () => {
    const p = toCards([
      { path: '/sequence/1/delay', message: 'x', severity: 'error' },
      { path: '/sequence', message: 'y', severity: 'error' },
      { path: '/sequences_other', message: 'z', severity: 'error' },
    ])
    expect(p.map((x) => x.path)).toEqual(['/actions/1/delay', '/actions', '/sequences_other'])
    expect(scriptPathLabel('')).toBe('The script')
    expect(scriptPathLabel('/sequence')).toBe('Steps')
    expect(scriptPathLabel('/sequence/0')).toMatch(/^Step 1/)
  })

  it('makes a form from the fields and turns it into call data', () => {
    expect(fieldList(dim).map((f) => [f.key, f.label])).toEqual([
      ['level', 'Brightness'],
      ['room', 'room'],
      ['extra', 'extra'],
      ['quiet', 'quiet'],
    ])
    expect(fieldList(dim).map((f) => inputFor(f.field))).toEqual(['number', 'select', 'json', 'boolean'])
    expect(selectOptions(dim.fields!.room!)).toEqual([
      { value: 'kitchen', label: 'kitchen' },
      { value: 'den', label: 'The den' },
    ])
    expect(startingValues(dim)).toEqual({ level: 80 })
    expect(runData(dim, { level: '40', room: '', extra: '{"a": 1}', quiet: true })).toEqual({ level: 40, extra: { a: 1 }, quiet: true })
    expect(() => runData(dim, { level: ' ' })).toThrow('Brightness is needed.')
    expect(() => runData(dim, { level: 1, extra: '{' })).toThrow("extra isn't valid JSON.")
  })
})
