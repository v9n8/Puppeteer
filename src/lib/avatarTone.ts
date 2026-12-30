// Coloured initials avatars (PR Inbox). Pure, so `node --test` can load it.

/** Up to two initials of a display name ("Nguyen Thai" → "NT"), '?' when empty. */
export function initials(name: string): string {
  const words = name.trim().replace(/^@/, '').split(/[\s._-]+/).filter(Boolean)
  if (words.length === 0) return '?'
  const letters = words.length === 1 ? [...words[0]].slice(0, 2) : [[...words[0]][0], [...words[1]][0]]
  return letters.join('').toUpperCase()
}

/** Avatar backgrounds: the app's solid chip tones (components/ui/Badge.vue). */
export const AVATAR_TONES = [
  'bg-slate-600',
  'bg-blue-600',
  'bg-emerald-600',
  'bg-red-600',
  'bg-amber-600',
  'bg-violet-600',
  'bg-indigo-600',
]

/** Stable tone for a user id (djb2). */
export function avatarTone(key: string): string {
  let h = 5381
  for (let i = 0; i < key.length; i++) h = ((h << 5) + h + key.charCodeAt(i)) >>> 0
  return AVATAR_TONES[h % AVATAR_TONES.length]
}
