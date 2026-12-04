import assert from 'node:assert/strict';
import { test } from 'node:test';
import { growth, measure } from './agent-context-budget.mjs';

test('measures required docs and nested skills in UTF-8 bytes with LF line endings', () => {
  const files = {
    'AGENTS.md': 'é\r\n',
    'CLAUDE.md': 'a',
    'docs/MOD-ABI.md': 'not counted',
    '.agents/skills/nested/example/SKILL.md': '你好',
    '.agents/skills/nested/example/README.md': 'not counted',
  };
  assert.deepEqual(measure(Object.keys(files), path => files[path] ?? null), {
    '.agents/skills/nested/example/SKILL.md': 6,
    'AGENTS.md': 3,
    'CLAUDE.md': 1,
    total: 10,
  });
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
