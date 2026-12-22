// Repository rules that used to be prose in AGENTS.md and CONTRIBUTING.md, checked from git objects.
//   node scripts/repo-rules.mjs --base <rev> [--head <rev>]   # CI: --base HEAD^1 --head HEAD
// PR_TITLE and PR_BODY (from the pull_request event) are checked when set.
import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ABI = 'api/src/abi.rs';
const ABI_DOC = 'docs/MOD-ABI.md';
// Crates that reach the server only through the ABI; engine/ has Pumpkin's own lints.
const DROP_IN = /^(api|mods\/[^/]+|recompiler\/fabric-host|host|agent|packer)\/Cargo\.toml$/;
const ROOT_RUST = /^(api|mods|recompiler|host|agent|packer)\/.*\.rs$/;
const PROGRESS_INPUTS = ['docs/BACKLOG.md', 'docs/MECHANICS.md', 'docs/private-coverage.json'];
const TYPES = 'feat|fix|perf|refactor|test|docs|build|ci|chore|revert|style';

// Field lists of every `pub struct` in abi.rs, with the doc comment state of each field.
export function abiStructs(text) {
  const structs = new Map();
  for (const [, doc, name, body] of text.matchAll(/((?:^[ \t]*(?:\/\/\/|#\[)[^\n]*\n)*)^pub struct (\w+)\s*\{(.*?)\n\}/gms)) {
    const fields = [];
    let documented = false;
    for (const line of body.split('\n')) {
      const trimmed = line.trim();
      const field = trimmed.match(/^pub (\w+)\s*:\s*(.*?),?$/);
      if (field) {
        fields.push({ name: field[1], type: field[2].replace(/\s+/g, ' '), documented });
        documented = false;
      } else if (trimmed.startsWith('///')) documented = true;
      else if (!trimmed.startsWith('#[') && trimmed && !trimmed.startsWith('//')) documented = false;
    }
    fields.documented = doc.includes('///');
    structs.set(name, fields);
  }
  return structs;
}

export function interfaces(text) {
  return [...text.matchAll(/pub const [A-Z_0-9]+: &str = "(moddedmc:[a-z_0-9]+)"/g)].map(m => m[1]);
}

// The ABI is append-only: a struct keeps every field it had, in order, with the same type.
// New structs and fields appended to existing ones need a doc comment: the reference lives on the type.
export function checkAbi(baseText, headText, docText) {
  const errors = [];
  if (baseText == null || headText == null) return errors;
  const base = abiStructs(baseText);
  const head = abiStructs(headText);
  for (const [name, before] of base) {
    const after = head.get(name);
    if (!after) {
      errors.push(`${ABI}: struct ${name} was removed; the ABI is append-only`);
      continue;
    }
    before.forEach((field, i) => {
      const now = after[i];
      if (!now || now.name !== field.name || now.type !== field.type) {
        errors.push(`${ABI}: ${name}.${field.name} (field ${i}) changed or moved; append new fields at the end instead`);
      }
    });
  }
  for (const [name, after] of head) {
    if (!base.has(name)) {
      if (!after.documented) errors.push(`${ABI}: new struct ${name} needs a /// doc comment`);
      continue;
    }
    for (const field of after.slice(base.get(name).length)) {
      if (!field.documented) errors.push(`${ABI}: new field ${name}.${field.name} needs a /// doc comment`);
    }
  }
  const documented = docText ?? '';
  const old = new Set(interfaces(baseText));
  for (const id of interfaces(headText)) {
    if (!old.has(id) && !new RegExp(`^#{2,4} .*\`${id}\``, 'm').test(documented)) {
      errors.push(`${ABI_DOC}: new interface ${id} needs a heading containing \`${id}\``);
    }
  }
  return errors;
}

// Drop-in crates must build without the server: no Pumpkin crates, no paths into engine/.
export function checkDropIn(path, manifest) {
  const errors = [];
  for (const line of manifest.split('\n')) {
    if (/^\s*pumpkin[\w-]*\s*=/.test(line) || /path\s*=\s*"[^"]*\bengine\b/.test(line)) {
      errors.push(`${path}: drop-in crates must not depend on Pumpkin or engine/ ("${line.trim()}")`);
    }
  }
  return errors;
}

export function checkTrackedFiles(paths) {
  return paths
    .filter(p => (/\.jar$/i.test(p) && !p.endsWith('/gradle-wrapper.jar')) || /^cache\//.test(p))
    .map(p => `${p}: game and mod jars stay in the ignored cache/, not in git`);
}

// Rust does not guarantee unique fn pointer addresses across codegen units (e.g. Linux pack builds without ICF).
// Dispatch by id/key instead of gating registration with `fn_addr_eq` (see #3645).
export function checkFnAddrEq(path, newText, addedLines) {
  const lines = newText.split('\n');
  return addedLines.flatMap(n => {
    const line = (lines[n - 1] ?? '').replace(/\/\/.*$/, '');
    return /\bfn_addr_eq\b/.test(line)
      ? [`${path}:${n}: do not use fn_addr_eq in api/src; fn addresses are not unique across codegen units on Linux (#3645)`]
      : [];
  });
}

// Added lines that open unsafe code need a SAFETY comment on the line or the three lines above.
export function checkUnsafe(path, newText, addedLines) {
  const lines = newText.split('\n');
  return addedLines.flatMap(n => {
    const line = lines[n - 1] ?? '';
    if (!/\bunsafe\s*(\{|impl\b)/.test(line.replace(/\/\/.*$/, ''))) return [];
    const context = lines.slice(Math.max(0, n - 4), n).join('\n');
    return /SAFETY:/.test(context) ? [] : [`${path}:${n}: unsafe code needs a // SAFETY: comment saying why it is sound`];
  });
}

// Only metadata inputs changed by this PR are checked. An unrelated PR must
// not fail on bytes already present in its base.
export function checkProgressUtf8(changed, readBytes) {
  const decoder = new TextDecoder('utf-8', { fatal: true });
  const errors = [];
  for (const path of PROGRESS_INPUTS) {
    if (!changed.includes(path)) continue;
    const bytes = readBytes(path);
    try {
      decoder.decode(bytes);
    } catch {
      errors.push(`${path}: progress chart input is not valid UTF-8`);
    }
  }
  return errors;
}

export function checkTitle(title) {
  if (!title) return [];
  return new RegExp(`^(${TYPES})\\([a-z0-9][a-z0-9._/,-]*\\)!?: \\S`).test(title)
    ? []
    : [`PR title "${title}" must be a conventional commit with a scope, such as "fix(host): ..."`];
}

export function checkAttribution(where, text) {
  if (!text) return [];
  const bad = [
    /^co-authored-by:/im,
    /generated (with|by) .*\b(claude|codex|chatgpt|gpt|copilot|cursor|gemini|ai)\b/i,
    /\b(claude code|anthropic|chatgpt|openai codex)\b/i,
  ].find(rx => rx.test(text));
  return bad ? [`${where}: no co-author or agent/model attribution (matched ${bad})`] : [];
}

// Line numbers added to each file between two revisions.
export function addedLineNumbers(diff) {
  const added = new Map();
  let file = null;
  let line = 0;
  for (const text of diff.split('\n')) {
    if (text.startsWith('+++ ')) {
      file = text.startsWith('+++ b/') ? text.slice(6) : null;
    } else if (text.startsWith('@@')) {
      line = Number(text.match(/\+(\d+)/)[1]);
    } else if (file && text.startsWith('+')) {
      if (!added.has(file)) added.set(file, []);
      added.get(file).push(line++);
    } else if (file && !text.startsWith('-')) {
      line++;
    }
  }
  return added;
}

function main(args) {
  const opt = name => {
    const i = args.indexOf(name);
    return i >= 0 ? args[i + 1] : undefined;
  };
  const base = opt('--base');
  const head = opt('--head') ?? 'HEAD';
  if (!base) throw new Error('Usage: node scripts/repo-rules.mjs --base <rev> [--head <rev>]');
  const root = fileURLToPath(new URL('..', import.meta.url));
  const gitOptions = { cwd: root, maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'ignore'] };
  const git = (...a) => execFileSync('git', a, { ...gitOptions, encoding: 'utf8' });
  const show = (rev, path) => {
    try { return git('show', `${rev}:${path}`); } catch { return null; }
  };
  const tracked = git('ls-tree', '-r', '--name-only', head).split('\n').filter(Boolean);
  const errors = [
    ...checkAbi(show(base, ABI), show(head, ABI), show(head, ABI_DOC)),
    ...checkTrackedFiles(tracked),
    ...tracked.filter(p => DROP_IN.test(p)).flatMap(p => checkDropIn(p, show(head, p) ?? '')),
  ];
  const diff = git('diff', '--no-renames', '-U0', base, head, '--', ...['api', 'mods', 'recompiler', 'host', 'agent', 'packer']);
  for (const [path, lines] of addedLineNumbers(diff)) {
    if (ROOT_RUST.test(path)) errors.push(...checkUnsafe(path, show(head, path) ?? '', lines));
    if (/^api\/src\/.*\.rs$/.test(path)) errors.push(...checkFnAddrEq(path, show(head, path) ?? '', lines));
  }
  const chartChanges = git('diff', '--no-renames', '--diff-filter=AM', '--name-only', '-z', base, head,
    '--', ...PROGRESS_INPUTS).split('\0').filter(Boolean);
  errors.push(...checkProgressUtf8(chartChanges,
    path => execFileSync('git', ['show', `${head}:${path}`], gitOptions)));
  errors.push(...checkTitle(process.env.PR_TITLE));
  errors.push(...checkAttribution('PR title', process.env.PR_TITLE));
  errors.push(...checkAttribution('PR description', process.env.PR_BODY));
  for (const rev of git('rev-list', '--no-merges', `${base}..${head}`).split('\n').filter(Boolean)) {
    errors.push(...checkAttribution(`commit ${rev.slice(0, 9)}`, git('log', '-1', '--format=%B', rev)));
  }
  if (errors.length) throw new Error(errors.join('\n'));
  console.log(`Repository rules pass (${base}..${head}).`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    for (const line of error.message.split('\n')) console.error(`::error::${line}`);
    process.exitCode = 1;
  }
}
