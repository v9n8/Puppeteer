// Stands in for pdfjs-dist in fileViewerRuntime: a document of
// `globalThis.__fakePdf.pages` pages (or a parse error while `fail` is set).
// Records every page render with its scale, every text layer built and every
// loading task destroyed, so the test sees what the viewer did without a canvas.
const state = () => (globalThis.__fakePdf ??= { pages: 2, fail: null, renders: [], textLayers: 0, loads: 0, destroyed: 0 })
state().loads++

export const GlobalWorkerOptions = { workerSrc: '' }

export function getDocument({ data }) {
  const s = state()
  if (!(data instanceof Uint8Array)) throw new Error('fixture expects the fetched bytes')
  const promise = s.fail
    ? Promise.reject(new Error(s.fail))
    : Promise.resolve({
        numPages: s.pages,
        async getPage(n) {
          return {
            getViewport: ({ scale }) => ({ width: 100 * scale, height: 200 * scale, scale }),
            render: ({ viewport }) => {
              s.renders.push({ page: n, scale: viewport.scale })
              return { promise: Promise.resolve() }
            },
            getTextContent: async () => ({ items: [] }),
          }
        },
      })
  return { promise, destroy() { s.destroyed++ } }
}

export class TextLayer {
  constructor({ container }) { this.container = container }
  async render() { state().textLayers++ }
}
