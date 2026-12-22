// One chunk for the code the phone's controller.html shares with the desktop app.
//
// index.html and controller.html build in one Rollup graph. Rollup puts each
// module in a chunk per set of entries and lazy chunks that use it, so once the
// desktop views load on demand, the code the controller shares with them falls
// into dozens of small chunks: the phone then fetches ~40 files and pays their
// import / export glue and a worse gzip. Grouping the modules both sides use
// keeps the phone at its entry + one shared chunk, as before the split.
//
// "Use" must follow names, as Rollup does: a barrel (`@/components/ui`,
// lucide-vue-next) re-exports hundreds of modules and the controller takes a
// few. Following every import would put the app's date pickers and icons in
// the phone's chunk. So the walk asks each module for the names imported from
// it, follows a re-export only for an asked name, and counts a module only
// when its own code runs. Imports of a module whose own code runs are all
// followed (Rollup tree-shakes once for the whole graph, so they stay).
//
// The price is on the desktop side: the app walk follows dynamic imports, so
// code that only a lazy view (RunView's stream code) shares with the phone
// sits in this chunk, which every desktop window loads up front (about
// +317 KB raw on main / permission when this was added). Walking the app
// without dynamic imports would bring back the ~40-chunk phone.
// Tests: src/lib/__tests__/controllerChunks.test.mjs.

export const CONTROLLER_SHARED_CHUNK = 'controller-shared'

// An approximation of Rollup's side-effect rule. Any top-level statement that
// is not one of these (a bare call such as `registerMessages(…)`) makes the
// module run whenever it is imported, even for a name it only re-exports. A
// module made only of these runs only when one of its own names is used. But
// Rollup also keeps a declaration whose value is a call
// (`export const x = registerSomething()`), and this walk misses it: the shared
// code then lands in a chunk of its own, which the bundle guard shows as an
// extra phone chunk. So write top-level registrations as bare calls, never
// assigned to a `const`.
const DECLARATIONS = new Set([
  'ExportDefaultDeclaration', 'ExportNamedDeclaration', 'FunctionDeclaration', 'ClassDeclaration', 'VariableDeclaration',
])

const nameOf = (node) => (node.type === 'Identifier' ? node.name : String(node.value))

function declaredNames(decl) {
  if (decl.type !== 'VariableDeclaration') return decl.id ? [decl.id.name] : []
  return decl.declarations.map((d) => (d.id.type === 'Identifier' ? d.id.name : '*'))
}

/**
 * What a module imports and exports, from its Rollup AST. Import sources map to
 * `importedIds` by first appearance (how Rollup orders them). Null when that
 * mapping does not hold: the caller then treats the module as opaque.
 */
export function moduleShape(info) {
  const body = info.ast?.body
  if (!body) return null
  const sources = []
  for (const node of body) {
    if (node.source && !sources.includes(node.source.value)) sources.push(node.source.value)
  }
  if (sources.length !== info.importedIds.length) return null
  const idOf = (source) => info.importedIds[sources.indexOf(source)]
  const bindings = new Map()
  const sideEffects = []
  for (const node of body) {
    if (node.type !== 'ImportDeclaration') continue
    const dep = idOf(node.source.value)
    if (node.specifiers.length === 0) sideEffects.push(dep)
    for (const s of node.specifiers) {
      const name = s.type === 'ImportDefaultSpecifier' ? 'default' : s.type === 'ImportNamespaceSpecifier' ? '*' : nameOf(s.imported)
      bindings.set(s.local.name, { dep, name })
    }
  }
  const reexports = new Map()
  const stars = []
  const locals = new Set()
  let ownCode = false
  let effects = false
  for (const node of body) {
    if (node.type === 'ImportDeclaration') continue
    if (node.type === 'ExportAllDeclaration') {
      const dep = idOf(node.source.value)
      if (node.exported) reexports.set(nameOf(node.exported), { dep, name: '*' })
      else stars.push(dep)
    } else if (node.type === 'ExportNamedDeclaration' && !node.declaration) {
      for (const s of node.specifiers) {
        const target = node.source ? { dep: idOf(node.source.value), name: nameOf(s.local) } : bindings.get(s.local.name)
        if (target) reexports.set(nameOf(s.exported), target)
        else locals.add(nameOf(s.exported))
      }
    } else {
      ownCode = true
      effects ||= !DECLARATIONS.has(node.type)
      if (node.type === 'ExportDefaultDeclaration') locals.add('default')
      if (node.type === 'ExportNamedDeclaration') declaredNames(node.declaration).forEach((n) => locals.add(n))
    }
  }
  return { imports: [...bindings.values()], sideEffects, reexports, stars, locals, ownCode, effects }
}

