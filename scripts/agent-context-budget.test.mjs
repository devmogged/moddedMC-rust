import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { checkBudget, growth, measureBudget } from './agent-context-budget.mjs';

test('measures required docs and nested skills in UTF-8 bytes with stable line endings', t => {
  const root = mkdtempSync(join(tmpdir(), 'agent-context-budget-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const [path, contents] of Object.entries({
    'AGENTS.md': 'é\r\n',
    'CLAUDE.md': 'a',
    'CONTRIBUTING.md': 'b',
    'docs/ARCHITECTURE.md': 'c',
    'docs/ENGINEERING-EXECUTION.md': 'd',
    'docs/MOD-ABI.md': 'e',
    'docs/PORTS.md': 'f',
    '.agents/skills/nested/example/SKILL.md': '你好',
    '.agents/skills/nested/example/README.md': 'ignored',
    'docs/OTHER.md': 'ignored',
  })) {
    const file = join(root, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, contents);
  }
  assert.deepEqual(measureBudget(root), {
    '.agents/skills/nested/example/SKILL.md': 6,
    'AGENTS.md': 3,
    'CLAUDE.md': 1,
    'CONTRIBUTING.md': 1,
    'docs/ARCHITECTURE.md': 1,
    'docs/ENGINEERING-EXECUTION.md': 1,
    'docs/MOD-ABI.md': 1,
    'docs/PORTS.md': 1,
    total: 15,
  });
});

test('rejects stale or manually adjusted budgets', () => {
  const measured = { 'AGENTS.md': 10, total: 10 };
  assert.doesNotThrow(() => checkBudget(measured, { total: 10, 'AGENTS.md': 10 }));
  assert.throws(() => checkBudget(measured, { 'AGENTS.md': 9, total: 10 }), /--write/);
  assert.throws(() => checkBudget(measured, { 'AGENTS.md': 10, total: 9 }), /--write/);
});

test('detects growth per file and total, including new files starting at zero', () => {
  const baseline = { 'AGENTS.md': 10, 'CLAUDE.md': 10, total: 20 };
  assert.deepEqual(growth({ 'AGENTS.md': 8, total: 8 }, baseline), []);
  assert.deepEqual(growth({ 'AGENTS.md': 11, 'CLAUDE.md': 5, total: 16 }, baseline), [
    'AGENTS.md: 10 -> 11 (+1 bytes)',
  ]);
  assert.deepEqual(growth({ 'AGENTS.md': 10, 'CLAUDE.md': 10, 'new/SKILL.md': 3, total: 23 }, baseline), [
    'new/SKILL.md: 0 -> 3 (+3 bytes)',
    'total: 20 -> 23 (+3 bytes)',
  ]);
});
