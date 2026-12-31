// Which live Projects a server's "Attach to Project" list offers
// (components/servers/ServerProjects.vue).
import { filterProjects } from './projectList.ts'

/** Projects not attached to the server yet whose name or path matches `query`, in list order. */
export function attachableProjects<T extends { id: string; name: string; path: string }>(
  all: readonly T[],
  attached: readonly { id: string }[],
  query: string,
): T[] {
  const taken = new Set(attached.map((p) => p.id))
  return filterProjects(all.filter((p) => !taken.has(p.id)), query)
}
