// pdf.js is large and only the file viewer needs it, for PDFs only: it loads
// with the first PDF instead of with every window.
import PdfWorkerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url'

let pending: Promise<typeof import('pdfjs-dist')> | null = null

/** pdf.js, loaded once per window; a failed load is tried again on the next call. */
export function loadPdfjs(): Promise<typeof import('pdfjs-dist')> {
  pending ??= import('pdfjs-dist').then(
    (lib) => { lib.GlobalWorkerOptions.workerSrc = PdfWorkerUrl; return lib },
    (e) => { pending = null; throw e },
  )
  return pending
}
