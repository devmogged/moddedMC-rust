import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  rmSync, symlinkSync, writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

const linux = { skip: process.platform !== 'linux' };
const programs = ['pack-dev', 'moddedmc-bot'];
const members = [...programs, 'commit.txt'];

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'vm binaries '));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const file = name => join(root, name);
  const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim();
  git('init', '-q');
  git('config', 'user.name', 'Test');
  git('config', 'user.email', 'test@example.invalid');
  mkdirSync(file('scripts'));
  copyFileSync(new URL('./vm-binaries.sh', import.meta.url), file('scripts/vm-binaries.sh'));
  writeFileSync(file('Cargo.toml'), 'first');
  git('add', 'Cargo.toml');
  git('commit', '-qm', 'engine input');
  const commit = git('rev-parse', 'HEAD');
  git('commit', '-q', '--allow-empty', '-m', 'same build inputs');
  mkdirSync(file('bundle'));
  for (const program of programs) writeFileSync(file('bundle/' + program), program, { mode: 0o755 });
  writeFileSync(file('bundle/commit.txt'), commit + '\n');
  const name = 'linux-x86_64-' + commit + '.tar.gz';
  const url = 'https://github.com/devmogged/moddedMC-rust/releases/download/linux-binaries/' + name;
  // Exercise the public CLI without making any network request.
  writeFileSync(file('curl'), [
    '#!/usr/bin/env bash',
    'for url; do :; done',
    'case "$VM_BUNDLE_STALL:$url" in',
    '  metadata:https://api.github.com/repos/devmogged/moddedMC-rust/releases/tags/linux-binaries) exec sleep 2 ;;',
    '  archive:' + url + ') printf partial; exec sleep 2 ;;',
    'esac',
    'case "$url" in',
    '  https://api.github.com/repos/devmogged/moddedMC-rust/releases/tags/linux-binaries) cat "$VM_BUNDLE_TEST_ROOT/release.json" ;;',
    '  ' + url + ') cat "$VM_BUNDLE_TEST_ROOT/archive.tgz" ;;',
    '  *) exit 22 ;;',
    'esac',
  ].join('\n'), { mode: 0o755 });
  function run(names = members, edit = () => {}, env = {}, checkout = root) {
    execFileSync('tar', ['-czf', 'archive.tgz', '-C', 'bundle', ...names], { cwd: root });
    const data = readFileSync(file('archive.tgz'));
    const asset = { name, state: 'uploaded', browser_download_url: url, size: data.length,
      digest: 'sha256:' + createHash('sha256').update(data).digest('hex') };
    const release = { tag_name: 'linux-binaries', draft: false, assets: [asset] };
    edit(release, asset);
    writeFileSync(file('release.json'), JSON.stringify(release));
    const output = checkout === root ? 'cache/output dir' : file('cache/output dir');
    return spawnSync('bash', ['scripts/vm-binaries.sh', 'HEAD', output], {
      cwd: checkout, encoding: 'utf8', env: {
        ...process.env, VM_BUNDLE_STALL: '', ...env, VM_BUNDLE_TEST_ROOT: root,
        PATH: root + ':' + process.env.PATH,
      },
    });
  }
  function shallow(exact) {
    const checkout = file('shallow checkout');
    const args = ['clone', '-q', '--no-local', '--depth=1'];
    if (exact) {
      git('branch', 'retained-release', commit);
      args.push('--branch', 'retained-release');
    }
    // The production script is tracked in a real checkout. Stage the same code
    // in this fixture clone so the test varies only the candidate input graph.
    git(...args, root, checkout);
    mkdirSync(join(checkout, 'scripts'));
    copyFileSync(file('scripts/vm-binaries.sh'), join(checkout, 'scripts/vm-binaries.sh'));
    return checkout;
  }
  return { run, file, commit, shallow };
}

test('a mod-only commit can use the complete matching executable pair', linux, t => {
  const { run, file, commit } = fixture(t);
  for (let i = 0; i < 2; i++) {
    const result = run();
    assert.equal(result.status, 0, result.stderr);
    const out = file('cache/output dir');
    assert.deepEqual(readdirSync(out).sort(), [...members].sort());
    assert.equal(readFileSync(join(out, 'commit.txt'), 'utf8'), commit + '\n');
    for (const program of programs) assert.equal(readFileSync(join(out, program), 'utf8'), program);
  }
});

