// User turns of a Claude session and the queue that streams them to the SDK.

// Async queue feeding the SDK's streaming-input prompt. Staying open across
// turns is what enables multi-turn + the canUseTool callback.
export class MessageQueue {
  constructor() {
    this.items = []
    this.resolvers = []
    this.closed = false
  }
  push(item) {
    const r = this.resolvers.shift()
    if (r) r({ value: item, done: false })
    else this.items.push(item)
  }
  close() {
    this.closed = true
    let r
    while ((r = this.resolvers.shift())) r({ value: undefined, done: true })
  }
  [Symbol.asyncIterator]() {
    return {
      next: () => {
        if (this.items.length) return Promise.resolve({ value: this.items.shift(), done: false })
        if (this.closed) return Promise.resolve({ value: undefined, done: true })
        return new Promise((resolve) => this.resolvers.push(resolve))
      },
    }
  }
}

// `images` is an array of { media_type, data(base64) }. With images, content
// becomes a block array the Agent SDK understands; otherwise a plain string.
export function userMessage(text, images) {
  let content = text
  if (Array.isArray(images) && images.length) {
    content = []
    if (text) content.push({ type: 'text', text })
    for (const img of images) {
      content.push({
        type: 'image',
        source: { type: 'base64', media_type: img.media_type, data: img.data },
      })
    }
  }
  return { type: 'user', message: { role: 'user', content }, parent_tool_use_id: null }
}
