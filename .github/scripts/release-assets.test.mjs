import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { gzipSync } from 'node:zlib';
import { inspectRelease } from './release-assets.mjs';

const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const companion = 'moddedmc-companion.jar';
const agent = 'moddedmc-agent-windows-x86_64.exe';

const companionMod = {
  schemaVersion: 1, id: 'moddedmc-companion', version: '0.1.0', environment: 'client',
  entrypoints: { client: ['dev.moddedmc.companion.Companion'] },
};
const entrypoint = 'dev/moddedmc/companion/Companion.class';
// Compiled synthetic empty Companion with Java 25, never loaded or executed.
const tinyClass = Buffer.from('yv66vgAAAEUACgoAAgADBwAEDAAFAAYBABBqYXZhL2xhbmcvT2JqZWN0AQAGPGluaXQ+AQADKClWBwAIAQAgZGV2L21vZGRlZG1jL2NvbXBhbmlvbi9Db21wYW5pb24BAARDb2RlADEABwACAAAAAAABAAIABQAGAAEACQAAABEAAQABAAAABSq3AAGxAAAAAAAA', 'base64');

function companionEntries(metadata = companionMod) {
  return [['fabric.mod.json', Buffer.from(JSON.stringify(metadata))], [entrypoint, tinyClass]];
}

function companionJar(entries = companionEntries()) {
  const writer = `
import base64, json, sys, warnings, zipfile
warnings.filterwarnings("ignore", message="Duplicate name:", category=UserWarning)
with zipfile.ZipFile(sys.stdout.buffer, "w", compression=zipfile.ZIP_DEFLATED) as archive:
    for name, data in json.load(sys.stdin):
        archive.writestr(name, base64.b64decode(data))
`;
  return execFileSync('python', ['-c', writer], {
    input: JSON.stringify(entries.map(([name, bytes]) => [name, bytes.toString('base64')])),
  });
}


const normalCompanion = companionJar();

