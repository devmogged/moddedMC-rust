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

test('reviewed pure importer tools select the always-on Scripts checks, not native workspaces', () => {
  // Exact existing tool and test paths. Keep the future/unknown cases below
  // outside this list; native jobs must never be skipped by a filename guess.
  const reviewed = [
    'CompareMethods.java', 'ReadPortHooks.java', 'ReadRegistrations.java', 'ReadStructureRefs.java',
    'colab_bootstrap.py', 'fast_scenario.py',
    'importer_cohort.py', 'mmc_port.py', 'modal_proxy.py', 'modal_worker.py',
    'port_audit.py', 'port_backends.py', 'port_batch.py', 'port_blocks.py',
    'port_capacity.py', 'port_classfile.py', 'port_clients.py', 'port_context.py',
    'port_crafting.py', 'port_curios.py', 'port_delta.py', 'port_diets.py',
    'port_effects.py', 'port_entities.py', 'port_factories.py',
    'port_factory_block_entities.py', 'port_factory_components.py',
    'port_factory_receivers.py', 'port_failure.py', 'port_goals.py',
    'port_hooks.py', 'port_item_profiles.py', 'port_items.py', 'port_jar.py',
    'port_lanes.py', 'port_layouts.py', 'port_mob_sounds.py', 'port_modules.py',
    'port_native.py', 'port_plan.py', 'port_preflight.py', 'port_queue.py',
    'port_recipe_shapes.py', 'port_recipes.py', 'port_recovery.py',
    'port_registrate.py', 'port_settings.py', 'port_settings_provider.py',
    'port_state_models.py', 'port_stock_inputs.py',
    'port_structures.py', 'port_sweep.py', 'port_tags.py', 'port_tempt.py',
    'port_test_fixture.py', 'port_unlocks.py', 'port_warm_pool.py',
    'run_port_tests.py', 'test_colab_bootstrap.py', 'test_port_clients.py',
    'test_port_entities.py', 'test_port_fast_scenario.py', 'test_port_hooks.py',
    'test_port_item_profiles.py', 'test_port_jar.py', 'test_port_layouts.py',
    'test_port_mob_sounds.py', 'test_port_modal_proxy.py', 'test_port_modules.py',
    'test_port_preflight.py', 'test_port_queue.py', 'test_port_settings.py',
    'test_port_settings_provider.py', 'test_port_state_models.py',
    'test_port_stock_inputs.py', 'test_port_structures.py', 'test_port_warm_pool.py',
  ].map(name => 'scripts/' + name);
  for (const path of reviewed) assert.deepEqual(classify([path]), none, path);
  assert.deepEqual(classify(reviewed), none);
  assert.deepEqual(classify(new Set(reviewed)), none);
  assert.deepEqual(classify([...reviewed, 'docs/PORT-IMPORT.md', 'README.md']), none);
});

test('mixed importer changes retain the original conservative native checks', () => {
  const importer = 'scripts/port_classfile.py';
  for (const [path, expected] of [
    ['mods/create/src/release_block_defaults.rs', native],
    ['mods/create/module-lock.json', native],
    ['mods/create/resources/data/create/recipe/test.json', native],
    ['engine/pumpkin', native],
    ['engine/moddedmc-host/src/content_pack.rs', all],
    ['app/src-tauri/build.rs', native],
    ['companion/src/main/java/Test.java', all],
    ['api/src/abi.rs', all],
    ['scripts/check.ps1', native],
    ['scripts/pack-mod.ps1', native],
    ['scripts/scenario.ps1', native],
    ['scripts/port_checks.py', native],
    ['Cargo.toml', native],
    ['.cargo/config.toml', native],
    ['shared/block-components/src/lib.rs', native],
    ['rust-toolchain.toml', native],
    ['.github/workflows/ci.yml', all],
    ['.github/scripts/ci-changes.mjs', all],
    ['.github/scripts/engine-test-packages.sh', all],
    ['.github/workflows/labels.yml', native],
    ['scripts/port_unreviewed_future.py', native],
    ['scripts/test_port_unreviewed_future.py', native],
    ['scripts/ReadRegistrations.java.bak', native],
    ['scripts/port_classfile.py~', native],
    ['scripts/port_blocks.rs.in', native],
    ['scripts/unknown_build_helper.py', native],
  ]) {
    assert.deepEqual(classify([importer, path]), expected, path);
    assert.deepEqual(classify([path, importer]), expected, path);
  }
});

test('exact CI cache inputs exercise their Rust callers without unrelated Java checks', () => {
  for (const [path, expected] of [
    ['.github/scripts/ci-cache-helper.py', native],
    ['.github/scripts/prep-pumpkin-datapack.py', engine],
    ['.github/scripts/test-ci-cache-helper.py', engine],
  ]) {
    assert.deepEqual(classify([path]), expected, path);
    assert.deepEqual(classify([path, 'companion/src/main/java/Test.java']), { ...expected, client_java: true }, path);
  }
  assert.deepEqual(classify(['.github/scripts/ci-cache-helper.py.bak']), none);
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
  for (const path of ['.github/workflows/ci.yml', '.github/scripts/ci-changes.mjs', '.github/scripts/ci-changes.test.mjs', '.github/scripts/engine-test-packages.sh']) {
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
