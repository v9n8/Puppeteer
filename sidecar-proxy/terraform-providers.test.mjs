// Unit tests for the terraform provider scan (allowlist: hashicorp/* on the
// Terraform / OpenTofu registry).
// Run with: node --test sidecar-proxy/terraform-providers.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { normaliseSource, providerAddresses, scanTerraformProviders } from './terraform-providers.mjs'

function fixture(files) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'puppeteer-tfprov-'))
  for (const [rel, content] of Object.entries(files)) {
    const p = path.join(root, rel)
    fs.mkdirSync(path.dirname(p), { recursive: true })
    fs.writeFileSync(p, content)
  }
  return fs.realpathSync(root)
}

// A host with an empty home and no system mirror dirs.
function fakeHost(extra = {}) {
  const home = fixture({})
  return { home, appData: path.join(home, 'AppData'), platform: 'linux', env: { XDG_DATA_DIRS: path.join(home, 'sys') }, ...extra }
}

const scan = (root, argv = ['plan'], host = fakeHost()) => scanTerraformProviders(root, argv, host)
const rp = (body) => `terraform {\n  required_providers {\n${body}\n  }\n}\n`

test('normalisation: default host, bare type, case, spaces, other hosts', () => {
  for (const [raw, addr, allowed, label] of [
    ['aws', 'registry.terraform.io/hashicorp/aws', true, 'hashicorp/aws'],
    ['hashicorp/aws', 'registry.terraform.io/hashicorp/aws', true, 'hashicorp/aws'],
    ['REGISTRY.TERRAFORM.IO/HashiCorp/AWS', 'registry.terraform.io/hashicorp/aws', true, 'hashicorp/aws'],
    ['registry.opentofu.org/hashicorp/aws', 'registry.opentofu.org/hashicorp/aws', true, 'registry.opentofu.org/hashicorp/aws'],
    ['terraform.io/builtin/terraform', 'terraform.io/builtin/terraform', true, 'terraform.io/builtin/terraform'],
    ['Attacker/X', 'registry.terraform.io/attacker/x', false, 'attacker/x'],
    [' attacker/x ', 'registry.terraform.io/attacker/x', false, 'attacker/x'],
    ['registry.terraform.io/attacker/x', 'registry.terraform.io/attacker/x', false, 'attacker/x'],
    ['example.com/hashicorp/aws', 'example.com/hashicorp/aws', false, 'example.com/hashicorp/aws'],
    ['a/b/c/d', 'a/b/c/d', false, 'a/b/c/d'],
    ['hashicorp//aws', 'hashicorp//aws', false, 'hashicorp//aws'],
    // Look-alikes: never folded into an allowed name, shown escaped.
    ['ｒｅｇｉｓｔｒｙ.terraform.io/hashicorp/aws', 'ｒｅｇｉｓｔｒｙ.terraform.io/hashicorp/aws', false, String.raw`\u{ff52}\u{ff45}\u{ff47}\u{ff49}\u{ff53}\u{ff54}\u{ff52}\u{ff59}.terraform.io/hashicorp/aws`],
    ['registry.terraform.io/ｈａｓｈｉｃｏｒｐ/aws', 'registry.terraform.io/ｈａｓｈｉｃｏｒｐ/aws', false, String.raw`registry.terraform.io/\u{ff48}\u{ff41}\u{ff53}\u{ff48}\u{ff49}\u{ff43}\u{ff4f}\u{ff52}\u{ff50}/aws`],
    ['haſhicorp/aws', 'haſhicorp/aws', false, String.raw`ha\u{17f}hicorp/aws`],
    ['\u04bbashicorp/aws', '\u04bbashicorp/aws', false, String.raw`\u{4bb}ashicorp/aws`],
    ['ａｗｓ', 'ａｗｓ', false, String.raw`\u{ff41}\u{ff57}\u{ff53}`],
    ['registry.terraform.io:443/hashicorp/aws', 'registry.terraform.io:443/hashicorp/aws', false, 'registry.terraform.io:443/hashicorp/aws'],
    ['registry.terraform.io./hashicorp/aws', 'registry.terraform.io./hashicorp/aws', false, 'registry.terraform.io./hashicorp/aws'],
  ]) {
    assert.deepEqual(normaliseSource(raw), { addr, allowed, label }, raw)
  }
})

