// Google event descriptions can contain HTML. Strip tags to safe plain text
// (preserving line breaks / list bullets), then linkify URLs on render.
export function stripHtml(html: string): string {
  return html
    .replace(/<\s*br\s*\/?\s*>/gi, '\n')
    .replace(/<\/(p|div|li|tr)\s*>/gi, '\n')
    .replace(/<\s*li[^>]*>/gi, '• ')
    .replace(/<[^>]+>/g, '')
    .replace(/&nbsp;/gi, ' ')
    .replace(/&amp;/gi, '&')
    .replace(/&lt;/gi, '<')
    .replace(/&gt;/gi, '>')
    .replace(/&quot;/gi, '"')
    .replace(/&#3[49];/g, "'")
    .replace(/\n{3,}/g, '\n\n')
    .trim()
}

/**
 * `url` with `authuser=<email>`, so Google opens it under the event's own
 * account instead of the browser's default one. No email, or not a URL: as is.
 */
export function withAuthUser(url: string, email: string | null): string {
  if (!email) return url
  let u: URL
  try {
    u = new URL(url)
  } catch {
    return url // not an absolute URL: nothing to add the account to
  }
  u.searchParams.set('authuser', email)
  return u.toString()
}
