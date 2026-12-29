import { execFileSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';

const nativeFull = () => ({ root: true, engine: true, app: true });
const full = () => ({ ...nativeFull(), client_java: true });

// Exact reviewed importer inputs are exercised by the unconditional Scripts job.
// They are not inputs of the native workspace CI build/test jobs. Keep this
// list explicit: a new tool, unknown path or mixed generated/native change retains the
// original conservative workspace checks. If a native build/test starts consuming
// one of these files, remove it in the change that adds the dependency.
const importerScriptInputs = new Set([
  'CompareMethods.java',
  'ReadPortHooks.java',
  'ReadRegistrations.java',
  'ReadStructureRefs.java',
  'colab_bootstrap.py',
  'fast_scenario.py',
  'importer_cohort.py',
  'mmc_port.py',
  'modal_proxy.py',
  'modal_worker.py',
  'port_audit.py',
  'port_backends.py',
  'port_batch.py',
  'port_blocks.py',
  'port_capacity.py',
  'port_classfile.py',
  'port_clients.py',
  'port_context.py',
  'port_crafting.py',
  'port_curios.py',
  'port_delta.py',
  'port_diets.py',
  'port_effects.py',
  'port_entities.py',
  'port_factories.py',
  'port_factory_block_entities.py',
  'port_factory_components.py',
  'port_factory_receivers.py',
  'port_failure.py',
  'port_goals.py',
  'port_hooks.py',
  'port_item_profiles.py',
  'port_items.py',
  'port_jar.py',
  'port_lanes.py',
  'port_layouts.py',
  'port_mob_sounds.py',
  'port_modules.py',
  'port_native.py',
  'port_plan.py',
  'port_preflight.py',
  'port_queue.py',
  'port_recipe_shapes.py',
  'port_recipes.py',
  'port_recovery.py',
  'port_registrate.py',
  'port_settings.py',
  'port_settings_provider.py',
  'port_state_models.py',
  'port_stock_inputs.py',
  'port_structures.py',
  'port_sweep.py',
  'port_tags.py',
  'port_tempt.py',
  'port_test_fixture.py',
  'port_unlocks.py',
  'port_warm_pool.py',
  'run_port_tests.py',
  'test_colab_bootstrap.py',
  'test_port_clients.py',
  'test_port_entities.py',
  'test_port_fast_scenario.py',
  'test_port_hooks.py',
  'test_port_item_profiles.py',
  'test_port_jar.py',
  'test_port_layouts.py',
  'test_port_mob_sounds.py',
  'test_port_modal_proxy.py',
  'test_port_modules.py',
  'test_port_preflight.py',
  'test_port_queue.py',
  'test_port_settings.py',
  'test_port_settings_provider.py',
  'test_port_state_models.py',
  'test_port_stock_inputs.py',
  'test_port_structures.py',
  'test_port_warm_pool.py',
].map(name => 'scripts/' + name));

export function classify(paths) {
  if (!paths) return full();
  const gates = { root: false, engine: false, app: false, client_java: false };
  const files = [...paths];
  // Only an entirely importer-tool/documentation change may take this narrow
  // route. A mixed change gets precisely the preexisting conservative result.
  const importerOnly = files.every(path => importerScriptInputs.has(path) ||
    /\.md$/i.test(path) || /^docs\//.test(path));
  for (const path of files) {
    // Changes to CI itself must exercise every workspace.
    if (/^\.github\/(scripts\/ci-changes\.|workflows\/ci\.yml$)/.test(path) ||
        path === '.github/scripts/engine-test-packages.sh') return full();
    // These Rust cache inputs affect actual compilation, not only the Scripts check.
    if (path === '.github/scripts/ci-cache-helper.py') {
      Object.assign(gates, nativeFull());
      continue;
    }
    if (path === '.github/scripts/prep-pumpkin-datapack.py' || path === '.github/scripts/test-ci-cache-helper.py') {
      gates.engine = true;
      continue;
    }
    if (/\.md$/i.test(path) || /^(docs\/|\.github\/)/.test(path)) continue;
    if (importerOnly && importerScriptInputs.has(path)) continue;
    if (/^(companion\/|client-testkit\/|api\/|engine\/moddedmc-host\/src\/(?:companion|content_pack)(?:\/|\.rs$))/.test(path)) {
      gates.client_java = true;
    }
    if (/^(companion\/|client-testkit\/)/.test(path)) continue;
    // Engine consumes api/, which inherits metadata from the root manifest.
    // Toolchain and Cargo configuration are shared as well.
    if (/^(api\/|\.cargo\/|Cargo\.toml$|rust-toolchain\.toml$)/.test(path)) {
      Object.assign(gates, nativeFull());
      continue;
    }
    if (/^(engine(?:\/|$)|patches\/)/.test(path)) gates.engine = true;
    // The desktop app is its own Cargo workspace and npm project.
    else if (/^app\//.test(path)) gates.app = true;
    else if (/^(mods\/|recompiler\/|host\/|agent\/|packer\/|Cargo\.lock$|scripts\/check\.ps1$)/.test(path)) gates.root = true;
    // Unknown paths still get all existing native checks. Java is path-gated.
    else Object.assign(gates, nativeFull());
  }
  return gates;
}

export function changedPaths(prHead, base) {
  const git = (...args) => execFileSync('git', args, { encoding: 'utf8' });
  // A push to main: everything since the last commit a main push run passed on.
  if (base !== undefined) {
    if (!/^[0-9a-f]{40}$/.test(base)) throw new Error(`invalid base commit: ${base}`);
    return git('diff', '--no-renames', '--name-only', '-z', base, 'HEAD').split('\0').filter(Boolean);
  }
  // Verify we are diffing a PR merge commit, not an arbitrary head commit.
  if (!prHead || git('rev-parse', 'HEAD^2').trim() !== prHead) {
    throw new Error('PR merge commit does not match the event head');
  }
  // Disable rename detection so both sides of a rename are considered. NUL
  // delimiters preserve paths containing whitespace or newlines.
  return git('diff', '--no-renames', '--name-only', '-z', 'HEAD^1', 'HEAD').split('\0').filter(Boolean);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  let gates;
  try {
    const [arg, base] = process.argv.slice(2);
    gates = classify(arg === '--base' ? changedPaths(undefined, base) : changedPaths(arg));
  } catch (error) {
    console.error(`Cannot detect changed paths; running all checks: ${error.message}`);
    gates = full();
  }
  for (const [key, value] of Object.entries(gates)) console.log(`${key}=${value}`);
}