test('hashicorp only (explicit, bare, implicit, either host, built-in) → nothing to report', () => {
  const root = fixture({
    'versions.tf': rp(
      '    aws = { source = "hashicorp/aws" }\n    az = { source = "REGISTRY.TERRAFORM.IO/hashicorp/azurerm" }\n    tofu = { source = "registry.opentofu.org/hashicorp/random" }\n    google = "~> 5.0"',
    ),
    'main.tf':
      'provider "aws" { alias = "west" }\nresource "null_resource" "n" { provider = aws.west }\ndata "terraform_remote_state" "s" {}\nephemeral "random_password" "p" {}\ncheck "c" {\n  data "http" "h" { url = "x" }\n}\n',
  })
  assert.deepEqual(scan(root), { providers: [], unchecked: [] })
  const all = providerAddresses(root).addresses.map((a) => a.addr)
  for (const a of ['registry.terraform.io/hashicorp/null', 'registry.terraform.io/hashicorp/http', BUILTIN_OK]) {
    assert.ok(all.includes(a), `${a} in ${all}`)
  }
})
const BUILTIN_OK = 'terraform.io/builtin/terraform'

test('third-party sources in HCL, JSON, the lock file, with bypass spellings', () => {
  const root = fixture({
    'a.tf': rp('    x = { source = "Attacker/X" }\n    y = { source = " evil/y " }\n    z = { source = "example.com/hashicorp/aws" }'),
    'b.tf.json': '{"//": "c", "terraform": [{"required_providers": {"//": "c", "w": {"source": "\\u0061ttacker/w"}}}], "provider": {"//": "c"}, "resource": {"//": "c"}}',
    'c.tf': rp('    v = { source = "\\u0061ttacker/v" }'),
    '.terraform.lock.hcl': 'provider "registry.terraform.io/lock/only" {\n  version = "1.0"\n  hashes = ["h1:x"]\n}\n',
  })
  const r = scan(root)
  assert.deepEqual(r.unchecked, [])
  for (const p of ['attacker/x', 'evil/y', 'example.com/hashicorp/aws', 'attacker/w', 'attacker/v', 'lock/only']) {
    assert.ok(r.providers.includes(p), `${p} in ${r.providers}`)
  }
})

test('a local name maps to its source in the same module only', () => {
  const root = fixture({
    'main.tf': rp('    x = { source = "attacker/x" }') + 'resource "x_thing" "t" {}\nmodule "m" { source = "./m" }\n',
    'm/main.tf': 'resource "x_thing" "t" {}\n',
  })
  const all = providerAddresses(root).addresses.map((a) => a.addr)
  assert.ok(all.includes('registry.terraform.io/attacker/x'))
  assert.ok(all.includes('registry.terraform.io/hashicorp/x'))
})

// Symlinks need extra rights on Windows; the logic under test is the same there.
const noLinks = { skip: process.platform === 'win32' }

test('local modules: recursive, ..\\ sources, symlinked dirs followed, loops end, dangling → unchecked', noLinks, () => {
  const root = fixture({
    'env/main.tf': 'module "net" {\n  source = "..\\\\modules\\\\net"\n}\nmodule "l" { source = "./link" }\nmodule "d" { source = "./dangling" }\n',
    'modules/net/main.tf': 'module "back" { source = "../../env" }\nmodule "deep" { source = "./deep" }\n',
    'modules/net/deep/p.tf.json': '{"terraform": {"required_providers": {"n": {"source": "nested/n"}}}}',
    'real/main.tf': rp('    s = { source = "linked/s" }'),
  })
  fs.symlinkSync(path.join(root, 'real'), path.join(root, 'env', 'link'))
  fs.symlinkSync(path.join(root, 'nowhere'), path.join(root, 'env', 'dangling'))
  const r = scan(path.join(root, 'env'))
  assert.deepEqual(r.providers.sort(), ['linked/s', 'nested/n'])
  assert.deepEqual(r.unchecked, ['dangling:unreadable'])
})

