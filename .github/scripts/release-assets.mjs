// Freeze the inputs for a Windows rehearsal. No downloads, installs or publishing here.
import { execFile, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createReadStream, readFileSync, readdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { promisify } from 'node:util';
import { createGunzip } from 'node:zlib';
import { Writable } from 'node:stream';
import { pipeline } from 'node:stream/promises';

const target = 'windows-x86_64';
const download = 'https://github.com/devmogged/moddedMC-rust/releases/download/';
const sha256 = /^[0-9a-f]{64}$/;
const companion = 'moddedmc-companion.jar';
const run = promisify(execFile);
const companionCheck = fileURLToPath(new URL('./check-release-companion.py', import.meta.url));

function check(ok, message) {
  if (!ok) throw new Error(message);
}

// Bound the decoded bytes too: a small transfer is not necessarily a small program.
async function digest(stream, size, name, ...transforms) {
  const hash = createHash('sha256');
  let bytes = 0;
  // Report the limit through the pipeline itself. Throwing out of an async
  // iterator can destroy the decoder first and mask this error as AbortError.
  await pipeline(stream, ...transforms, new Writable({
    write(chunk, _encoding, done) {
      bytes += chunk.length;
      if (bytes > size) return done(new Error(name + ': larger than expected'));
      hash.update(chunk);
      done();
    },
  }));
  check(bytes === size, name + ': size mismatch');
  return hash.digest('hex');
}

async function checkPatch(base, patch, file) {
  const zstd = spawn('zstd', ['-qdc', '--long=31', '--patch-from=' + base, patch],
    { stdio: ['ignore', 'pipe', 'inherit'] });
  const exit = new Promise((resolve, reject) => {
    zstd.once('error', reject);
    zstd.once('close', resolve);
  });
  try {
    const [hash, code] = await Promise.all([digest(zstd.stdout, file.size, patch), exit]);
    check(code === 0 && hash === file.sha256, patch + ': reconstructed program mismatch');
  } finally {
    if (zstd.exitCode === null) zstd.kill();
  }
}

async function inventory(assets, dir, base) {
  const local = readdirSync(dir, { withFileTypes: true });
  const listed = new Map(assets.map(asset => [asset.name, asset]));
  check(listed.size === assets.length, 'Duplicate release asset');
  check(local.length === assets.length, 'Local inventory differs from GitHub release');
  const files = Object.create(null);
  for (const entry of local.sort((a, b) => a.name < b.name ? -1 : 1)) {
    const name = entry.name;
    const asset = listed.get(name);
    check(entry.isFile() && asset && asset.state === 'uploaded', name + ': not a listed regular file');
    check(asset.browser_download_url === base + name, name + ': wrong download URL');
    check(Number.isSafeInteger(asset.size) && asset.size > 0, name + ': empty or invalid size');
    const hash = await digest(createReadStream(resolve(dir, name)), asset.size, name);
    check(asset.digest === 'sha256:' + hash, name + ': GitHub digest mismatch');
    files[name] = { size: asset.size, sha256: hash };
  }

  function use(name) {
    check(listed.delete(name), 'Missing or reused asset: ' + name);
    return files[name];
  }
  function text(name) {
    check(use(name).size <= 64 * 1024, name + ': exceeds 64 KiB');
    return readFileSync(resolve(dir, name), 'utf8');
  }
  function transfer(name, url, size) {
    check(url === base + name && use(name).size === size, name + ': wrong manifest URL or size');
  }
  return { files, listed, use, text, transfer };
}

async function checkCompanion(path) {
  try {
    await run('python', ['-I', companionCheck, path], { timeout: 15_000, windowsHide: true, maxBuffer: 8192 });
  } catch (error) {
    const message = error.code === 'ENOENT' ? 'Python 3 (python on PATH) is required for the JAR check'
      : (error.stderr?.trim() || 'JAR structure check did not complete');
    throw new Error(companion + ': ' + message);
  }
}

function checkInstaller({ use, text }, tag, base) {
  const installer = 'moddedMC_' + tag.slice(1) + '_x64-setup.exe';
  use(installer);
  const signature = text(installer + '.sig').trim();
  const latest = JSON.parse(text('latest.json'));
  check(latest.version === tag.slice(1) && signature, 'Wrong updater version or empty signature');
  for (const platform of [target, target + '-nsis']) {
    const update = latest.platforms[platform];
    if (platform !== target && !update) continue;
    check(update?.url === base + installer && update.signature === signature, platform + ': updater mismatch');
  }
}

async function checkRuntime({ text, transfer, files }, dir, tag, legacy, previous) {
  const runtime = JSON.parse(text('runtime.json'));
  check(runtime.version === tag && Array.isArray(runtime.files) && runtime.files.length === 2,
    'Expected the tagged runtime with two Windows files');
  for (const role of ['agent', 'server']) {
    const file = runtime.files.find(item => item.role === role && item.target === target);
    check(file, 'Missing Windows runtime: ' + role);
    const name = 'moddedmc-' + role + '-' + target + '.exe';
    transfer(name, file.url, file.size);
    check(file.sha256 === files[name].sha256, name + ': runtime checksum mismatch');
    if (!legacy || file.gz_url !== undefined || file.gz_size !== undefined) {
      transfer(name + '.gz', file.gz_url, file.gz_size);
      const gzip = name + '.gz';
      const hash = await digest(createReadStream(resolve(dir, gzip)), file.size, gzip, createGunzip());
      check(hash === file.sha256, name + ': gzip payload mismatch');
    }
    const patches = file.patches === undefined ? [] : file.patches;
    check(Array.isArray(patches) && patches.length <= 1, name + ': invalid patch list');
    for (const patch of patches) {
      check(typeof patch.from_sha256 === 'string' && sha256.test(patch.from_sha256), name + ': invalid patch base');
      const delta = name + '.' + patch.from_sha256.slice(0, 12) + '.zst';
      transfer(delta, patch.url, patch.size);
      if (previous) {
        check(previous.files[name].sha256 === patch.from_sha256, name + ': wrong patch base');
        await checkPatch(resolve(previous.dir, name), resolve(dir, delta), file);
      }
    }
  }
}

// A prerelease on the same core is older than the verified stable baseline.
function newerCore(tag, stableTag) {
  const parts = value => value.slice(1).split('-', 1)[0].split('.').map(part => BigInt(part));
  const [next, base] = [parts(tag), parts(stableTag)];
  const firstDifference = next.findIndex((part, index) => part !== base[index]);
  return firstDifference !== -1 && next[firstDifference] > base[firstDifference];
}

// A stable input may predate companion and gzip support. Never relax the candidate checks.
export async function inspectRelease(release, directory, previous) {
  const { id, tag_name: tag, draft, prerelease, assets } = release;
  check(Number.isSafeInteger(id) && id > 0 && /^v\d+\.\d+\.\d+(-[\w.-]+)?$/.test(tag), 'Invalid release identity');
  check(typeof draft === 'boolean' && typeof prerelease === 'boolean', 'Missing release state');
  if (previous) {
    check(draft || prerelease, 'Expected a draft or prerelease candidate');
    check(id !== previous.id && tag !== previous.tag, 'Candidate must differ from the previous release');
    check(newerCore(tag, previous.tag), 'Candidate must be newer than the previous stable release');
  } else {
    check(!draft && !prerelease && !tag.includes('-'), 'Expected the previous stable release');
  }

  const dir = resolve(directory);
  const base = download + tag + '/';
  const bundle = await inventory(assets, dir, base);
  const { files, listed } = bundle;
  const legacy = !previous && tag === 'v0.1.0';
  if (!legacy || listed.has(companion)) {
    bundle.use(companion);
    await checkCompanion(resolve(dir, companion));
  }
  checkInstaller(bundle, tag, base);
  await checkRuntime(bundle, dir, tag, legacy, previous);
  check(!listed.size, 'Unreferenced assets: ' + [...listed.keys()].join(', '));
  const identity = { id, tag, files };
  const bundleId = createHash('sha256').update(JSON.stringify(identity)).digest('hex');
  return { ...identity, bundleId, dir };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const args = process.argv.slice(2);
    check([2, 4].includes(args.length), 'Usage: node .github/scripts/release-assets.mjs previous.json previous-dir [candidate.json candidate-dir]');
    const read = path => JSON.parse(readFileSync(path, 'utf8'));
    const previous = await inspectRelease(read(args[0]), args[1]);
    const candidate = args.length === 4 ? await inspectRelease(read(args[2]), args[3], previous) : null;
    console.log(JSON.stringify({ check: 'assets-only', previous, candidate },
      (key, value) => key === 'dir' ? undefined : value, 2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
