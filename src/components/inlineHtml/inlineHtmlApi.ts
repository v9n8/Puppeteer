// The answer preview's backend call (src-tauri/src/commands/inline_html.rs).
// Local only: not a remote action, the phone controller never imports this.
import { invoke } from '@/lib/tauri'

/**
 * Write an answer's ```html block as a page of run `runId` and serve its folder.
 * Resolves to the page's absolute path; rejects with a code
 * (`too_large`, `invalid_run`, `unknown_run`, `refused`, `write_failed`).
 */
export function writeInlineHtml(runId: string, html: string): Promise<string> {
  return invoke<string>('write_inline_html', { runId, html })
}
