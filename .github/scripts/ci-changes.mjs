import { execFileSync } from 'node:child_process';
import { pathToFileURL } from 'node:url';

const full = () => ({ root: true, engine: true });

export function classify(paths) {
  if (!paths) return full();
  const gates = { root: false, engine: false };
  for (const path of paths) {
    // Changes to CI itself must exercise both workspaces.
    if (/^\.github\/(scripts\/ci-changes\.|workflows\/ci\.yml$)/.test(path)) return full();
    if (/\.md$/i.test(path) || /^(docs\/|\.github\/)/.test(path)) continue;
    // Engine consumes api/, which inherits metadata from the root manifest.
    // Toolchain and Cargo configuration are shared as well.
    if (/^(api\/|\.cargo\/|Cargo\.toml$|rust-toolchain\.toml$)/.test(path)) {
      return full();
    }
    if (/^(engine(?:\/|$)|patches\/)/.test(path)) gates.engine = true;
    else if (/^(mods\/|recompiler\/|host\/|agent\/|packer\/|app\/src-tauri\/|Cargo\.lock$|scripts\/check\.ps1$)/.test(path)) gates.root = true;
    else return full();
  }
  return gates;
}

export function changedPaths(prHead) {
  const git = (...args) => execFileSync('git', args, { encoding: 'utf8' });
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
    gates = classify(changedPaths(process.argv[2]));
  } catch (error) {
    console.error(`Cannot detect changed paths; running both workspaces: ${error.message}`);
    gates = full();
  }
  for (const [key, value] of Object.entries(gates)) console.log(`${key}=${value}`);
}
