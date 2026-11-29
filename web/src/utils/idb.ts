// A tiny key-value store in IndexedDB, for what's too big for localStorage (the last-known state,
// src/utils/lastState.ts). Like storage.ts, it never breaks the app: without IndexedDB (private
// windows in some browsers, tests) reads give undefined and writes do nothing.
const DB_NAME = 'runewatt'
const STORE = 'kv'

let opening: Promise<IDBDatabase | null> | null = null

function db(): Promise<IDBDatabase | null> {
  opening ??= new Promise((resolve) => {
    try {
      if (typeof indexedDB === 'undefined') return resolve(null)
      const req = indexedDB.open(DB_NAME, 1)
      req.onupgradeneeded = () => req.result.createObjectStore(STORE)
      req.onsuccess = () => resolve(req.result)
      req.onerror = () => resolve(null)
      req.onblocked = () => resolve(null)
    } catch {
      resolve(null)
    }
  })
  return opening
}

/** Run one request in its own transaction; resolves with its result, or undefined if anything fails. */
async function run<T>(mode: IDBTransactionMode, make: (s: IDBObjectStore) => IDBRequest): Promise<T | undefined> {
  const d = await db()
  if (!d) return undefined
  return new Promise((resolve) => {
    try {
      const tx = d.transaction(STORE, mode)
      const req = make(tx.objectStore(STORE))
      tx.oncomplete = () => resolve(req.result as T)
      tx.onerror = () => resolve(undefined)
      tx.onabort = () => resolve(undefined)
    } catch {
      resolve(undefined)
    }
  })
}

export function idbGet<T>(key: string): Promise<T | undefined> {
  return run<T>('readonly', (s) => s.get(key))
}

export async function idbSet(key: string, value: unknown): Promise<void> {
  await run('readwrite', (s) => s.put(value, key))
}

export async function idbDelete(key: string): Promise<void> {
  await run('readwrite', (s) => s.delete(key))
}