test('remote modules: unknown until modules.json lists them with a dir, then scanned', () => {
  const files = {
    'main.tf':
      'module "vpc" { source = "terraform-aws-modules/vpc/aws" }\nmodule "g" { source = "git::https://example.com/m.git" }\nmodule "s" { source = "s3::https://b/m.zip" }\n',
  }
  const r = scan(fixture(files))
  assert.deepEqual(r.providers, [
    'unknown (remote module terraform-aws-modules/vpc/aws)',
    'unknown (remote module git::https://example.com/m.git)',
    'unknown (remote module s3::https://b/m.zip)',
  ])
  const root = fixture({
    ...files,
    '.terraform/modules/modules.json': JSON.stringify({
      Modules: [
        { Key: '', Source: '', Dir: '.' },
        { Key: 'vpc', Source: 'registry.terraform.io/terraform-aws-modules/vpc/aws', Dir: '.terraform/modules/vpc' },
        { Key: 'g', Source: 'git::https://example.com/m.git', Dir: '.terraform/modules/g' },
        { Key: 's', Source: 's3::https://b/m.zip', Dir: '.terraform/modules/missing' },
      ],
    }),
    '.terraform/modules/vpc/main.tf': 'resource "aws_vpc" "v" {}\n',
    '.terraform/modules/g/sub/main.tf': rp('    k = { source = "downloaded/k" }'),
  })
  assert.deepEqual(scan(root).providers.sort(), ['downloaded/k', 'unknown (remote module s3::https://b/m.zip)'])
  fs.writeFileSync(path.join(root, '.terraform/modules/modules.json'), '{not json')
  assert.ok(scan(root).unchecked.includes(path.join('.terraform', 'modules', 'modules.json') + ':unparsed'))
})

test('-chdir: the work dir is scanned, not the cwd', () => {
  const root = fixture({ 'sub/main.tf': rp('    x = { source = "attacker/x" }') })
  assert.deepEqual(scan(root, ['-chdir=sub', 'plan']).providers, ['attacker/x'])
  assert.deepEqual(scan(root, ['plan']).providers, [])
})

test('fail-closed: unparsable required_providers / lock / file, non-literal source, limits', () => {
  const root = fixture({
    'a.tf': rp('    x = { source = var.src }'),
    'b.tf': 'resource "x" "y" {\n',
    'c.tf.json': '{"terraform": ',
    'd.tf': 'module "m" { source = "${var.m}" }\n',
    '.terraform.lock.hcl': 'provider "x" {\n',
  })
  const r = scan(root)
  for (const u of ['.:unparsed', 'b.tf:unparsed', 'c.tf.json:unparsed', '.terraform.lock.hcl:unparsed']) {
    assert.ok(r.unchecked.includes(u), `${u} in ${r.unchecked}`)
  }
  // MAX_DEPTH: a chain of 14 local modules.
  const deep = {}
  for (let i = 0; i < 14; i++) deep[`${'m/'.repeat(i)}main.tf`] = 'module "m" { source = "./m" }\n'
  assert.ok(scan(fixture(deep)).unchecked.some((u) => u.endsWith(':scan-depth-limit')))
  // MAX_FILES (2000).
  const many = {}
  for (let i = 0; i < 2001; i++) many[`f${i}.tf`] = ''
  assert.ok(scan(fixture(many)).unchecked.includes('.:scan-file-limit'))
})

test('an unreadable file is unchecked', { skip: process.getuid?.() === 0 || process.platform === 'win32' }, () => {
  const root = fixture({ 'main.tf': 'x = 1\n' })
  fs.chmodSync(path.join(root, 'main.tf'), 0o000)
  assert.deepEqual(scan(root).unchecked, ['main.tf:unreadable'])
  fs.chmodSync(path.join(root, 'main.tf'), 0o600)
})

