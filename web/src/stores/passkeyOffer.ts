// After a password sign-in, offer once on each device to save a passkey for next time: one tap
// instead of finding Settings › Accounts. Only where passkeys work (https at a name), and only
// when the account has none for this address yet.
import { useAccounts } from './accounts'
import { useToasts } from './toasts'
import { deviceName, passkeyProblem } from '@/ha/passkeys'
import { loadJSON, saveJSON } from '@/utils/storage'

const OFFERED = 'runewatt.passkeyOffered'

/** Offer a passkey if this device hasn't been offered one. Answers whether it offered. */
export async function offerPasskey(host = typeof location !== 'undefined' ? location.hostname : ''): Promise<boolean> {
  if (passkeyProblem() !== null || loadJSON<boolean>(OFFERED, false)) return false
  const accounts = useAccounts()
  await accounts.refreshPasskeys()
  if (!accounts.passkeysOn || accounts.passkeys.some((p) => p.rp_id === host)) return false
  saveJSON(OFFERED, true)
  const toasts = useToasts()
  const save = async () => {
    const why = await accounts.addPasskey(deviceName())
    if (why === null) toasts.push('Passkey saved. Next time, sign in with it from the username field.', 'success')
    else if (why) toasts.push(why, 'error')
  }
  toasts.push('Sign in faster next time with a passkey: your fingerprint, face or screen lock.', 'info', { label: 'Save a passkey', run: () => void save() }, 20_000)
  return true
}