test('invalid downloads do not mix new files into an existing pair', linux, t => {
  const { run, file } = fixture(t);
  const out = file('cache/output dir');
  mkdirSync(out, { recursive: true });
  for (const name of members) writeFileSync(join(out, name), 'prior ' + name);
  function reject(...args) {
    const result = run(...args);
    assert.equal(result.status, 1, result.stderr);
    for (const name of members) assert.equal(readFileSync(join(out, name), 'utf8'), 'prior ' + name);
    assert.deepEqual(readdirSync(file('cache')), ['output dir']);
  }
  reject(members, release => { release.tag_name = 'wrong'; });
  reject(members, release => { release.draft = true; });
  reject(members, (release, asset) => { asset.browser_download_url += '.old'; });
  reject(members, (release, asset) => { asset.state = 'open'; });
  reject(members, (release, asset) => { delete asset.digest; });
  reject(members, (release, asset) => { asset.digest = 'sha256:' + '0'.repeat(64); });
  reject(members, (release, asset) => { asset.size++; });
  reject(members, (release, asset) => { release.assets.push(asset); });
  reject(['pack-dev', 'commit.txt']);
  reject([...members, 'pack-dev']);
  writeFileSync(file('bundle/extra'), 'extra');
  reject([...members, 'extra']);
  writeFileSync(file('bundle/commit.txt'), '0'.repeat(40) + '\n');
  reject();
});

test('only nonempty, executable, regular programs are accepted', linux, t => {
  const { run, file } = fixture(t);
  const bot = file('bundle/moddedmc-bot');
  chmodSync(bot, 0o644);
  assert.equal(run().status, 1);
  chmodSync(bot, 0o755);
  writeFileSync(bot, '');
  assert.equal(run().status, 1);
  rmSync(bot);
  symlinkSync('pack-dev', bot);
  assert.equal(run().status, 1);
});

test('a symlink at the output cannot redirect or partially replace a pair', linux, t => {
  const { run, file } = fixture(t);
  const out = file('cache/output dir');
  mkdirSync(out, { recursive: true });
  writeFileSync(file('other'), 'untouched');
  writeFileSync(join(out, 'pack-dev'), 'prior server');
  writeFileSync(join(out, 'commit.txt'), 'prior revision');
  symlinkSync(file('other'), join(out, 'moddedmc-bot'));
  assert.equal(run().status, 1);
  assert.equal(readFileSync(file('other'), 'utf8'), 'untouched');
  assert.equal(readFileSync(join(out, 'pack-dev'), 'utf8'), 'prior server');
  assert.equal(readFileSync(join(out, 'commit.txt'), 'utf8'), 'prior revision');
  assert.deepEqual(readdirSync(out).sort(), [...members].sort());
});

// Keep real GNU timeout cancellation, but shorten the two budgets only in this
// fixture. The launcher cannot wait indefinitely if curl stops making progress.
test('stalled release metadata or archive has a bounded failure and preserves the last pair', linux, t => {
  const { run, file } = fixture(t);
  const realTimeout = execFileSync('sh', ['-c', 'command -v timeout'], { encoding: 'utf8' }).trim();
  writeFileSync(file('timeout'), [
    '#!/usr/bin/env bash',
    'printf "%s %s\\n" "$1" "$2" >> timeout.log',
    'shift 2',
    'exec "$VM_BUNDLE_REAL_TIMEOUT" --kill-after=0.1s 0.5s "$@"',
  ].join('\n'), { mode: 0o755 });
  const out = file('cache/output dir');
  mkdirSync(out, { recursive: true });
  for (const name of members) writeFileSync(join(out, name), 'prior ' + name);
  const env = { VM_BUNDLE_REAL_TIMEOUT: realTimeout };

  const metadata = run(members, undefined, { ...env, VM_BUNDLE_STALL: 'metadata' });
  assert.equal(metadata.status, 1, metadata.stderr);
  assert.match(metadata.stderr, /release metadata timed out \(45s network limit\)/);
  assert.equal(readFileSync(file('timeout.log'), 'utf8'), '--kill-after=5s 45s\n');
  for (const name of members) assert.equal(readFileSync(join(out, name), 'utf8'), 'prior ' + name);

  const archive = run(members, undefined, { ...env, VM_BUNDLE_STALL: 'archive' });
  assert.equal(archive.status, 1, archive.stderr);
  assert.match(archive.stderr, /archive download timed out \(120s network limit\)/);
  assert.equal(readFileSync(file('timeout.log'), 'utf8'),
    '--kill-after=5s 45s\n--kill-after=5s 45s\n--kill-after=5s 120s\n');
  for (const name of members) assert.equal(readFileSync(join(out, name), 'utf8'), 'prior ' + name);
  assert.deepEqual(readdirSync(out).sort(), [...members].sort());
});

