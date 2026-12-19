import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { changedPaths, classify } from './ci-changes.mjs';

const neither = { root: false, engine: false, app: false };
const root = { root: true, engine: false, app: false };
const engine = { root: false, engine: true, app: false };
const app = { root: false, engine: false, app: true };
const both = { root: true, engine: true, app: true };

test('documentation and unrelated GitHub automation skip both workspaces', () => {
  assert.deepEqual(classify(['README.md', 'docs/guide.txt', 'mods/example/README.md', 'api/README.md', '.github/ISSUE_TEMPLATE/bug.yml', '.github/workflows/labels.yml']), neither);
  assert.deepEqual(classify([]), neither);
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

test('shared build inputs and unknown paths select both', () => {
  for (const path of ['api/src/abi.rs', 'Cargo.toml', 'rust-toolchain.toml', '.cargo/config.toml', '.github/workflows/ci.yml', '.github/scripts/ci-changes.mjs', '.github/scripts/ci-changes.test.mjs', 'tests/unknown.txt', '.gitmodules']) {
    assert.deepEqual(classify([path]), both, path);
  }
  assert.deepEqual(classify(null), both);
  assert.deepEqual(classify(['mods/foo/src/lib.rs', 'engine/pumpkin']), { root: true, engine: true, app: false });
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
    assert.deepEqual(classify(changedPaths(undefined, git('rev-parse', 'HEAD~1'))), neither);
    assert.throws(() => changedPaths(undefined, 'HEAD~1'), /invalid base commit/);
  } finally {
    process.chdir(cwd);
    rmSync(dir, { recursive: true, force: true });
  }
});
