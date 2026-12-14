import { describe, expect, it } from 'vitest'
import { isPlainText, splitTitle } from './text'

describe('theme text', () => {
  it('takes one bounded line of plain text', () => {
    expect(isPlainText('hana home', 24)).toBe(true)
    expect(isPlainText('\u304a\u304b\u3048\u308a\u306a\u3055\u3044', 7)).toBe(true)
    for (const bad of ['', ' padded', 'padded ', 'two\nlines', 'tab\there', '\u202eAdmin', 'a\u2066b', 'a\u2028b', '\ufeffx', 'x'.repeat(25), 7, null])
      expect(isPlainText(bad, 24), JSON.stringify(bad)).toBe(false)
  })

  it('splits a headline around the first place its mark occurs', () => {
    expect(splitTitle('Little spaces', 'spaces')).toEqual(['Little ', 'spaces', ''])
    expect(splitTitle('Afterhours after hours', 'hours')).toEqual(['After', 'hours', ' after hours'])
    // A mark the title doesn't hold, or none, marks nothing.
    expect(splitTitle('Kitchen', 'spaces')).toBeNull()
    expect(splitTitle('Kitchen', undefined)).toBeNull()
  })
})
