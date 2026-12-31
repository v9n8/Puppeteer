// The desktop shows the pairing code grouped "482 917". The entry field is masked,
// so a space typed from that layout would go into the KDF unseen and burn an
// attempt. A grouped 6-digit code is sent without its space; anything else (a
// master password may hold spaces) is only trimmed, as before.
export function pairingSecret(raw: string): string {
  const v = raw.trim()
  return /^\d{3}\s+\d{3}$/.test(v) ? v.replace(/\s+/g, '') : v
}
