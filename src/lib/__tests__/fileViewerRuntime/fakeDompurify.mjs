// Stands in for dompurify in fileViewerRuntime: the element tree is no DOM, so
// the real DOMPurify reports itself unsupported there. This one records the
// hooks the viewer installs and the config it sanitizes with, and passes the
// HTML through, so the test can pin the sanitizer wiring at runtime. What the
// config removes is pinned by markdownSanitize.test.mjs.
const seen = () => (globalThis.__fakePurify ??= { windows: 0, hooks: [], configs: [] })

export default function DOMPurify(win) {
  seen().windows += win ? 1 : 0
  return {
    addHook(name, fn) { seen().hooks.push([name, fn]) },
    sanitize(html, config) {
      seen().configs.push(config)
      return html
    },
  }
}
