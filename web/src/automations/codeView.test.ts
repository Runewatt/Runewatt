import { describe, expect, it } from 'vitest'
import { nextTick, ref } from 'vue'
import { fromJson, fromYaml, toYaml, useCodeView } from './codeView'

const automation = {
  alias: 'Porch at dusk',
  triggers: [{ trigger: 'sun', event: 'sunset', offset: '-00:15:00' }],
  conditions: [{ condition: 'state', entity_id: 'input_boolean.away', state: 'off' }],
  actions: [{ action: 'light.turn_on', target: { entity_id: ['light.porch'] }, data: { brightness: 120, transition: 2.5 } }],
  mode: 'single',
  description: 'Line one\nline two',
  extra: null,
  flag: true,
}

describe('YAML', () => {
  it('round-trips what the visual editor saves', () => {
    const text = toYaml(automation)
    expect(text).toContain('alias: Porch at dusk\n')
    const back = fromYaml(text)
    expect(back).toEqual({ value: automation })
  })

  it('quotes text that older readers would take for something else', () => {
    const doc = { state: 'on', at: '07:00:00', other: 'yes', n: '12' }
    const text = toYaml(doc)
    expect(text).toContain('state: "on"')
    expect(text).toContain('at: "07:00:00"')
    expect(text).toContain('"n": "12"')
    expect(fromYaml(text)).toEqual({ value: doc })
  })

  it('reads typed YAML the way it reads JSON', () => {
    const src = 'alias: Lamp\nactions:\n  - action: light.toggle\n    target:\n      entity_id: light.lamp\n'
    expect(fromYaml(src)).toEqual(fromJson(JSON.stringify({ alias: 'Lamp', actions: [{ action: 'light.toggle', target: { entity_id: 'light.lamp' } }] })))
  })

  it('says where a mistake is', () => {
    const r = fromYaml('alias: Lamp\nactions: [1,\n')
    expect('error' in r && r.error.line).toBe(3)
    const dup = fromYaml('alias: a\nalias: b\n')
    expect(dup).toEqual({ error: { message: 'Map keys must be unique', line: 2, col: 1 } })
    const tabs = fromYaml('a:\n\tb: 1\n')
    expect('error' in tabs && tabs.error.line).toBe(2)
  })

  it('refuses tags it does not know and what JSON cannot hold', () => {
    const tag = fromYaml('a: !secret wifi\n')
    expect('error' in tag && tag.error).toMatchObject({ line: 1, col: 4 })
    expect('error' in fromYaml('a: .inf\n')).toBe(true)
    expect('error' in fromYaml('a: !!binary aGk=\n')).toBe(true)
  })

  it('wants a mapping', () => {
    expect(fromYaml('- 1\n- 2\n')).toMatchObject({ error: { line: 1, col: 1 } })
    expect('error' in fromYaml('')).toBe(true)
    expect('error' in fromYaml('just text')).toBe(true)
    expect('error' in fromJson('[1]')).toBe(true)
  })

  it('keeps anchors bounded', () => {
    const bomb = ['a: &a [x, x, x, x, x, x, x, x, x, x]']
    for (let i = 1; i < 10; i++) bomb.push(`${String.fromCharCode(97 + i)}: &${String.fromCharCode(97 + i)} [${Array(10).fill('*' + String.fromCharCode(96 + i)).join(', ')}]`)
    expect('error' in fromYaml(bomb.join('\n'))).toBe(true)
  })
})

describe('code view', () => {
  it('edits the document as it parses and refuses to leave while it does not', async () => {
    const doc = ref<Record<string, unknown>>({ alias: 'A', id: 'keep' })
    const refused: string[] = []
    const { view, text, error, show, edit } = useCodeView(
      doc,
      (p) => ({ ...p, id: 'keep' }),
      (why) => refused.push(why),
    )
    expect(show('yaml')).toBe(true)
    expect(text.value).toBe('alias: A\nid: keep\n')

    edit('alias: B\n')
    expect(doc.value).toEqual({ alias: 'B', id: 'keep' })
    // What was typed stays as typed.
    await nextTick()
    expect(text.value).toBe('alias: B\n')

    edit('alias: [B\n')
    expect(error.value?.line).toBe(2)
    expect(doc.value).toEqual({ alias: 'B', id: 'keep' })
    expect(show('visual')).toBe(false)
    expect(show('text')).toBe(false)
    expect(view.value).toBe('yaml')
    expect(refused[0]).toContain('YAML')

    edit('alias: C\n')
    expect(show('text')).toBe(true)
    expect(JSON.parse(text.value)).toEqual({ alias: 'C', id: 'keep' })
    edit('{"alias": "D"')
    expect(show('visual')).toBe(false)
    expect(refused.at(-1)).toContain('JSON')

    // A document loaded from elsewhere replaces the text and the mistake.
    doc.value = { alias: 'Loaded' }
    await nextTick()
    expect(error.value).toBeNull()
    expect(JSON.parse(text.value)).toEqual({ alias: 'Loaded' })
    expect(show('visual')).toBe(true)
  })
})
