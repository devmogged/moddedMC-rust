import assert from "node:assert/strict";
import test from "node:test";
import { changesRequested, classify, decide, isReviewExempt } from "./merge-lane.mjs";

test("the riskiest path decides the lane", () => {
  assert.equal(classify(["mods/quark/src/lib.rs", "tests/scenarios/quark.txt", "docs/BUJA.md"]).lane, "fast");
  assert.equal(classify(["mods/quark/src/lib.rs", "tests/client/quark.txt"]).lane, "visual");
  assert.equal(classify(["tests/client/quark.txt", "engine/pumpkin"]).lane, "caution");
  assert.equal(classify(["mods/create/resources/assets/create/lang/en_us.json"]).lane, "visual");
  assert.equal(classify(["mods/create/resources/data/create/recipes/x.json"]).lane, "fast");
});

test("contracts, gates, saves and instructions are caution", () => {
  for (const path of ["api/src/abi.rs", "engine/moddedmc-host/src/lib.rs", "companion/build.gradle",
    "packs/buja/pack.lock", ".github/scripts/merge-lane.mjs", "scripts/repo-rules.mjs",
    "scripts/perf-gate.mjs", "Cargo.toml", "rust-toolchain.toml", "AGENTS.md", ".agents/skills/x/SKILL.md"]) {
    assert.equal(classify([path]).lane, "caution", path);
  }
  // A routine lockfile entry or a port's own manifest is not a contract change.
  assert.equal(classify(["Cargo.lock", "mods/curios/Cargo.toml"]).lane, "fast");
});

test("the reasons name each contract once with an example path", () => {
  const { why } = classify(["api/src/abi.rs", "api/src/services.rs", "engine/pumpkin"]);
  assert.deepEqual(why, ["mod ABI and SDK (api/src/abi.rs)", "engine, host or engine pin (engine/pumpkin)"]);
});

test("only an unreviewed caution head fails, and only when enforced", () => {
  assert.equal(decide("fast", [], true).ok, true);
  assert.equal(decide("visual", [], true).ok, true);
  assert.equal(decide("caution", ["reviewed"], true).ok, true);
  assert.equal(decide("caution", [], true).ok, false);
  assert.equal(decide("caution", [], false).ok, true);
  assert.match(decide("caution", [], false).note, /dry run/);
});

test("an outside contributor's PR needs a reviewed head in every lane, enforced or not", () => {
  assert.equal(decide("fast", [], false, true).ok, false);
  assert.equal(decide("caution", [], false, true).ok, false);
  assert.match(decide("fast", [], false, true).note, /outside contributor/);
  assert.equal(decide("fast", ["reviewed"], false, true).ok, true);
});

test("a dev's change request blocks until a dev approves after it", () => {
  const dev = (login) => login !== "stranger";
  const review = (login, state, minute) => ({ user: { login }, state, submitted_at: `2026-12-10T10:${String(minute).padStart(2, "0")}:00Z` });
  const request = review("lead", "CHANGES_REQUESTED", 10);
  assert.equal(changesRequested([request], "author", dev), true);
  assert.equal(changesRequested([review("other", "APPROVED", 5), request], "author", dev), true);
  assert.equal(changesRequested([request, review("other", "APPROVED", 20)], "author", dev), false);
  assert.equal(changesRequested([request, review("lead", "DISMISSED", 20)], "author", dev), false);
  assert.equal(changesRequested([request, review("lead", "COMMENTED", 20)], "author", dev), true);
  assert.equal(changesRequested([request, review("author", "APPROVED", 20)], "author", dev), true);
  assert.equal(changesRequested([review("stranger", "CHANGES_REQUESTED", 10)], "author", dev), false);
  assert.equal(decide("fast", ["reviewed"], false, false, true).ok, false);
});

test("Noel-Alex and sting-raider do not need a reviewer or reviewed label in caution lane", () => {
  for (const owner of ["Noel-Alex", "noel-alex", "sting-raider", "STING-RAIDER"]) {
    assert.equal(isReviewExempt(owner), true, owner);
    assert.deepEqual(decide("caution", [], true, false, false, owner), { ok: true, note: "" });
    assert.deepEqual(decide("caution", [], false, false, false, owner), { ok: true, note: "" });
    // Explicit standing change request still blocks until resolved.
    assert.equal(decide("caution", [], true, false, true, owner).ok, false);
  }
  assert.equal(isReviewExempt("other-dev"), false);
  assert.equal(decide("caution", [], true, false, false, "other-dev").ok, false);
});