test('an exact shallow release works without an available Git remote', linux, t => {
  const { run, file, commit, shallow } = fixture(t);
  const checkout = shallow(true);
  const git = (...args) => execFileSync('git', args, { cwd: checkout, encoding: 'utf8' }).trim();
  git('remote', 'set-url', 'origin', file('offline Git origin'));
  assert.equal(git('rev-parse', '--is-shallow-repository'), 'true');
  const result = run(members, undefined, {}, checkout);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(git('rev-parse', '--is-shallow-repository'), 'true', 'should not fetch history');
  assert.equal(readFileSync(file('cache/output dir/commit.txt'), 'utf8'), commit + '\n');
});

test('an actual shallow asset miss can resolve to a verified equivalent ancestor', linux, t => {
  const { run, file, commit, shallow } = fixture(t);
  const checkout = shallow(false);
  const git = (...args) => execFileSync('git', args, { cwd: checkout, encoding: 'utf8' }).trim();
  assert.notEqual(git('rev-parse', 'HEAD'), commit);
  assert.equal(git('rev-parse', '--is-shallow-repository'), 'true');
  const result = run(members, undefined, {}, checkout);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(git('rev-parse', '--is-shallow-repository'), 'false');
  assert.equal(readFileSync(file('cache/output dir/commit.txt'), 'utf8'), commit + '\n');
});

test('a shallow candidate with invalid provenance fails without trying its Git remote', linux, t => {
  const { run, file, shallow } = fixture(t);
  const checkout = shallow(true);
  execFileSync('git', ['remote', 'set-url', 'origin', file('offline Git origin')], { cwd: checkout });
  const result = run(members, (_, asset) => { delete asset.digest; }, {}, checkout);
  assert.equal(result.status, 1, result.stderr);
  assert.match(result.stderr, /missing or invalid release metadata/);
  assert.doesNotMatch(result.stderr, /shallow history fetch|Could not read from remote/);
});

test('a changed shallow build input cannot use an older verified bundle', linux, t => {
  const { run, file, commit, shallow } = fixture(t);
  writeFileSync(file('Cargo.toml'), 'changed engine input');
  execFileSync('git', ['add', 'Cargo.toml'], { cwd: file('.') });
  execFileSync('git', ['commit', '-qm', 'changed build input'], { cwd: file('.') });
  const checkout = shallow(false);
  const actualHistory = run(members, undefined, {}, checkout);
  assert.equal(actualHistory.status, 1, actualHistory.stderr);
  assert.match(actualHistory.stderr, /matching release asset not found/);

  // Exercise the source identity check even if a candidate lookup produces a
  // different commit that really does have a valid, digest-matching bundle.
  const realGit = execFileSync('sh', ['-c', 'command -v git'], { encoding: 'utf8' }).trim();
  writeFileSync(file('git'), [
    '#!/usr/bin/env bash',
    'if [[ "$1" == log ]]; then printf "%s\\n" "$VM_BUNDLE_OTHER_COMMIT"; exit; fi',
    'exec "$VM_BUNDLE_REAL_GIT" "$@"',
  ].join('\n'), { mode: 0o755 });
  const wrongCandidate = run(members, undefined,
    { VM_BUNDLE_OTHER_COMMIT: commit, VM_BUNDLE_REAL_GIT: realGit }, checkout);
  assert.equal(wrongCandidate.status, 1, wrongCandidate.stderr);
  assert.match(wrongCandidate.stderr, /published build inputs differ/);
  assert.throws(() => readFileSync(file('cache/output dir/commit.txt')));
});

test('a genuine shallow miss with unavailable history keeps the old pair', linux, t => {
  const { run, file, shallow } = fixture(t);
  const checkout = shallow(false);
  execFileSync('git', ['remote', 'set-url', 'origin', file('offline Git origin')], { cwd: checkout });
  const out = file('cache/output dir');
  mkdirSync(out, { recursive: true });
  for (const name of members) writeFileSync(join(out, name), 'prior ' + name);
  const result = run(members, undefined, {}, checkout);
  assert.equal(result.status, 1, result.stderr);
  assert.match(result.stderr, /shallow history fetch failed/);
  for (const name of members) assert.equal(readFileSync(join(out, name), 'utf8'), 'prior ' + name);
  assert.deepEqual(readdirSync(out).sort(), [...members].sort());
});
