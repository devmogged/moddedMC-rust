import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { changedPaths, classify } from './ci-changes.mjs';

const none = { root: false, engine: false, app: false, client_java: false };
const root = { ...none, root: true };
const engine = { ...none, engine: true };
const app = { ...none, app: true };
const client = { ...none, client_java: true };
const native = { ...none, root: true, engine: true, app: true };
const all = { ...native, client_java: true };

test('documentation and unrelated GitHub automation skip all workspaces', () => {
  assert.deepEqual(classify(['README.md', 'docs/guide.txt', 'mods/example/README.md', 'api/README.md', '.github/ISSUE_TEMPLATE/bug.yml', '.github/workflows/labels.yml']), none);
  assert.deepEqual(classify([]), none);
});

test('root workspace paths select root', () => {
  for (const path of ['mods/foo/src/lib.rs', 'host/src/lib.rs', 'recompiler/fabric-host/Cargo.toml', 'agent/src/main.rs', 'packer/src/lib.rs', 'Cargo.lock', 'scripts/check.ps1']) {
    assert.deepEqual(classify([path]), root, path);
  }
});

test('desktop app paths select app', () => {
  for (const path of ['app/src-tauri/src/main.rs', 'app/src-tauri/Cargo.lock', 'app/src/tabs/servers/ConsolePanel.tsx', 'app/package.json']) {
    assert.deepEqual(classify([path]), app, path);
  }
});

test('engine and submodule changes select engine', () => {
  for (const path of ['engine/pumpkin', 'engine/Cargo.lock', 'engine/moddedmc-host/src/lib.rs', 'patches/fix.patch']) {
    assert.deepEqual(classify([path]), engine, path);
  }
});

test('Java source and wrapper changes select the client check', () => {
  for (const path of ['companion/src/main/java/Test.java', 'companion/gradle/wrapper/gradle-wrapper.properties', 'client-testkit/build.gradle', 'client-testkit/src/test/java/Test.java']) {
    assert.deepEqual(classify([path]), client, path);
  }
  for (const path of ['engine/moddedmc-host/src/companion.rs', 'engine/moddedmc-host/src/companion/protocol.rs', 'engine/moddedmc-host/src/content_pack.rs']) {
    assert.deepEqual(classify([path]), { ...engine, client_java: true }, path);
  }
  assert.deepEqual(classify(['api/src/abi.rs']), all);
  assert.deepEqual(classify(['tests/unknown.txt', 'companion/build.gradle']), all);
  assert.deepEqual(classify(['companion/build.gradle', 'tests/unknown.txt']), all);
});

test('host resource-pack modules select the gated headless Java check without expanding unrelated paths', () => {
  const pack = 'engine/moddedmc-host/src/content_pack';
  const engineAndClient = { ...engine, client_java: true };
  for (const name of ['download.rs', 'archive.rs', 'snapshot.rs']) {
    assert.deepEqual(classify([`${pack}/${name}`]), engineAndClient, name);
  }
  // Preserve the exact archive-plus-snapshot file set from PR #3412 as a separate case.
  assert.deepEqual(classify([`${pack}/archive.rs`, `${pack}/snapshot.rs`]), engineAndClient);
  assert.deepEqual(classify([`${pack}_backup.rs`, `${pack}aging/writer.rs`]), engine);
  assert.deepEqual(classify([`${pack}/README.md`]), none);
});

test('unknown paths retain native checks without enabling Java', () => {
  for (const path of ['Cargo.toml', 'rust-toolchain.toml', '.cargo/config.toml', 'tests/unknown.txt', '.gitmodules']) {
    assert.deepEqual(classify([path]), native, path);
  }
  assert.deepEqual(classify(['mods/foo/src/lib.rs', 'engine/pumpkin']), { ...root, engine: true });
});

test('CI edits and undiffable refs select every check', () => {
  for (const path of ['.github/workflows/ci.yml', '.github/scripts/ci-changes.mjs', '.github/scripts/ci-changes.test.mjs']) {
    assert.deepEqual(classify([path]), all, path);
  }
  assert.deepEqual(classify(null), all);
});

test('a push covers every commit since the last passing one', () => {
  const dir = mkdtempSync(join(tmpdir(), 'ci-changes-'));
  const cwd = process.cwd();
  const git = (...args) => execFileSync('git', ['-c', 'user.name=ci', '-c', 'user.email=ci@example.com', ...args], { cwd: dir, encoding: 'utf8' }).trim();
  try {
    git('init', '-q');
    writeFileSync(join(dir, 'README.md'), 'a');
    git('add', '.');
    git('commit', '-qm', 'a');
    const base = git('rev-parse', 'HEAD');
    mkdirSync(join(dir, 'engine'));
    writeFileSync(join(dir, 'engine', 'Cargo.lock'), 'b');
    git('add', '.');
    git('commit', '-qm', 'engine');
    writeFileSync(join(dir, 'README.md'), 'c');
    git('commit', '-qam', 'docs');
    process.chdir(dir);
    // The README push replaced the engine push's run, so the engine still has to be checked.
    assert.deepEqual(classify(changedPaths(undefined, base)), engine);
    assert.deepEqual(classify(changedPaths(undefined, git('rev-parse', 'HEAD~1'))), none);
    assert.throws(() => changedPaths(undefined, 'HEAD~1'), /invalid base commit/);
  } finally {
    process.chdir(cwd);
    rmSync(dir, { recursive: true, force: true });
  }
});
