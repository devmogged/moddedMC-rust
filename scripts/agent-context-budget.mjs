import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { isDeepStrictEqual } from 'node:util';

const budgetPath = '.github/agent-context-budget.json';
const root = fileURLToPath(new URL('..', import.meta.url));
const instructionFiles = [
  'AGENTS.md',
  'CLAUDE.md',
  'CONTRIBUTING.md',
  'docs/ARCHITECTURE.md',
  'docs/ENGINEERING-EXECUTION.md',
  'docs/MOD-ABI.md',
  'docs/PORTS.md',
];

function skillFiles(directory, prefix = '.agents/skills') {
  if (!existsSync(join(directory, prefix))) return [];
  return readdirSync(join(directory, prefix), { withFileTypes: true }).flatMap(entry => {
    const path = `${prefix}/${entry.name}`;
    if (entry.isDirectory()) return skillFiles(directory, path);
    return entry.isFile() && entry.name === 'SKILL.md' ? [path] : [];
  });
}

export function measureBudget(directory) {
  const paths = [...instructionFiles, ...skillFiles(directory)].sort();
  const budget = {};
  for (const path of paths) {
    const file = join(directory, path);
    if (!existsSync(file)) continue;
    // Count UTF-8 bytes with Git's LF line endings, even on Windows checkouts.
    budget[path] = Buffer.byteLength(readFileSync(file, 'utf8').replace(/\r\n/g, '\n'));
  }
  budget.total = Object.values(budget).reduce((sum, bytes) => sum + bytes, 0);
  return budget;
}

export function checkBudget(measured, recorded) {
  if (!isDeepStrictEqual(measured, recorded)) {
    throw new Error('Agent context budget does not match the instruction files. Run node scripts/agent-context-budget.mjs --write and commit the updated JSON.');
  }
}

export function growth(current, baseline) {
  return Object.entries(current).flatMap(([path, bytes]) => {
    const before = baseline[path] ?? 0;
    return bytes > before ? [`${path}: ${before} -> ${bytes} (+${bytes - before} bytes)`] : [];
  });
}

function main(args) {
  const file = join(root, budgetPath);
  if (args.length === 1 && args[0] === '--write') {
    writeFileSync(file, JSON.stringify(measureBudget(root), null, 2) + '\n');
  } else if (args.length === 1 && args[0] === '--check') {
    checkBudget(measureBudget(root), JSON.parse(readFileSync(file, 'utf8')));
    console.log('Agent context budget matches the instruction files.');
  } else if (args.length === 2 && args[0] === '--compare') {
    const current = JSON.parse(readFileSync(file, 'utf8'));
    const baseline = JSON.parse(readFileSync(args[1], 'utf8'));
    const grown = growth(current, baseline);
    if (!grown.length) {
      console.log('Agent context is not larger than main.');
      return;
    }
    console.log('Agent context grew compared to main:\n' + grown.join('\n'));
    if (process.env.ALLOW_INCREASE === 'true') {
      console.log('Accepted by the agent-context-increase label.');
      return;
    }
    throw new Error(`Agent context grew: ${grown.join('; ')}. Cut the text, regenerate the budget, or ask a maintainer to add the agent-context-increase label.`);
  } else {
    throw new Error('Usage: node scripts/agent-context-budget.mjs --write | --check | --compare <base.json>');
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(`::error::${error.message.replace(/%/g, '%25').replace(/\r/g, '%0D').replace(/\n/g, '%0A')}`);
    process.exitCode = 1;
  }
}
