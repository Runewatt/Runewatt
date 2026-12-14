import { expect, it } from 'vitest'
import { qrMatrix, qrPath } from './qr'

// The encoder was checked by decoding one code of every version (1 to 40, levels L and M) with
// a separate QR reader; these tests keep its shape from drifting.

const finder = (m: boolean[][], x: number, y: number) =>
  [0, 1, 2, 3, 4, 5, 6].every(dy => [0, 1, 2, 3, 4, 5, 6].every(dx => {
    const d = Math.max(Math.abs(dx - 3), Math.abs(dy - 3))
    return m[y + dy]![x + dx] === (d !== 2)
  }))

it('picks the smallest version that holds the text', () => {
  expect(qrMatrix('https://microsoft.com/devicelogin')!.length).toBe(29) // version 3 at level M
  expect(qrMatrix('x'.repeat(14))!.length).toBe(21)
  expect(qrMatrix('x'.repeat(15))!.length).toBe(25)
  expect(qrMatrix('x'.repeat(17), 'L')!.length).toBe(21)
  expect(qrMatrix('x'.repeat(2331))!.length).toBe(177)
  expect(qrMatrix('x'.repeat(2332))).toBeNull()
})

it('draws the finder, timing and dark modules', () => {
  const m = qrMatrix('https://plex.tv/link')!
  const n = m.length
  expect(finder(m, 0, 0) && finder(m, n - 7, 0) && finder(m, 0, n - 7)).toBe(true)
  for (let i = 8; i < n - 8; i++) { expect(m[6]![i]).toBe(i % 2 === 0); expect(m[i]![6]).toBe(i % 2 === 0) }
  expect(m[n - 8]![8]).toBe(true)
  // The two copies of the format bits agree.
  const first = [0, 1, 2, 3, 4, 5, 7, 8].map(y => m[y]![8])
  const second = [0, 1, 2, 3, 4, 5, 6, 7].map(i => m[8]![n - 1 - i])
  expect(first).toEqual(second)
})

it('is the same for the same text and differs for another', () => {
  expect(qrMatrix('ABCD-EFGH')).toEqual(qrMatrix('ABCD-EFGH'))
  expect(qrMatrix('ABCD-EFGH')).not.toEqual(qrMatrix('ABCD-EFGI'))
})

it('draws runs of dark modules as rectangles inside the margin', () => {
  expect(qrPath([[true, true, false], [false, false, true]], 4)).toBe('M4 4h2v1h-2zM6 5h1v1h-1z')
})
