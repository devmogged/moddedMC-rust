import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("./engine-test-packages.sh", import.meta.url));
// The actual Engine job is Linux; these tests exercise its Bash commands.
// Do not silently skip a missing jq/grep on the hosted Linux Scripts job.
const shell = { skip: process.platform === "win32" };

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), "mmc engine discovery "));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const bin = join(root, "bin");
  mkdirSync(bin);
  const calls = join(root, "cargo-test-argv.txt");
  writeFileSync(join(bin, "cargo"), `#!/usr/bin/env bash
case "$1" in
  metadata)
    if [[ "\${FIXTURE_METADATA_FAIL:-0}" == 1 ]]; then exit 41; fi
    printf "%s" "$FIXTURE_METADATA"
    ;;
  test)
    printf "%s\\n" "$@" > "$FIXTURE_CARGO_ARGS"
    if [[ "\${FIXTURE_TEST_FAIL:-0}" == 1 ]]; then exit 45; fi
    ;;
  *) exit 99 ;;
esac
`, { mode: 0o700 });

  return {
    root,
    bin,
    calls,
    pkg(name, source) {
      const path = join(root, name);
      mkdirSync(path);
      const manifest = join(path, "Cargo.toml");
      writeFileSync(manifest, "[package]\n");
      writeFileSync(join(path, "fixture.rs"), source);
      return { name, manifest_path: manifest };
    },
    run(metadata, extra = {}) {
      const result = spawnSync("bash", [script], {
        cwd: root,
        env: {
          ...process.env,
          PATH: bin + delimiter + process.env.PATH,
          FIXTURE_METADATA: typeof metadata === "string" ? metadata : JSON.stringify(metadata),
          FIXTURE_CARGO_ARGS: calls,
          FIXTURE_METADATA_FAIL: "0",
          FIXTURE_TEST_FAIL: "0",
          ...extra,
        },
        encoding: "utf8",
      });
      assert.ifError(result.error);
      return result;
    },
  };
}

function failedWithoutTests(result, f, diagnostic) {
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, diagnostic);
  assert.doesNotMatch(result.stdout, /No engine unit\/integration tests present/);
  assert.equal(existsSync(f.calls), false);
}

test("engine discovery selects ordinary and qualified test attributes in metadata order", shell, (t) => {
  const f = fixture(t);
  const host = f.pkg("host-tests", "#[test]\nfn one() {}\n");
  const empty = f.pkg("empty", "fn helper() {}\n");
  const bot = f.pkg("bot-tests", "#[tokio::test]\nasync fn two() {}\n");
  const result = f.run({ packages: [host, empty, bot] });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /Selected engine test packages: host-tests bot-tests/);
  assert.deepEqual(readFileSync(f.calls, "utf8").trimEnd().split("\n"),
    ["test", "-p", "host-tests", "-p", "bot-tests", "--lib", "--bins", "--tests"]);
});

test("genuine zero packages or zero matching tests skip without running cargo test", shell, (t) => {
  const f = fixture(t);
  const empty = f.pkg("empty", "fn helper() {}\n");
  for (const packages of [[], [empty]]) {
    const result = f.run({ packages });
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /No engine unit\/integration tests present/);
    assert.equal(existsSync(f.calls), false);
  }
});

test("metadata command failure cannot become an empty successful test list", shell, (t) => {
  const f = fixture(t);
  failedWithoutTests(f.run({ packages: [] }, { FIXTURE_METADATA_FAIL: "1" }),
    f, /cargo metadata/);
});

test("malformed or missing metadata cannot become an empty successful test list", shell, (t) => {
  const f = fixture(t);
  for (const data of ["", "{", "{}", { packages: null }, { packages: [{ name: "invalid" }] }]) {
    failedWithoutTests(f.run(data), f, /jq/);
  }
});

test("jq execution failure cannot become an empty successful test list", shell, (t) => {
  const f = fixture(t);
  writeFileSync(join(f.bin, "jq"), "#!/usr/bin/env bash\nexit 43\n", { mode: 0o700 });
  failedWithoutTests(f.run({ packages: [] }), f, /jq/);
});

test("invalid manifest paths fail discovery before package scanning", shell, (t) => {
  const f = fixture(t);
  const first = f.pkg("host-tests", "#[test]\nfn one() {}\n");
  const empty = join(f.root, "empty-parent");
  mkdirSync(empty);
  const linked = join(empty, "linked.toml");
  symlinkSync(first.manifest_path, linked);
  for (const manifest_path of [join(empty, "Cargo.toml"), "host-tests/Cargo.toml", linked]) {
    failedWithoutTests(f.run({ packages: [{ name: first.name, manifest_path }] }),
      f, /Invalid or unavailable manifest/);
  }
  failedWithoutTests(f.run({ packages: [{ ...first, manifest_path: first.manifest_path + "\0" }] }),
    f, /jq/);
});

test("grep discovery error fails even after an earlier test package matched", shell, (t) => {
  const f = fixture(t);
  const first = f.pkg("host-tests", "#[test]\nfn one() {}\n");
  const second = f.pkg("bot-tests", "#[tokio::test]\nasync fn two() {}\n");
  // Both manifests really exist. Simulate a succeeded inspection followed
  // by a failed read (not grep's ordinary no-match status).
  writeFileSync(join(f.bin, "grep"), "#!/usr/bin/env bash\nif [[ \"$*\" == *host-tests ]]; then exit 0; fi\nexit 2\n",
    { mode: 0o700 });
  failedWithoutTests(f.run({ packages: [first, second] }), f, /grep exit 2/);
});

test("selected cargo test failures propagate", shell, (t) => {
  const f = fixture(t);
  const first = f.pkg("host-tests", "#[test]\nfn one() {}\n");
  const result = f.run({ packages: [first] }, { FIXTURE_TEST_FAIL: "1" });
  assert.equal(result.status, 45);
  assert.equal(existsSync(f.calls), true);
});
