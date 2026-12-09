// Unit tests for what a sub-agent runs on (UX-140): lib/streamEvents keeps the
// model its messages name on its Agent call, lib/subagentModel labels it with
// the effort the call asked for, and lib/subagentList puts both on its row.
// Run: node --test src/lib/__tests__/subagentModel.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// streamEvents.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')
const { agentTierLabel, subagentTier, tierLabel } = await import('../subagentModel.ts')
const { subagentGroups } = await import('../subagentGroups.ts')
const { subagentRows } = await import('../subagentList.ts')

const assistant = (content, parent = null, model) => ({
  type: 'assistant', message: { content, ...(model ? { model } : {}) }, parent_tool_use_id: parent,
})
const toolUse = (id, name, input = {}) => ({ type: 'tool_use', id, name, input })
const text = (t) => ({ type: 'text', text: t })

function run(events) {
  const state = createStreamState()
  for (const e of events) applyStreamEvent(state, e)
  return state.entries
}

const agentCall = (input = {}) => assistant([toolUse('agent1', 'Agent', { description: 'look', prompt: 'go', ...input })], null, 'claude-opus-5-5')

test('the Agent card takes the model its sub-agent answers with, not the main thread\'s', () => {
  const entries = run([agentCall(), assistant([text('reading')], 'agent1', 'claude-sonnet-5-5')])
  assert.equal(entries[0].agentModel, 'claude-sonnet-5-5')
})

test('the latest model wins, and a synthetic message changes nothing', () => {
  const entries = run([
    agentCall(),
    assistant([text('a')], 'agent1', 'claude-sonnet-5-5'),
    assistant([text('b')], 'agent1', 'claude-haiku-5-5'),
    assistant([text('API error')], 'agent1', '<synthetic>'),
  ])
  assert.equal(entries[0].agentModel, 'claude-haiku-5-5')
})

test('a message with no model, or of no loaded call, leaves the card alone', () => {
  const entries = run([agentCall(), assistant([text('a')], 'agent1'), assistant([text('b')], 'other', 'claude-sonnet-5-5')])
  assert.equal(entries[0].agentModel, undefined)
})

test('the model seen beats the one asked for; the effort is only the one asked for', () => {
  assert.deepEqual(subagentTier({ input: { model: 'sonnet', effort: 'medium' }, agentModel: 'claude-sonnet-5-5' }), {
    model: 'claude-sonnet-5-5', effort: 'medium',
  })
  assert.deepEqual(subagentTier({ input: { model: 'opus' } }), { model: 'opus' })
  assert.deepEqual(subagentTier({ input: { prompt: 'go' } }), {})
})

test('the label drops claude- and whatever is not known', () => {
  assert.equal(tierLabel({ model: 'claude-sonnet-5-5', effort: 'low' }), 'sonnet-5-5 · low')
  assert.equal(tierLabel({ effort: 'high' }), 'high')
  assert.equal(tierLabel({}), '')
  assert.equal(agentTierLabel({ input: { model: 'haiku' }, agentModel: undefined }), 'haiku')
})

test('a sub-agent row carries its model and effort', () => {
  const entries = run([
    agentCall({ subagent_type: 'Explore', model: 'sonnet', effort: 'low' }),
    assistant([text('a')], 'agent1', 'claude-sonnet-5-5'),
  ])
  const [row] = subagentRows(entries, subagentGroups(entries), { live: true, bgTasks: [] })
  assert.equal(row.model, 'claude-sonnet-5-5')
  assert.equal(row.effort, 'low')
})
