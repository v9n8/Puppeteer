// The one Compare screen of a window (CompareGroupDialog, mounted by RunView):
// History rows, the session tab bar and the start form open it by group id.
import { ref } from 'vue'

const openGroupId = ref<string | null>(null)

export function useCompareDialog() {
  /** No-op without a group id (a run that is not a compare member). */
  function openCompare(groupId: string | null | undefined) {
    if (groupId) openGroupId.value = groupId
  }
  function closeCompare() {
    openGroupId.value = null
  }
  return { openGroupId, openCompare, closeCompare }
}
