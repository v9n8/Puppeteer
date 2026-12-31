// Host refusal reasons that get their own notice on the phone, instead of the raw
// "Host rejected the command: <reason>". The codes come from `RejectReason::as_str`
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
    default:
      return null
  }
}
