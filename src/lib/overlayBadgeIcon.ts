/**
 * The Windows taskbar overlay for the unread count (`useUnseenBadge`): a red disc with the
 * text from `overlayBadgeText`, drawn on a canvas and handed to `setOverlayIcon` as PNG bytes.
 */

const SIZE = 32
// The taskbar is outside the app theme, so the badge keeps the usual fixed red and white.
const FILL = '#d92d20'
const INK = '#ffffff'

// Keyed by the text, which is only "1"…"9" or "9+", so it never holds more than 10 icons.
const cache = new Map<string, Uint8Array>()

export async function renderOverlayBadgePng(text: string): Promise<Uint8Array> {
  const hit = cache.get(text)
  if (hit) return hit
  const canvas = document.createElement('canvas')
  canvas.width = SIZE
  canvas.height = SIZE
  const ctx = canvas.getContext('2d')
  if (!ctx) throw new Error('no 2D canvas context')
  ctx.fillStyle = FILL
  ctx.beginPath()
  ctx.arc(SIZE / 2, SIZE / 2, SIZE / 2, 0, Math.PI * 2)
  ctx.fill()
  ctx.fillStyle = INK
  ctx.font = `bold ${text.length > 1 ? 17 : 22}px "Segoe UI", sans-serif`
  ctx.textAlign = 'center'
  ctx.textBaseline = 'middle'
  ctx.fillText(text, SIZE / 2, SIZE / 2 + 1)
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'))
  if (!blob) throw new Error('canvas gave no PNG')
  const png = new Uint8Array(await blob.arrayBuffer())
  cache.set(text, png)
  return png
}
