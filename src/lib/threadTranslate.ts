// Optional translation of a thread (DV-91). Pure, for `node --test`.

/** Whether a message shows its original text: always when the thread is not translated,
 *  else the window toggle, flipped for this message. */
export function showsOriginal(translateOn: boolean, windowShowsOriginal: boolean, flipped: boolean): boolean {
  return !translateOn || windowShowsOriginal !== flipped
}

/** "Retry failed" is worth offering only when the thread is translated and a message failed. */
export function canRetryFailed(th: { translate: boolean; messages: readonly { translateStatus: string }[] }): boolean {
  return th.translate && th.messages.some((m) => m.translateStatus === 'error')
}

/** Replies are posted through Slack only; a thread without a source is a Slack one. */
export function canReply(source: string | null | undefined): boolean {
  return (source ?? 'slack') === 'slack'
}
