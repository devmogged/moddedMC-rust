// Measures the instructions agents load (UTF-8 bytes) and fails when they grow compared with a base revision.
//   node scripts/agent-context-budget.mjs --base <rev>   # CI passes the PR merge commit's first parent
// Growth is accepted when ALLOW_INCREASE=true (the agent-context-increase label).
// docs/MOD-ABI.md is left out on purpose: it is a reference that grows with every ABI append.
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
export const instructionFiles = [
  'AGENTS.md',
  'CLAUDE.md',
  'CONTRIBUTING.md',
  'docs/ARCHITECTURE.md',
  'docs/ENGINEERING-EXECUTION.md',
  'docs/PORTS.md',
];
const isSkill = path => path.startsWith('.agents/skills/') && path.endsWith('/SKILL.md');

// read(path) returns the file's text or null; paths lists candidate files.
export function measure(paths, read) {
  const sizes = {};
  for (const path of [...new Set([...instructionFiles, ...paths.filter(isSkill)])].sort()) {
    const text = read(path);
    // Count Git's LF line endings, even on Windows checkouts.
    if (text != null) sizes[path] = Buffer.byteLength(text.replace(/\r\n/g, '\n'));
  }
  sizes.total = Object.values(sizes).reduce((sum, bytes) => sum + bytes, 0);
  return sizes;
}

export function growth(current, baseline) {
  return Object.entries(current).flatMap(([path, bytes]) => {
    const before = baseline[path] ?? 0;
    return bytes > before ? [`${path}: ${before} -> ${bytes} (+${bytes - before} bytes)`] : [];
  });
}

function walk(dir, prefix) {
  if (!existsSync(dir)) return [];
  return readdirSync(dir, { withFileTypes: true }).flatMap(entry =>
    entry.isDirectory() ? walk(join(dir, entry.name), `${prefix}${entry.name}/`) : [`${prefix}${entry.name}`]);
}

function main(args) {
  if (args.length !== 2 || args[0] !== '--base') {
    throw new Error('Usage: node scripts/agent-context-budget.mjs --base <rev>');
  }
  const rev = args[1];
  const git = (...a) => execFileSync('git', a, { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
  const current = measure(walk(join(root, '.agents/skills'), '.agents/skills/'), path => {
    const file = join(root, path);
    return existsSync(file) ? readFileSync(file, 'utf8') : null;
  });
  const baseline = measure(git('ls-tree', '-r', '--name-only', rev, '--', '.agents/skills').split('\n'), path => {
    try { return git('show', `${rev}:${path}`); } catch { return null; }
  });
  const grown = growth(current, baseline);
  if (!grown.length) {
    console.log(`Agent context is ${current.total} bytes, not larger than ${rev} (${baseline.total}).`);
    return;
  }
  console.log(`Agent context grew compared to ${rev}:\n${grown.join('\n')}`);
  if (process.env.ALLOW_INCREASE === 'true') {
    console.log('Accepted by the agent-context-increase label.');
    return;
  }
  throw new Error(`Agent context grew: ${grown.join('; ')}. Cut the added text, or ask a maintainer to add the agent-context-increase label.`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(`::error::${error.message.replace(/%/g, '%25').replace(/\r/g, '%0D').replace(/\n/g, '%0A')}`);
    process.exitCode = 1;
  }
}