/** Every module reachable from `entry` by import statements (and `import()` when `dynamic`). */
export function importGraph(getModuleInfo, entry, dynamic) {
  const seen = new Set()
  const stack = [entry]
  while (stack.length > 0) {
    const id = stack.pop()
    const info = seen.has(id) ? null : getModuleInfo(id)
    if (!info || info.isExternal) continue
    seen.add(id)
    stack.push(...info.importedIds, ...(dynamic ? info.dynamicallyImportedIds : []))
  }
  return seen
}

/**
 * Modules whose own code runs for `entry`: imports followed by name, dynamic
 * imports too when `dynamic`.
 */
export function usedModules(getModuleInfo, entry, dynamic) {
  const shapes = new Map()
  const used = new Set()
  const seen = new Set()
  const stack = [[entry, '*']]
  // Rollup loads every module on the import graph, barrels' targets included,
  // and keeps their effect imports (a component's style block) even when the
  // component itself is dropped.
  for (const id of importGraph(getModuleInfo, entry, dynamic)) {
    if (!shapes.has(id)) shapes.set(id, moduleShape(getModuleInfo(id)))
    for (const dep of shapes.get(id)?.sideEffects ?? []) stack.push([dep, null])
  }
  while (stack.length > 0) {
    const [id, name] = stack.pop()
    const key = `${id}\0${name}`
    if (seen.has(key)) continue
    seen.add(key)
    const info = getModuleInfo(id)
    if (!info || info.isExternal) continue
    if (!shapes.has(id)) shapes.set(id, moduleShape(info))
    const shape = shapes.get(id)
    const runOwnCode = () => {
      if (used.has(id)) return
      used.add(id)
      for (const dep of shape ? shape.imports : info.importedIds.map((d) => ({ dep: d, name: '*' }))) stack.push([dep.dep, dep.name])
      if (dynamic) for (const dep of info.dynamicallyImportedIds) stack.push([dep, '*'])
    }
    if (!shape || shape.effects) {
      runOwnCode()
      if (!shape) continue
    }
    if (name === null || name === '*') {
      // A module imported for its effect alone (a component's style block) runs too.
      if (shape.ownCode || (name === null && shape.reexports.size === 0 && shape.stars.length === 0)) runOwnCode()
      if (name === '*') {
        for (const t of shape.reexports.values()) stack.push([t.dep, t.name])
        for (const dep of shape.stars) stack.push([dep, '*'])
      }
      continue
    }
    const target = shape.reexports.get(name)
    if (target) stack.push([target.dep, target.name])
    else if (shape.locals.has(name)) runOwnCode()
    else {
      const from = shape.stars.filter((dep) => getModuleInfo(dep)?.exports?.includes(name))
      if (from.length > 0) from.forEach((dep) => stack.push([dep, name]))
      else if (shape.ownCode) runOwnCode()
    }
  }
  return used
}

// Rollup module ids use `/` on every OS; a Windows path has `\`.
const toModuleId = (path) => path.replace(/\\/g, '/')

/**
 * A Rollup `output.manualChunks` function. `appEntry` / `controllerEntry` are the
 * paths of index.html and controller.html. The shared set is computed once, on
 * the first call, when the module graph is complete. An entry the graph does
 * not know, or nothing shared, fails the build: the split would silently do
 * nothing and the phone would be back to dozens of chunks.
 */
export function controllerSharedChunk({ appEntry, controllerEntry }) {
  const entries = { app: toModuleId(appEntry), controller: toModuleId(controllerEntry) }
  let shared = null
  return (id, { getModuleInfo }) => {
    if (!shared) {
      for (const entry of Object.values(entries)) {
        if (!getModuleInfo(entry)) throw new Error(`controller-chunks: entry ${entry} is not in the module graph`)
      }
      const app = usedModules(getModuleInfo, entries.app, true)
      shared = new Set([...usedModules(getModuleInfo, entries.controller, false)].filter((m) => app.has(m)))
      if (shared.size === 0) throw new Error('controller-chunks: controller.html shares no module with index.html')
    }
    return shared.has(id) ? CONTROLLER_SHARED_CHUNK : undefined
  }
}
