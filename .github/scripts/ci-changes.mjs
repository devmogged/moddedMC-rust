import { execFileSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';

const nativeFull = () => ({ root: true, engine: true, app: true });
const full = () => ({ ...nativeFull(), client_java: true });

export function classify(paths) {
  if (!paths) return full();
  const gates = { root: false, engine: false, app: false, client_java: false };
  for (const path of paths) {
    // Changes to CI itself must exercise every workspace.
    if (/^\.github\/(scripts\/ci-changes\.|workflows\/ci\.yml$)/.test(path)) return full();
    if (/\.md$/i.test(path) || /^(docs\/|\.github\/)/.test(path)) continue;
    if (/^(companion\/|client-testkit\/|api\/|engine\/moddedmc-host\/src\/(?:companion(?:\/|\.rs$)|content_pack\.rs$))/.test(path)) {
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
