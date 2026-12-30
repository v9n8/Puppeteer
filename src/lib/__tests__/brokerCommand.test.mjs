// Unit tests for lib/brokerCommand.ts (title, risks and host of a credential-broker
// permission prompt: gh, glab, git, aws, az, terraform).
// Run: node --test src/lib/__tests__/brokerCommand.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  brokerAction,
  brokerArgv,
  brokerHost,
  brokerReasonText,
  brokerRisks,
  brokerTitle,
  brokerAccounts,
  brokerHeadline,
  brokerPurpose,
  brokerToolLabel,
  isBrokerRequest,
} from '../brokerCommand.ts'

const messages = (lang) =>
  JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/permission.json`, import.meta.url), 'utf8'))

/** A `t` over the real locale file, with vue-i18n's `{name}` interpolation. */
function translator(lang) {
  const root = { permission: messages(lang) }
  return (key, params = {}) => {
    const msg = key.split('.').reduce((node, k) => node?.[k], root)
    assert.equal(typeof msg, 'string', `${lang}: missing ${key}`)
    return msg.replace(/\{(\w+)\}/g, (_, name) => String(params[name]))
  }
}

/** A broker prompt as the backend sends it: the argv after the tool name. */
const req = (tool, ...argv) => ({
  tool_name: tool,
  tool_input: { command: [tool, ...argv].join(' ') },
  once_only: true,
  broker: { argv },
})
const action = (tool, ...argv) => brokerAction(req(tool, ...argv))
const title = (lang, tool, ...argv) => brokerTitle(req(tool, ...argv), translator(lang))
const risks = (tool, ...argv) => brokerRisks(req(tool, ...argv))

const QUERY = 'query=query{repository(owner:"o",name:"r"){issue(number:1078){title}}}'
const GRAPHQL_READ = ['api', 'graphql', '-f', QUERY, '--jq', '.data', '-c']
const MUTATION = ['api', 'graphql', '-f', 'query=mutation{addComment(input:{}){clientMutationId}}']

test('only a once-only prompt is a broker prompt', () => {
  assert.equal(isBrokerRequest(req('gh', 'pr', 'list')), true)
  assert.equal(isBrokerRequest({ tool_name: 'Bash', tool_input: { command: 'ls' } }), false)
  assert.equal(isBrokerRequest({ tool_name: 'Bash', once_only: false }), false)
  // An engine prompt answered once (a Codex MCP sign-in URL) is not a broker prompt.
  assert.equal(isBrokerRequest({ tool_name: 'mcp__linear', once_only: true, engine: 'codex' }), false)
})

test('name: a GraphQL query that only reads', () => {
  assert.deepEqual(action('gh', ...GRAPHQL_READ), { key: 'graphqlRead', params: { provider: 'GitHub', tool: 'gh' } })
})

test('name: a GraphQL mutation', () => {
  assert.equal(action('gh', ...MUTATION).key, 'graphqlWrite')
})

test('name: a REST delete names the provider; the path stays in the command shown below', () => {
  assert.deepEqual(action('gh', 'api', '-X', 'DELETE', 'repos/o/r/issues/comments/5'), {
    key: 'apiDelete',
    params: { provider: 'GitHub' },
  })
})

test('name: a REST call without a method reads', () => {
  assert.equal(action('gh', 'api', 'repos/o/r').key, 'apiRead')
})

test('name: a REST POST writes', () => {
  assert.equal(action('gh', 'api', '-X', 'POST', 'repos/o/r/issues').key, 'apiWrite')
  assert.equal(action('gh', 'api', 'repos/o/r/issues', '-f', 'title=x').key, 'apiWrite')
  assert.equal(action('gh', 'api', '--method=PATCH', 'repos/o/r').key, 'apiWrite')
})

test('name: a PR merge with a number', () => {
  assert.deepEqual(action('gh', 'pr', 'merge', '12'), { key: 'prMergeN', params: { kind: 'PR', n: '12' } })
})

test('name: a PR create', () => {
  assert.deepEqual(action('gh', 'pr', 'create', '--fill'), { key: 'prCreate', params: { kind: 'PR' } })
})

test('name: a PR merge without a number uses the no-number form', () => {
  assert.deepEqual(action('gh', 'pr', 'merge'), { key: 'prMerge', params: { kind: 'PR' } })
})

test('name: an issue edit with a number', () => {
  assert.deepEqual(action('gh', 'issue', 'edit', '34', '--add-label', 'x'), { key: 'issueEditN', params: { n: '34' } })
})

test('name: git push', () => {
  assert.equal(action('git', 'push', 'origin', 'main').key, 'gitPush')
})

test('name: terraform apply and destroy', () => {
  assert.equal(action('terraform', 'apply').key, 'terraformApply')
  assert.equal(action('terraform', 'destroy').key, 'terraformDestroy')
})

test('name: az rest', () => {
  assert.equal(action('az', 'rest', '--url', 'https://management.azure.com/x').key, 'azRest')
})

test('name: aws service and operation', () => {
  assert.deepEqual(action('aws', 's3', 'rm', 's3://b/k'), { key: 'aws', params: { service: 's3', operation: 'rm' } })
})

test('name: aws skips global flags and their values', () => {
  assert.deepEqual(action('aws', '--region', 'eu-west-1', 'ec2', 'describe-instances').params, {
    service: 'ec2',
    operation: 'describe-instances',
  })
})

test('name: a GitLab MR merge', () => {
  assert.deepEqual(action('glab', 'mr', 'merge', '7'), { key: 'prMergeN', params: { kind: 'MR', n: '7' } })
})

test('name: a GitLab GraphQL read with an unknown flag', () => {
  assert.deepEqual(action('glab', 'api', 'graphql', '-f', 'query=query{x}', '-c'), {
    key: 'graphqlRead',
    params: { provider: 'GitLab', tool: 'glab' },
  })
})

test('name: anything else is the tool and its first two words', () => {
  assert.deepEqual(action('gh', 'release', 'upload', 'v1', 'a.zip'), {
    key: 'generic',
    params: { tool: 'gh', words: 'release upload' },
  })
})

test('title: a 200-character path does not lengthen it', () => {
  const path = 'repos/o/r/' + 'x'.repeat(190)
  assert.equal(title('en', 'gh', 'api', '-X', 'POST', path), 'Write via GitHub API')
})

test('title: translated in en and vi', () => {
  assert.equal(title('en', 'gh', ...GRAPHQL_READ), 'Read GitHub data with GraphQL (gh api)')
  assert.equal(title('vi', 'gh', ...GRAPHQL_READ), 'Đọc dữ liệu GitHub bằng GraphQL (gh api)')
  assert.equal(title('vi', 'gh', 'api', '-X', 'DELETE', 'repos/o/r/issues/comments/5'), 'Xoá qua GitHub API')
  assert.equal(title('vi', 'gh', 'pr', 'merge', '12'), 'Merge PR #12')
  assert.equal(title('vi', 'gh', 'pr', 'create', '--fill'), 'Tạo PR')
  assert.equal(title('vi', 'gh', 'issue', 'edit', '34', '--add-label', 'x'), 'Sửa issue #34')
  assert.equal(title('vi', 'git', 'push', 'origin', 'main'), 'Đẩy code lên remote')
  assert.equal(title('vi', 'glab', 'mr', 'merge', '7'), 'Merge MR #7')
  assert.equal(title('vi', 'gh', 'release', 'upload', 'v1', 'a.zip'), 'gh release upload')
  assert.equal(title('vi', 'aws', 's3', 'rm', 's3://b/k'), 'AWS s3: rm')
  assert.equal(title('vi', 'terraform', 'apply'), 'Áp thay đổi hạ tầng (terraform apply)')
  assert.equal(title('vi', 'az', 'rest', '--url', 'x'), 'Gọi Azure REST API')
})

test('risk: reads (GraphQL query, REST GET, list / view) are Read + Network', () => {
  assert.deepEqual(risks('gh', ...GRAPHQL_READ), ['read', 'network'])
  assert.deepEqual(risks('gh', 'api', 'repos/o/r'), ['read', 'network'])
  assert.deepEqual(risks('gh', 'pr', 'view', '12'), ['read', 'network'])
  assert.deepEqual(risks('glab', 'mr', 'list'), ['read', 'network'])
  assert.deepEqual(risks('gh', 'run', 'view', '9'), ['read', 'network'])
})

test('risk: writes (mutation, POST, PR actions, push, apply, az rest POST, unknown) are Write + Network', () => {
  assert.deepEqual(risks('gh', ...MUTATION), ['write', 'network'])
  assert.deepEqual(risks('gh', 'api', '--hostname', 'ghe.corp.example', '-X', 'POST', 'repos/o/r/issues'), ['write', 'network'])
  assert.deepEqual(risks('gh', 'pr', 'merge', '12'), ['write', 'network'])
  assert.deepEqual(risks('git', 'push', 'origin', 'main'), ['write', 'network'])
  assert.deepEqual(risks('terraform', 'apply'), ['write', 'network'])
  assert.deepEqual(risks('az', 'rest', '--method', 'post', '--url', 'x'), ['write', 'network'])
  assert.deepEqual(risks('gh', 'release', 'upload', 'v1', 'a.zip'), ['write', 'network'])
})

test('risk: deletes (REST DELETE, a delete action, destroy, s3 rm, aws delete-) are Delete + Network', () => {
  assert.deepEqual(risks('gh', 'api', '-X', 'DELETE', 'repos/o/r/issues/comments/5'), ['delete', 'network'])
  assert.deepEqual(risks('gh', 'repo', 'delete', 'o/r'), ['delete', 'network'])
  assert.deepEqual(risks('terraform', 'destroy'), ['delete', 'network'])
  assert.deepEqual(risks('aws', 's3', 'rm', 's3://b/k'), ['delete', 'network'])
  assert.deepEqual(risks('aws', 's3', 'rb', 's3://b'), ['delete', 'network'])
  assert.deepEqual(risks('aws', 'ec2', 'terminate-instances', '--instance-ids', 'i-1'), ['delete', 'network'])
  assert.deepEqual(risks('aws', 'sqs', 'delete-queue'), ['delete', 'network'])
})

test('risk: a forced push also deletes', () => {
  assert.deepEqual(risks('git', 'push', '--force'), ['write', 'delete', 'network'])
  assert.deepEqual(risks('git', 'push', '-f', 'origin', 'main'), ['write', 'delete', 'network'])
})

test('risk: cloud reads (aws get / list / describe, az list / show, az rest GET) are Read + Network', () => {
  assert.deepEqual(risks('aws', 'ec2', 'describe-instances', '--frobnicate'), ['read', 'network'])
  assert.deepEqual(risks('aws', 's3api', 'list-buckets'), ['read', 'network'])
  assert.deepEqual(risks('az', 'vm', 'list'), ['read', 'network'])
  assert.deepEqual(risks('az', 'vm', 'list', '-o', 'json'), ['read', 'network'])
  assert.deepEqual(risks('az', 'rest', '--method', 'get', '--url', 'x'), ['read', 'network'])
})

test('risk: az with global flags before or between command words is Write + Network', () => {
  assert.deepEqual(risks('az', 'vm', 'delete', '-o', 'json', 'list', '-n', 'vm1', '--yes'), ['write', 'network'])
  assert.deepEqual(risks('az', '-o', 'json', 'storage', 'account', 'keys', 'list', '--account-name', 'st1'), [
    'write',
    'network',
  ])
  assert.deepEqual(risks('az', '--debug', 'account', 'show'), ['write', 'network'])
})

test('host: gh defaults to api.github.com, --hostname wins, other tools have none', () => {
  assert.equal(brokerHost(req('gh', ...GRAPHQL_READ)), 'api.github.com')
  assert.equal(brokerHost(req('gh', 'api', '--hostname', 'ghe.corp.example', 'repos/o/r')), 'ghe.corp.example')
  assert.equal(brokerHost(req('gh', 'api', '--hostname=ghe.corp.example', 'repos/o/r')), 'ghe.corp.example')
  assert.equal(brokerHost(req('glab', 'mr', 'list')), null)
  assert.equal(brokerHost(req('aws', 's3', 'ls')), null)
})

test('without a broker part, the argv comes from the shown command', () => {
  const r = { tool_name: 'gh', tool_input: { command: 'gh pr merge 12' }, once_only: true }
  assert.deepEqual(brokerArgv(r), ['pr', 'merge', '12'])
  assert.equal(brokerAction(r).key, 'prMergeN')
})

const has = (lang) => (key) => key.split('.').reduce((node, k) => node?.[k], { permission: messages(lang) }) !== undefined
const ASK = [
  { code: 'apiUnknownFlag', params: { flag: '-c' } },
  { code: 'asAccount', params: { provider: 'GitHub', account: '"me"' } },
]
const asked = (reason) => ({ ...req('gh', ...GRAPHQL_READ), broker: { argv: GRAPHQL_READ, reason } })

test('reason: each part translated and joined', () => {
  assert.equal(
    brokerReasonText(asked(ASK), translator('en'), has('en')),
    'Unknown flag -c: can\'t confirm the call only reads · as GitHub account "me"',
  )
  assert.equal(
    brokerReasonText(asked(ASK), translator('vi'), has('vi')),
    'Cờ lạ -c: không chắc lệnh chỉ đọc · dùng tài khoản GitHub "me"',
  )
})

test('reason: an unknown code or no parts gives null (the English text stays)', () => {
  assert.equal(brokerReasonText(asked([...ASK, { code: 'somethingNew' }]), translator('en'), has('en')), null)
  assert.equal(brokerReasonText(asked([]), translator('en'), has('en')), null)
  assert.equal(brokerReasonText({ tool_name: 'Bash', tool_input: {} }, translator('en'), has('en')), null)
})

test('reason: skipped codes are left out; nothing left gives an empty string, not null', () => {
  assert.equal(brokerReasonText(asked(ASK), translator('vi'), has('vi'), ['asAccount']), 'Cờ lạ -c: không chắc lệnh chỉ đọc')
  assert.equal(brokerReasonText(asked([ASK[1]]), translator('vi'), has('vi'), ['asAccount']), '')
  assert.equal(brokerReasonText(asked([...ASK, { code: 'somethingNew' }]), translator('vi'), has('vi'), ['asAccount']), null)
})

// ── UX-129: what a broker command is for ───────────────────────────────────

const PROJECT_ITEM = ['api', '-X', 'PATCH', 'orgs/acme/projectsV2/201/items/331646705', '--input', '-']
const headline = (lang, purpose, tool, ...argv) => brokerHeadline(req(tool, ...argv), purpose, translator(lang))

test('purpose: named commands Puppeteer recognises', () => {
  assert.deepEqual(brokerPurpose(req('gh', 'pr', 'comment', '12', '--body', 'x')), { key: 'prCommentN', params: { kind: 'PR', n: '12' } })
  assert.deepEqual(brokerPurpose(req('gh', 'issue', 'comment', '34')), { key: 'issueCommentN', params: { n: '34' } })
  assert.equal(brokerPurpose(req('gh', 'pr', 'merge', '12')).key, 'prMergeN')
  assert.equal(brokerPurpose(req('git', 'push', 'origin', 'main')).key, 'gitPush')
})

test('purpose: gh api REST paths whose method says what they do', () => {
  assert.equal(brokerPurpose(req('gh', ...PROJECT_ITEM)).key, 'projectItemEdit')
  assert.equal(brokerPurpose(req('gh', 'api', '-X', 'DELETE', '/users/me/projectsV2/3/items/9')).key, 'projectItemDelete')
  assert.equal(brokerPurpose(req('gh', 'api', 'orgs/acme/projectsV2/3/items', '-f', 'id=x')).key, 'projectItemAdd')
  assert.deepEqual(brokerPurpose(req('gh', 'api', 'repos/o/r/issues/7/comments', '-f', 'body=hi')), { key: 'apiCommentN', params: { kind: 'PR', n: '7' } })
  assert.deepEqual(brokerPurpose(req('gh', 'api', '-X', 'POST', 'repos/o/r/pulls/8/reviews?x=1')), { key: 'prReviewN', params: { kind: 'PR', n: '8' } })
  assert.equal(brokerPurpose(req('gh', 'api', '-X', 'POST', 'repos/o/r/issues')).key, 'issueCreate')
})

test('purpose: none for a call Puppeteer cannot name', () => {
  assert.equal(brokerPurpose(req('gh', 'api', 'repos/o/r/issues/7/comments')), null) // a GET reads the list
  assert.equal(brokerPurpose(req('gh', 'api', '-X', 'PATCH', 'repos/o/r')), null)
  assert.equal(brokerPurpose(req('gh', ...MUTATION)), null)
  assert.equal(brokerPurpose(req('glab', 'api', '-X', 'POST', 'repos/o/r/issues')), null)
  assert.equal(brokerPurpose(req('aws', 's3', 'rm', 's3://b/k')), null)
})

test('headline: Puppeteer label first, then the agent purpose, then the action', () => {
  assert.deepEqual(headline('vi', 'Chuyển item sang Done', 'gh', ...PROJECT_ITEM), { text: 'Sửa mục trên Project', source: 'label' })
  assert.deepEqual(headline('vi', 'Đổi tên repo\nrồi báo lại', 'gh', 'api', '-X', 'PATCH', 'repos/o/r'), { text: 'Đổi tên repo', source: 'purpose' })
  assert.deepEqual(headline('vi', '  ', 'gh', 'api', '-X', 'PATCH', 'repos/o/r'), { text: 'Ghi qua GitHub API', source: 'action' })
  assert.deepEqual(headline('en', null, 'gh', 'pr', 'comment', '5'), { text: 'Comment on PR #5', source: 'label' })
})

test('headline: the agent purpose shows whole up to 240 characters', () => {
  const purpose = 'x'.repeat(200)
  assert.deepEqual(headline('en', purpose, 'gh', 'api', '-X', 'PATCH', 'repos/o/r'), { text: purpose, source: 'purpose' })
  const long = headline('en', 'x'.repeat(300), 'gh', 'api', '-X', 'PATCH', 'repos/o/r').text
  assert.ok(long.length <= 240 && long.endsWith('…'), long)
})

test('headline: Puppeteer label and action stay short', () => {
  const longT = () => 'y'.repeat(200)
  const label = brokerHeadline(req('gh', ...PROJECT_ITEM), null, longT)
  assert.equal(label.source, 'label')
  assert.ok(label.text.length <= 80 && label.text.endsWith('…'), label.text)
  const action = brokerHeadline(req('gh', 'api', '-X', 'PATCH', 'repos/o/r'), null, longT)
  assert.equal(action.source, 'action')
  assert.ok(action.text.length <= 80 && action.text.endsWith('…'), action.text)
})

test('tool label: the command words a person would say', () => {
  assert.equal(brokerToolLabel(req('gh', ...PROJECT_ITEM)), 'gh api')
  assert.equal(brokerToolLabel(req('gh', 'pr', 'merge', '12')), 'gh pr merge')
  assert.equal(brokerToolLabel(req('glab', 'mr', 'merge', '7')), 'glab mr merge')
  assert.equal(brokerToolLabel(req('git', 'push', 'origin', 'main')), 'git push')
  assert.equal(brokerToolLabel(req('aws', '--region', 'us-east-1', 's3', 'rm', 's3://b/k')), 'aws s3 rm')
  assert.equal(brokerToolLabel(req('terraform', 'apply')), 'terraform apply')
  assert.equal(brokerToolLabel(req('gh', 'issue', '34')), 'gh issue')
})

test('accounts: provider and @login from the reason, full text kept', () => {
  const reason = [
    { code: 'apiBodyFromFile' },
    { code: 'asAccount', params: { provider: 'GitHub', account: '"Sora-huan" (@sora-huan)' } },
    { code: 'asAccount', params: { provider: 'GitLab', account: '"me"' } },
  ]
  assert.deepEqual(brokerAccounts({ ...req('gh', ...PROJECT_ITEM), broker: { argv: PROJECT_ITEM, reason } }), [
    { text: 'GitHub @sora-huan', title: 'GitHub "Sora-huan" (@sora-huan)' },
    { text: 'GitLab me', title: 'GitLab "me"' },
  ])
  assert.deepEqual(brokerAccounts(req('gh', 'pr', 'list')), [])
})
