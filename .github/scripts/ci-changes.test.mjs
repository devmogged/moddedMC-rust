import { test } from 'node:test';
import assert from 'node:assert/strict';
import { classify } from './ci-changes.mjs';

const neither = { root: false, engine: false };
const root = { root: true, engine: false };
const engine = { root: false, engine: true };
const both = { root: true, engine: true };

test('documentation and unrelated GitHub automation skip both workspaces', () => {
  assert.deepEqual(classify(['README.md', 'docs/guide.txt', 'mods/example/README.md', 'api/README.md', '.github/ISSUE_TEMPLATE/bug.yml', '.github/workflows/labels.yml']), neither);
  assert.deepEqual(classify([]), neither);
});

test('root workspace paths select root', () => {
  for (const path of ['mods/foo/src/lib.rs', 'host/src/lib.rs', 'recompiler/fabric-host/Cargo.toml', 'agent/src/main.rs', 'packer/src/lib.rs', 'app/src-tauri/src/main.rs', 'Cargo.lock', 'scripts/check.ps1']) {
    assert.deepEqual(classify([path]), root, path);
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
  assert.deepEqual(classify(['mods/foo/src/lib.rs', 'engine/pumpkin']), both);
});
