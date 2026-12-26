import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

const linux = { skip: process.platform !== 'linux' };
const bytes = 'synthetic exact server archive\n';
const sha1 = createHash('sha1').update(bytes).digest('hex');
const manifest = 'https://piston-meta.mojang.com/mc/game/version_manifest_v2.json';
const version = 'https://vm-fixture.invalid/26.4.json';
const archive = 'https://vm-fixture.invalid/server.jar';

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'vm setup '));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const file = name => join(root, name);
  mkdirSync(file('scripts'));
  mkdirSync(file('bin'));
  copyFileSync(new URL('./vm-setup.sh', import.meta.url), file('scripts/vm-setup.sh'));
  const fake = (cmd, body) => writeFileSync(file('bin/' + cmd), '#!/usr/bin/env bash\n' + body + '\n', { mode: 0o755 });
  for (const cmd of ['cc', 'node', 'perf', 'unzip', 'cargo', 'pwsh']) fake(cmd, 'exit 94');
  for (const cmd of ['apt-get', 'sudo', 'sh']) fake(cmd, 'exit 95');
  fake('git', '[[ $* = "submodule update --init --recursive --depth 1" ]]');
  fake('mv', '[ "$FIXTURE_MODE" != publish ] || exit 96; exec /usr/bin/mv "$@"');
  const manifestBody = JSON.stringify({ versions: [{ id: '26.4.1', url: version }] });
  const versionBody = JSON.stringify({ downloads: { server: { url: archive, sha1 } } });
  writeFileSync(file('server-payload'), bytes);
  fake('curl', [
    'set -eu',
    'output=',
    'url=',
    'while (($#)); do',
    '  case "$1" in',
    '    --retry) shift ;;',
    '    -o) shift; output=$1 ;;',
    '    https://*) url=$1 ;;',
    '    -fsSL) ;;',
    '    *) exit 90 ;;',
    '  esac',
    '  shift',
    'done',
    'printf "%s\\n" "$url" >> "$FIXTURE_ROOT/requests"',
    'case "$url" in',
    '  ' + manifest + ') printf "%s" \'' + manifestBody + '\' ;;',
    '  ' + version + ')',
    '    if [ "$FIXTURE_MODE" = metadata ]; then printf "{}"; else printf "%s" \'' + versionBody + '\'; fi ;;',
    '  ' + archive + ')',
    '    [ -n "$output" ] || exit 91',
    '    case "$FIXTURE_MODE" in',
    '      interrupted) printf partial > "$output"; exit 18 ;;',
    '      wrong) printf wrong > "$output" ;;',
    '      clean|publish) cat "$FIXTURE_ROOT/server-payload" > "$output" ;;',
    '      *) exit 92 ;;',
    '    esac ;;',
    '  *) exit 93 ;;',
    'esac',
  ].join('\n'));
  function run(mode = 'clean') {
    const result = spawnSync('bash', ['scripts/vm-setup.sh'], {
      cwd: root, encoding: 'utf8', timeout: 8_000, env: {
        ...process.env, PATH: file('bin') + ':' + process.env.PATH,
        HOME: root, FIXTURE_ROOT: root, FIXTURE_MODE: mode,
        BASH_ENV: '',
      },
    });
    assert.ifError(result.error);
    return result;
  }
  const requests = () => existsSync(file('requests'))
    ? readFileSync(file('requests'), 'utf8').trimEnd().split('\n') : [];
  return { file, run, requests };
}

test('vm setup exports a complete cached server and does not download again on reuse', linux, t => {
  const { file, run, requests } = fixture(t);
  const first = run();
  assert.equal(first.status, 0, first.stderr);
  assert.match(first.stdout, /ready: source cache\/vm-env\.sh/);
  assert.equal(readFileSync(file('cache/mc-26.4.1/server.jar'), 'utf8'), bytes);
  assert.deepEqual(readdirSync(file('cache/mc-26.4.1')), ['server.jar']);
  assert.match(readFileSync(file('cache/vm-env.sh'), 'utf8'), /PUMPKIN_MINECRAFT_SERVER_JAR=/);
  assert.deepEqual(requests(), [manifest, version, archive]);

  const second = run('wrong');
  assert.equal(second.status, 0, second.stderr);
  assert.equal(readFileSync(file('cache/mc-26.4.1/server.jar'), 'utf8'), bytes);
  assert.deepEqual(requests(), [manifest, version, archive]);
});

for (const [mode, description] of [['wrong', 'incorrect'], ['interrupted', 'interrupted']]) {
  test(`vm setup leaves no ready archive after ${description} fresh download and retries`, linux, t => {
    const { file, run, requests } = fixture(t);
    const failure = run(mode);
    assert.notEqual(failure.status, 0, failure.stdout);
    assert.doesNotMatch(failure.stdout, /ready: source cache\/vm-env\.sh/);
    assert.equal(existsSync(file('cache/vm-env.sh')), false);
    assert.deepEqual(readdirSync(file('cache/mc-26.4.1')), []);
    assert.deepEqual(requests(), [manifest, version, archive]);

    const retry = run();
    assert.equal(retry.status, 0, retry.stderr);
    assert.match(retry.stdout, /ready: source cache\/vm-env\.sh/);
    assert.deepEqual(readdirSync(file('cache/mc-26.4.1')), ['server.jar']);
    assert.equal(readFileSync(file('cache/mc-26.4.1/server.jar'), 'utf8'), bytes);
    assert.deepEqual(requests(), [manifest, version, archive, manifest, version, archive]);
  });
}

test('vm setup rejection before a download does not leave an archive or export', linux, t => {
  const { file, run, requests } = fixture(t);
  const failed = run('metadata');
  assert.notEqual(failed.status, 0);
  assert.doesNotMatch(failed.stdout, /ready: source cache\/vm-env\.sh/);
  assert.equal(existsSync(file('cache/vm-env.sh')), false);
  assert.deepEqual(readdirSync(file('cache/mc-26.4.1')), []);
  assert.deepEqual(requests(), [manifest, version]);
});

test('vm setup cleans a verified staging file when publication fails', linux, t => {
  const { file, run, requests } = fixture(t);
  const failed = run('publish');
  assert.equal(failed.status, 96);
  assert.doesNotMatch(failed.stdout, /ready: source cache\/vm-env\.sh/);
  assert.equal(existsSync(file('cache/vm-env.sh')), false);
  assert.deepEqual(readdirSync(file('cache/mc-26.4.1')), []);
  assert.deepEqual(requests(), [manifest, version, archive]);
});
