export function threadTitle(ctrl) {
  let ownId
  const pending = new Map()
  const publish = (title) => {
    if (typeof title === 'string' && title.trim()) {
      ctrl('_puppeteer_thread_title', { threadId: ownId, title })
    }
  }
  return {
    note({ method, params }) {
      if (method !== 'thread/name/updated') return
      const { threadId, threadName } = params ?? {}
      if (typeof threadId !== 'string' || !threadId) return
      if (ownId === threadId) publish(threadName)
      // A notification can arrive before the RPC reply identifies our thread.
      else if (!ownId && typeof threadName === 'string' && threadName.trim()) pending.set(threadId, threadName)
    },
    ready(threadId, name) {
      ownId = threadId
      publish(pending.get(threadId) ?? name)
      pending.clear()
    },
  }
}
