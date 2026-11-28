import { defineStore } from 'pinia'
import { ref } from 'vue'

export interface Toast {
  id: number
  message: string
  kind: 'info' | 'success' | 'error'
  action?: { label: string; run: () => void }
}

let seq = 1

export const useToasts = defineStore('toasts', () => {
  const items = ref<Toast[]>([])

  function dismiss(id: number) {
    items.value = items.value.filter((t) => t.id !== id)
  }

  function push(message: string, kind: Toast['kind'] = 'info', action?: Toast['action'], ms = kind === 'error' ? 6500 : 3200) {
    const id = seq++
    items.value = [...items.value.slice(-3), { id, message, kind, action }]
    setTimeout(() => dismiss(id), ms)
    return id
  }

  return { items, push, dismiss }
})
