import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import test from "node:test";

const release = JSON.parse(execFileSync("python", ["-c",
  "import json, sys, yaml; print(json.dumps(yaml.load(sys.stdin.read(), Loader=yaml.BaseLoader)))"],
{ input: readFileSync(new URL("../workflows/release.yml", import.meta.url)), encoding: "utf8" }));
const steps = release.jobs.windows.steps;
const appRelease = steps.findIndex(step => step.uses?.startsWith("tauri-apps/tauri-action@"));
const assetUpload = steps.findIndex(step => step.run?.includes("gh release upload "));

test("the Companion staging work does not change the tag-gated release or payload destination", () => {
  assert.deepEqual(Object.keys(release.on).sort(), ["push", "workflow_dispatch"]);
  assert.deepEqual(release.on.push.tags, ["v*"]);
  assert.equal(release.on.workflow_dispatch.inputs.tag.required, "true");
  assert.equal(release.permissions.contents, "read");
  assert.equal(release.jobs.windows.permissions.contents, "write");
  assert.ok(appRelease >= 0 && assetUpload > appRelease);
  assert.equal(steps[appRelease].with.releaseDraft, "false");
  assert.ok(steps[assetUpload].run.includes("Get-ChildItem out -File"));
  assert.ok(steps[assetUpload].run.includes('gh release upload $env:TAG @assets --clobber'));
});

test("the production Companion is staged before the release can publish", () => {
  const build = steps.findIndex(step => step.name === "Build the companion");
  const stage = steps.findIndex(step =>
    step.run?.includes("Copy-Item -LiteralPath $jars[0].FullName -Destination out/moddedmc-companion.jar"));
  assert.ok(build >= 0 && stage > build, "the Companion must be built before it is staged");
  assert.ok(stage < appRelease && stage < assetUpload,
    "must reject a missing or ambiguous production Companion before publishing an installer");
  assert.equal(steps[stage].shell, "pwsh");
  assert.equal(steps[stage].if, undefined);
  assert.equal(steps[stage]["continue-on-error"], undefined);
  assert.ok(steps[stage].run.includes("Get-ChildItem companion/build/libs -File -Filter 'moddedmc-companion-*.jar'"));
  assert.ok(steps[stage].run.includes("Where-Object { $_.Name -notmatch '-(sources|dev|javadoc)\\.jar$' }"));
  assert.ok(steps[stage].run.includes("if ($jars.Count -ne 1) { throw 'Expected exactly one production companion JAR' }"));
});
