// The colors a label can have: CSS color names, so a label's `color` paints as it is.

import type { Key } from '@/i18n'

export const LABEL_COLORS: readonly { value: string; label: Key }[] = [
  { value: 'red', label: 'lb.c.red' },
  { value: 'orange', label: 'lb.c.orange' },
  { value: 'gold', label: 'lb.c.yellow' },
  { value: 'green', label: 'lb.c.green' },
  { value: 'teal', label: 'lb.c.teal' },
  { value: 'royalblue', label: 'lb.c.blue' },
  { value: 'purple', label: 'lb.c.purple' },
  { value: 'hotpink', label: 'lb.c.pink' },
  { value: 'gray', label: 'lb.c.gray' },
]
