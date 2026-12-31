import { computed, watch } from 'vue'
import { permissionImpact, vpsRunServerId, type ImpactRequest } from '@/lib/permissionImpact'
import { useServersStore } from '@/stores/servers'

// Ids already fetched for in this window, so a missing server costs one
// `list_vps_servers` call, not one per render or per component.
const fetchedFor = new Set<string>()

/** A permission request's impact, with the server of a `vps_run` request looked
 * up in the servers store. The pop-out permission window has its own empty store,
 * so the first `vps_run` request there loads the list once. */
export function usePermissionImpact(request: () => ImpactRequest) {
  const servers = useServersStore()
  // `loading` is watched too: a fetch already in flight may end without the id
  // (started before the server existed), and the id must then get its own fetch.
  watch(
    () => [vpsRunServerId(request()), servers.loading] as const,
    ([id, loading]) => {
      if (!id || loading || fetchedFor.has(id) || servers.items.some((s) => s.id === id)) return
      fetchedFor.add(id)
      // fetchServers stores its own error; `lookupUnsure` then tells the view.
      void servers.fetchServers()
    },
    { immediate: true },
  )
  const impact = computed(() => permissionImpact(request(), servers.items))
  /** The list is loading or did not load, so an unknown id is not proof the server is gone. */
  const lookupUnsure = computed(() => servers.loading || servers.error !== null)
  return { impact, lookupUnsure }
}