function fixture(t, previous, tag = previous ? 'v0.2.0' : 'v0.1.0') {
  const dir = mkdtempSync(join(tmpdir(), 'mmc-release-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const legacy = !previous && tag === 'v0.1.0';
  const version = tag.slice(1);
  const base = 'https://github.com/devmogged/moddedMC-rust/releases/download/' + tag + '/';
  const installer = 'moddedMC_' + version + '_x64-setup.exe';
  const contents = { [installer]: 'setup', [installer + '.sig']: 'signature' };
  const runtime = { version: tag, files: [] };
  for (const role of ['server', 'agent']) {
    const target = 'windows-x86_64';
    const name = 'moddedmc-' + role + '-' + target + '.exe';
    const data = role + version;
    contents[name] = data;
    const file = { role, target, sha256: hash(data), size: data.length, url: base + name };
    if (!legacy) {
      contents[name + '.gz'] = gzipSync(data);
      file.gz_size = contents[name + '.gz'].length;
      file.gz_url = file.url + '.gz';
    }
    runtime.files.push(file);
  }
  if (!legacy) contents[companion] = Buffer.from(normalCompanion);
  const update = { signature: 'signature', url: base + installer };
  const latest = { version, platforms: { 'windows-x86_64': update, 'windows-x86_64-nsis': { ...update } } };
  const metadata = { id: previous ? 2 : 1, tag_name: tag, draft: !!previous, prerelease: false };
  function save() {
    contents['runtime.json'] = JSON.stringify(runtime);
    contents['latest.json'] = JSON.stringify(latest);
    metadata.assets = Object.entries(contents).map(([name, data]) => {
      writeFileSync(join(dir, name), data);
      return { name, browser_download_url: base + name, digest: 'sha256:' + hash(data),
        size: Buffer.byteLength(data), state: 'uploaded' };
    });
  }
  function inspect() {
    return inspectRelease(metadata, dir, previous);
  }
  return { contents, metadata, runtime, latest, dir, save, inspect };
}

async function pair(t) {
  const old = fixture(t);
  old.save();
  const previous = await old.inspect();
  return { ...fixture(t, previous), previous };
}

test('stable 0.1.0 can supply the baseline, never the candidate; hash depends on bytes, not API order', async t => {
  const f = await pair(t);
  assert.equal(f.previous.files[companion], undefined);
  f.save();
  const first = await f.inspect();
  f.metadata.assets.reverse();
  assert.deepEqual(await f.inspect(), first);
  f.contents[companion] = companionJar([...companionEntries(), ['receipt-marker.txt', Buffer.from('updated')]]);
  f.save();
  assert.notEqual((await f.inspect()).bundleId, first.bundleId);
  f.metadata.draft = false;
  await assert.rejects(f.inspect(), /draft or prerelease/);
  f.metadata.prerelease = true;
  await f.inspect();
  await assert.rejects(inspectRelease(f.metadata, f.dir), /previous stable/);
});

for (const [candidate, stable] of [
  ['v0.9.99', 'v0.10.0'],
  ['v0.10.0-rc.1', 'v0.10.0'],
]) {
  test('rejects a non-forward candidate ' + candidate + ' from ' + stable, async t => {
    const old = fixture(t, undefined, stable);
    old.save();
    const f = fixture(t, await old.inspect(), candidate);
    f.save();
    await assert.rejects(f.inspect(), /newer than the previous stable/);
  });
}

test('allows a newer core numerically, including a draft prerelease', async t => {
  const old = fixture(t, undefined, 'v0.9.0');
  old.save();
  const previous = await old.inspect();
  for (const tag of ['v0.10.0', 'v0.10.0-rc.1']) {
    const f = fixture(t, previous, tag);
    f.save();
    assert.equal((await f.inspect()).tag, tag);
  }
});

test('retains precision when comparing large numeric version components', async t => {
  const old = fixture(t, undefined, 'v1.9007199254740992.0');
  old.save();
  const f = fixture(t, await old.inspect(), 'v1.9007199254740993.0-rc.1');
  f.save();
  await f.inspect();
});

test('rejects a previous prerelease tag even when its stable flag is set', async t => {
  const old = fixture(t, undefined, 'v0.2.0-rc.1');
  old.save();
  assert.equal(old.metadata.prerelease, false);
  await assert.rejects(old.inspect(), /previous stable/);
});

for (const [label, mutate, error] of [
  ['missing companion', f => delete f.contents[companion], /Missing.*companion/],
  ['extra listed file', f => { f.contents['old.exe'] = 'leftover'; }, /Unreferenced/],
  ['swapped runtime', f => { f.contents[agent] = 'wrong0.2.0'; }, /runtime checksum/],
  ['cross-tag URL', f => { f.runtime.files[0].url = f.runtime.files[0].url.replace('v0.2', 'v0.1'); }, /manifest URL/],
  ['duplicate role', f => { f.runtime.files[1].role = 'server'; }, /Missing Windows runtime/],
  ['wrong signature', f => { f.latest.platforms['windows-x86_64-nsis'].signature = 'old'; }, /updater mismatch/],
  ['oversized manifest', f => { f.runtime.unused = 'x'.repeat(65536); }, /64 KiB/],
  ['inflated gzip exceeds size', f => {
    f.contents[agent + '.gz'] = gzipSync('a'.repeat(1024 * 1024));
    f.runtime.files[1].gz_size = f.contents[agent + '.gz'].length;
  }, /moddedmc-agent-windows-x86_64\.exe\.gz: larger than expected/],
  ['corrupt gzip checksum', f => {
    const gz = f.contents[agent + '.gz'];
    gz[gz.length - 8] ^= 1; // change the gzip trailer CRC, not the payload or size
  }, { code: 'Z_DATA_ERROR' }],
  ['wrong gzip payload', f => {
    f.contents[agent + '.gz'] = gzipSync('wrong0.2.0');
    f.runtime.files[1].gz_size = f.contents[agent + '.gz'].length;
  }, /gzip payload/],
  ['patch from another binary', f => addPatch(f, 'a'.repeat(64), 'patch'), /wrong patch base/],
]) {
  test('rejects ' + label + ' even if GitHub hashes match', async t => {
    const f = await pair(t);
    mutate(f);
    f.save();
    await assert.rejects(f.inspect(), error);
  });
}

test('rejects duplicate, changed, and unlisted downloads', async t => {
  const f = await pair(t);
  f.save();
  f.metadata.assets.push(f.metadata.assets[0]);
  await assert.rejects(f.inspect(), /Duplicate/);
  f.metadata.assets.pop();
  const different = Buffer.from(f.contents[companion]);
  different[0] ^= 1;
  writeFileSync(join(f.dir, companion), different);
  await assert.rejects(f.inspect(), /digest mismatch/);
  writeFileSync(join(f.dir, 'extra'), 'data');
  await assert.rejects(f.inspect(), /inventory/);
});

test('a symlink cannot substitute for a listed file', { skip: process.platform === 'win32' }, async t => {
  const f = await pair(t);
  f.save();
  const path = join(f.dir, companion);
  rmSync(path);
  symlinkSync(join(f.previous.dir, agent), path);
  await assert.rejects(f.inspect(), /regular file/);
});

function addPatch(f, from, data) {
  const suffix = '.' + from.slice(0, 12) + '.zst';
  f.contents[agent + suffix] = data;
  const file = f.runtime.files[1];
  file.patches = [{ from_sha256: from, url: file.url + suffix, size: data.length }];
}

test('decodes a real zstd delta against the previous executable and compares the reconstructed bytes',
  { skip: spawnSync('zstd', ['--version']).error && 'requires zstd' }, async t => {
    const f = await pair(t);
    const from = f.previous.files[agent].sha256;
    function patch(data) {
      return execFileSync('zstd', ['-qc', '--long=31', '--stream-size=' + Buffer.byteLength(data), '--patch-from=' + join(f.previous.dir, agent), '-'], { input: data });
    }
    addPatch(f, from, patch(f.contents[agent]));
    f.save();
    await f.inspect();
    addPatch(f, from, patch('wrong0.2.0'));
    f.save();
    await assert.rejects(f.inspect(), /reconstructed program/);
  });

test('a matching GitHub digest cannot turn arbitrary bytes into the Companion JAR', async t => {
  const f = await pair(t);
  f.contents[companion] = 'this is not a JAR';
  f.save();
  await assert.rejects(f.inspect(), /moddedmc-companion\.jar: File is not a zip file/);
});

for (const [name, entries, message] of [
  ['wrong Fabric mod identity', companionEntries({ ...companionMod, id: 'other-mod' }), /Fabric client manifest/],
  ['unexpanded build metadata', companionEntries({ ...companionMod, version: '${version}' }), /source template/],
  ['wrong client declaration', companionEntries({ ...companionMod, entrypoints: { client: [] } }), /client entrypoint in Fabric manifest/],
  ['missing client class', companionEntries().slice(0, 1), /one regular JAR entry: .*Companion\.class/],
  ['invalid client class header', [companionEntries()[0], [entrypoint, Buffer.from('not a Java class')]], /entrypoint class header/],
  ['duplicate Fabric manifest', [...companionEntries(), companionEntries()[0]], /one regular JAR entry: fabric\.mod\.json/],
  ['oversized Fabric manifest', [['fabric.mod.json', Buffer.alloc(65_537, 32)], ...companionEntries().slice(1)], /invalid JAR entry size: fabric\.mod\.json/],
]) {
  test('the Companion rehearsal rejects ' + name, async t => {
    const f = await pair(t);
    f.contents[companion] = companionJar(entries);
    f.save();
    await assert.rejects(f.inspect(), message);
  });
}

test('the legacy baseline still permits an absent Companion, but inspects one if advertised', async t => {
  const f = fixture(t);
  f.save();
  assert.equal((await f.inspect()).files[companion], undefined);
  f.contents[companion] = companionJar();
  f.save();
  assert.equal((await f.inspect()).files[companion].sha256, hash(f.contents[companion]));
  f.contents[companion] = 'not a JAR';
  f.save();
  await assert.rejects(f.inspect(), /moddedmc-companion\.jar: File is not a zip file/);
});
