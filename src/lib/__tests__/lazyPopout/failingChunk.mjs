// Stands in for src/views/PermissionWindow.vue in lazyPopoutRuntime: a pop-out
// view chunk that cannot load (it throws while the module is evaluated, as a
// missing or corrupt chunk makes the dynamic import reject).
throw new Error('fixture permission chunk failed to load')