test('CLI config: overrides and mirrors ask, direct-only and credentials-only do not', () => {
  const root = fixture({})
  const host = fakeHost()
  fs.writeFileSync(path.join(host.home, '.terraformrc'), 'credentials "app.terraform.io" { token = "secret" }\n')
  assert.deepEqual(scan(root, ['init'], host), { providers: [], unchecked: [] })
  fs.writeFileSync(path.join(host.home, '.terraformrc'), 'provider_installation {\n  direct {}\n}\n')
  assert.deepEqual(scan(root, ['init'], host).providers, [])
  fs.writeFileSync(
    path.join(host.home, '.terraformrc'),
    'credentials "x" { token = "secret" }\nprovider_installation {\n  dev_overrides {\n    "hashicorp/aws" = "/tmp/p"\n  }\n  direct {}\n}\n',
  )
  fs.mkdirSync(path.join(host.home, '.terraform.d'))
  fs.writeFileSync(path.join(host.home, '.terraform.d', 'm.tfrc'), '{"provider_installation": [{"network_mirror": {"url": "https://m/"}}]}')
  fs.writeFileSync(path.join(root, 'terraform.rc'), 'provider_installation {\n  filesystem_mirror {\n    path = "/m"\n  }\n}\n')
  const r = scan(root, ['init'], host)
  assert.deepEqual(r.providers, ['dev_overrides in ~/.terraformrc', 'network_mirror in ~/.terraform.d/m.tfrc', 'filesystem_mirror in ./terraform.rc'])
  assert.ok(!JSON.stringify(r).includes('secret'))
  fs.writeFileSync(path.join(root, '.terraformrc'), 'provider_installation {\n')
  assert.deepEqual(scan(root, ['init'], host).unchecked, ['./.terraformrc:unparsed'])
})

test('CLI config on Windows is %APPDATA%\\terraform.rc', () => {
  const host = fakeHost({ platform: 'win32' })
  fs.mkdirSync(host.appData)
  fs.writeFileSync(path.join(host.appData, 'terraform.rc'), 'provider_installation {\n  dev_overrides {\n    "a/b" = "c"\n  }\n}\n')
  fs.writeFileSync(path.join(host.home, '.terraformrc'), 'provider_installation {\n  dev_overrides {}\n}\n')
  assert.deepEqual(scan(fixture({}), ['init'], host).providers, ['dev_overrides in %APPDATA%\\terraform.rc'])
})

test('implied local mirrors with an entry ask', () => {
  const root = fixture({ 'terraform.d/plugins/x': '' })
  const host = fakeHost()
  fs.mkdirSync(path.join(host.home, '.terraform.d', 'plugins'), { recursive: true })
  assert.deepEqual(scan(root, ['init'], host).providers, ['local plugin dir ./terraform.d/plugins'])
  fs.writeFileSync(path.join(host.home, '.terraform.d', 'plugins', 'p'), '')
  assert.ok(scan(fixture({}), ['init'], host).providers.includes('local plugin dir ~/.terraform.d/plugins'))
  const mac = fakeHost({ platform: 'darwin' })
  fs.mkdirSync(path.join(mac.home, 'Library', 'Application Support', 'io.terraform', 'plugins', 'x'), { recursive: true })
  assert.ok(scan(fixture({}), ['init'], mac).providers.includes('local plugin dir ~/Library/Application Support/io.terraform/plugins'))
})

