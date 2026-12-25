import assert from 'node:assert/strict';
import test from 'node:test';
import { addedLineNumbers, checkAbi, checkAttribution, checkDropIn, checkFnAddrEq, checkProgressUtf8, checkTitle, checkTrackedFiles, checkUnsafe } from './repo-rules.mjs';

const abi = fields => `#[repr(C)]\npub struct HostApi {\n${fields}\n}\npub const SCORE: &str = "moddedmc:scoreboard";\n`;

test('ABI fields may only be appended, with docs', () => {
  const base = abi('    /// a\n    pub a: u32,\n    pub b: extern "C" fn(u32) -> u32,');
  assert.deepEqual(checkAbi(base, abi('    /// a\n    pub a: u32,\n    pub b: extern "C" fn(u32) -> u32,\n    /// c\n    #[doc(hidden)]\n    pub c: u8,'), ''), []);
  assert.match(checkAbi(base, abi('    pub b: extern "C" fn(u32) -> u32,\n    pub a: u32,'), '').join(), /HostApi\.a \(field 0\) changed or moved/);
  assert.match(checkAbi(base, abi('    pub a: u64,\n    pub b: extern "C" fn(u32) -> u32,'), '').join(), /HostApi\.a/);
  assert.match(checkAbi(base, abi('    /// a\n    pub a: u32,\n    pub b: extern "C" fn(u32) -> u32,\n    pub c: u8,'), '').join(), /HostApi\.c needs a \/\/\/ doc comment/);
  assert.match(checkAbi(base, '', '').join(), /struct HostApi was removed/);
  assert.match(checkAbi(base, `${base}pub struct Tank {
    pub id: u32,
}
`, '').join(), /new struct Tank needs/);
  assert.deepEqual(checkAbi(base, `${base}/// One fluid tank.
#[repr(C)]
pub struct Tank {
    pub id: u32,
}
`, ''), []);
});

test('new interfaces need a MOD-ABI heading', () => {
  const base = abi('    pub a: u32,');
  const head = `${base}pub const TANKS: &str = "moddedmc:fluid_tanks";\n`;
  assert.match(checkAbi(base, head, '## Scoreboard').join(), /moddedmc:fluid_tanks needs a heading/);
  assert.deepEqual(checkAbi(base, head, '### Fluid tanks (`moddedmc:fluid_tanks` v1)'), []);
});

test('drop-in crates cannot reach Pumpkin', () => {
  assert.deepEqual(checkDropIn('mods/x/Cargo.toml', 'moddedmc-api = { workspace = true }\nserde = "1"'), []);
  assert.equal(checkDropIn('mods/x/Cargo.toml', 'pumpkin-data = { path = "../../engine/pumpkin/pumpkin-data" }').length, 1);
  assert.equal(checkDropIn('mods/x/Cargo.toml', 'thing = { path = "../../engine/moddedmc-host" }').length, 1);
});

test('game jars stay out of git', () => {
  assert.deepEqual(checkTrackedFiles(['companion/gradle/wrapper/gradle-wrapper.jar', 'mods/a/src/lib.rs']), []);
  assert.equal(checkTrackedFiles(['mods/create/create-6.0.10.jar', 'cache/mc-26.3/server.jar']).length, 2);
});

test('unsafe code needs a SAFETY comment', () => {
  const text = 'fn a() {\n    // SAFETY: the host keeps the pointer alive for this call.\n    unsafe { f() }\n}\nfn b() {\n    unsafe { g() }\n}\n// unsafe { in a comment }\n';
  assert.deepEqual(checkUnsafe('mods/x/src/lib.rs', text, [3, 8]), []);
  assert.match(checkUnsafe('mods/x/src/lib.rs', text, [6]).join(), /lib\.rs:6/);
});

test('added line numbers follow hunk headers', () => {
  const diff = 'diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,0 +2,2 @@\n+one\n+two\n@@ -9 +10 @@\n-old\n+new\n';
  assert.deepEqual([...addedLineNumbers(diff)], [['x', [2, 3, 10]]]);
});

test('PR titles are scoped conventional commits', () => {
  assert.deepEqual(checkTitle('fix(host): broken counters no longer drop their state'), []);
  assert.deepEqual(checkTitle('feat(sophisticated-storage): add tiers'), []);
  assert.equal(checkTitle('ci: collapse main pushes').length, 1);
  assert.equal(checkTitle('Settle durable placement plans').length, 1);
});

test('no agent attribution', () => {
  assert.deepEqual(checkAttribution('c', 'fix(quark): replant crops\n\nUses the release harvest rules.'), []);
  assert.equal(checkAttribution('c', 'feat: x\n\nCo-Authored-By: Someone <a@b.c>').length, 1);
  assert.equal(checkAttribution('c', '🤖 Generated with Claude Code').length, 1);
});

test('new fn_addr_eq checks are banned in api/src', () => {
  const text = 'fn ok() {}\nfn bad() { let _ = std::ptr::fn_addr_eq(a, b); }\n// fn_addr_eq in comment\n';
  assert.deepEqual(checkFnAddrEq('api/src/x.rs', text, [1, 3]), []);
  assert.match(checkFnAddrEq('api/src/x.rs', text, [2]).join(), /x\.rs:2: do not use fn_addr_eq/);
});

test('strict progress UTF-8 only inspects changed chart inputs', () => {
  const mechanics = 'docs/MECHANICS.md';
  const backlog = 'docs/BACKLOG.md';
  const coverage = 'docs/private-coverage.json';
  const read = [];
  const content = path => {
    read.push(path);
    return path === mechanics || path === coverage ? Buffer.from([0x92]) : Buffer.from('Café — 材料', 'utf8');
  };
  assert.deepEqual(checkProgressUtf8(['README.md'], content), []);
  assert.deepEqual(read, []);
  assert.deepEqual(checkProgressUtf8([backlog], content), []);
  assert.deepEqual(read, [backlog]);
  assert.deepEqual(checkProgressUtf8([mechanics, coverage], content), [
    `${mechanics}: progress chart input is not valid UTF-8`,
    `${coverage}: progress chart input is not valid UTF-8`,
  ]);
});
