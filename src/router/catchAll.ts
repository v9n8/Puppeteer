import type { RouteRecordRaw } from 'vue-router'

/** Last route: an unknown path (old link, typo) lands on the home route instead of a blank view. */
export const CATCH_ALL_ROUTE: RouteRecordRaw = { path: '/:pathMatch(.*)*', redirect: '/' }
