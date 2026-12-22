// Stands in for pdfjs-dist in pdfjsLoaderRuntime: counts its evaluations and
// fails to load (throws while evaluated) while the test asks it to.
globalThis.__fakePdfjsLoads = (globalThis.__fakePdfjsLoads ?? 0) + 1
if (globalThis.__fakePdfjsFail) throw new Error('fixture pdf.js chunk failed to load')

export const GlobalWorkerOptions = { workerSrc: '' }
