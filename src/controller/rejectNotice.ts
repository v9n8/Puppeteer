// Host refusal reasons that get their own notice on the phone, instead of the raw
// "Host rejected the command: <reason>" ack text or the Host's "command rejected:
// <reason>" notice, which it sends for every refused command (history included).
// The codes come from `RejectReason::as_str`
// (src-tauri/src/remote/command.rs); the limits in the texts mirror
// `MAX_IMAGE_BYTES`, `MAX_TOTAL_BYTES` and `MAX_IMAGES` in src-tauri/src/remote/attachments.rs.

/** The i18n key for a refused turn's reason, or null when the reason has no text of its own. */
export function rejectNoticeKey(reason: string | null | undefined): string | null {
  // A switch, not an object lookup, so `toString` / `__proto__` never match.
  switch (reason) {
    case 'too_large':
      return 'controller.app.reject.tooLarge'
    case 'bad_mime':
      return 'controller.app.reject.badMime'
    case 'too_many_images':
      return 'controller.app.reject.tooManyImages'
    case 'rate_limited':
      return 'controller.app.reject.rateLimited'
    case 'malformed':
      return 'controller.app.reject.malformed'
    case 'send_failed':
      return 'controller.app.reject.sendFailed'
    case 'host_failed':
      return 'controller.app.reject.hostFailed'
    case 'not_found':
      return 'controller.app.reject.notFound'
    case 'wrong_run':
      return 'controller.app.reject.wrongRun'
    default:
      return null
  }
}

/** The i18n key for the Host's raw "command rejected: <reason>" notice
 *  (`reject()` in src-tauri/src/remote/handler.rs), or null to show it as is.
 *  The notice comes for any refused command, so only reasons whose text fits
 *  any command are translated; `too_large` or `malformed` speak of a message. */
export function rejectedNoticeKey(text: string): string | null {
  const code = /^command rejected: ([a-z_]+)$/.exec(text)?.[1]
  switch (code) {
    case 'host_failed':
    case 'not_found':
    case 'wrong_run':
    case 'rate_limited':
      return rejectNoticeKey(code)
    default:
      return null
  }
}