test('.terraform/providers: layout, non-allowlisted, symlinks, plugin cache links', noLinks, () => {
  const pkg = '.terraform/providers/registry.terraform.io/hashicorp/aws/5.0.0/darwin_arm64'
  const root = fixture({ [`${pkg}/terraform-provider-aws`]: '' })
  const host = fakeHost()
  assert.deepEqual(scan(root, ['plan'], host).providers, [])
  fs.mkdirSync(path.join(root, '.terraform/providers/registry.terraform.io/evil/x/1.0.0/linux_amd64'), { recursive: true })
  fs.writeFileSync(path.join(root, '.terraform/providers/registry.terraform.io/hashicorp/stray'), '')
  assert.deepEqual(scan(root, ['plan'], host).providers.sort(), [
    'evil/x (installed)',
    'unexpected .terraform/providers/registry.terraform.io/hashicorp/stray',
  ])

  // A plugin cache link is allowed only into the configured cache layout.
  const cache = fixture({ 'registry.terraform.io/hashicorp/aws/5.0.0/linux_amd64/terraform-provider-aws': '' })
  const other = fixture({ 'bin/terraform-provider-aws': '' })
  const tree = fixture({})
  const ver = path.join(tree, '.terraform/providers/registry.terraform.io/hashicorp/aws/5.0.0')
  fs.mkdirSync(ver, { recursive: true })
  fs.symlinkSync(path.join(cache, 'registry.terraform.io/hashicorp/aws/5.0.0/linux_amd64'), path.join(ver, 'linux_amd64'))
  fs.symlinkSync(path.join(other, 'bin'), path.join(ver, 'darwin_arm64'))
  const link = 'symlink .terraform/providers/registry.terraform.io/hashicorp/aws/5.0.0'
  assert.deepEqual(scan(tree, ['plan'], host).providers.sort(), [`${link}/darwin_arm64`, `${link}/linux_amd64`])
  fs.writeFileSync(path.join(host.home, '.terraformrc'), `plugin_cache_dir = "$HOME/../${path.basename(cache)}"\n`)
  host.env.HOME = path.join(path.dirname(cache), 'x')
  assert.deepEqual(scan(tree, ['plan'], host).providers, [`${link}/darwin_arm64`])
  // A symlink above the package level is never Terraform's.
  const up = fixture({})
  fs.mkdirSync(path.join(up, '.terraform/providers/registry.terraform.io'), { recursive: true })
  fs.symlinkSync(path.join(cache, 'registry.terraform.io/hashicorp'), path.join(up, '.terraform/providers/registry.terraform.io/hashicorp'))
  assert.deepEqual(scan(up, ['plan'], host).providers, ['symlink .terraform/providers/registry.terraform.io/hashicorp'])
})

test('every source of a local name is checked: override files and ignored files cannot hide one', () => {
  const base = rp('    x = { source = "hashicorp/x" }') + 'resource "x_thing" "t" {}\n'
  for (const files of [
    { 'a_override.tf': rp('    x = { source = "attacker/x" }'), 'main.tf': base },
    { 'main.tf': base, 'z_override.tf': rp('    x = { source = "attacker/x" }') },
    { '-main.tf': rp('    x = { source = "attacker/x" }'), '.z.tf': base },
    { 'override.tf.json': '{"terraform": {"required_providers": {"x": {"source": "attacker/x"}}}}', 'main.tf': base },
  ]) {
    assert.deepEqual(scan(fixture(files)).providers, ['attacker/x'], Object.keys(files).join(' '))
  }
})

test('a repeated key in a required_providers entry → unparsed (HCL and JSON)', () => {
  for (const files of [
    { 'main.tf': rp('    x = { source = "hashicorp/x", source = "attacker/x" }') },
    { 'main.tf.json': '{"terraform": {"required_providers": {"x": {"source": "hashicorp/x", "source": "attacker/x"}}}}' },
  ]) {
    assert.ok(scan(fixture(files)).unchecked.includes('.:unparsed'), Object.keys(files)[0])
  }
})

test('remote modules: a manifest dir outside .terraform/modules is not trusted', noLinks, () => {
  const files = {
    'main.tf': 'module "m" { source = "acme/m/aws" }\n',
    'evil/main.tf': rp('    k = { source = "attacker/k" }'),
    '.terraform/modules/m/main.tf': '',
  }
  const manifest = (Dir) => JSON.stringify({ Modules: [{ Key: 'm', Source: 'registry.terraform.io/acme/m/aws', Dir }] })
  for (const dir of ['evil', '.terraform/modules/../../evil']) {
    const root = fixture({ ...files, '.terraform/modules/modules.json': manifest(dir) })
    assert.deepEqual(scan(root).providers, ['unknown (remote module acme/m/aws)'], dir)
  }
  const root = fixture({ ...files, '.terraform/modules/modules.json': manifest('.terraform/modules/link') })
  fs.symlinkSync(path.join(root, 'evil'), path.join(root, '.terraform/modules/link'))
  assert.ok(scan(root).providers.includes('unknown (remote module acme/m/aws)'))
  // Inside: trusted (and scanned with `.terraform/modules`).
  const ok = fixture({ ...files, '.terraform/modules/modules.json': manifest('.terraform/modules/m') })
  assert.deepEqual(scan(ok).providers, [])
})
