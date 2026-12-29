import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import test from "node:test";

const release = JSON.parse(execFileSync("python", ["-c",
  "import json, sys, yaml; print(json.dumps(yaml.load(sys.stdin.read(), Loader=yaml.BaseLoader)))"],
{ input: readFileSync(new URL("../workflows/release.yml", import.meta.url)), encoding: "utf8" }));
const steps = release.jobs.windows.steps;
const appRelease = steps.findIndex(step => step.uses?.startsWith("tauri-apps/tauri-action@"));
const assetUpload = steps.findIndex(step => step.run?.includes("release_candidate.py stage-runtime"));
const guard = steps.findIndex(step => step.name === "Prepare the workflow-owned release draft");
const verify = steps.findIndex(step => step.name === "Verify the complete remote draft against the tagged build");
const promote = steps.findIndex(step => step.name === "Publish the verified draft");

test("the Companion staging work does not change the tag-gated release or payload destination", () => {
  assert.deepEqual(Object.keys(release.on).sort(), ["push", "workflow_dispatch"]);
  assert.deepEqual(release.on.push.tags, ["v*"]);
  assert.equal(release.on.workflow_dispatch.inputs.tag.required, "true");
  assert.equal(release.permissions.contents, "read");
  assert.equal(release.jobs.windows.permissions.contents, "write");
  assert.ok(guard >= 0 && guard < appRelease && appRelease < assetUpload);
  assert.ok(assetUpload < verify && verify < promote && promote === steps.length - 1);
  assert.equal(steps[appRelease].with.releaseDraft, "true");
  assert.equal(steps[appRelease].with.releaseId, "${{ steps.candidate.outputs.release_id }}");
  assert.equal(steps[appRelease].with.tagName, undefined);
  assert.equal(steps[appRelease].env.GITHUB_TOKEN, "${{ github.token }}");
  assert.doesNotMatch(steps[assetUpload].run, /gh release upload/);
});

test("only a successful exact-draft verification can publish", () => {
  assert.equal(steps[appRelease].id, "app");
  assert.equal(steps[guard].id, "candidate");
  assert.match(steps[guard].run, /release_candidate\.py prepare/);
  assert.match(steps[assetUpload].run, /stage-runtime --release-id \$env:RELEASE_ID/);
  assert.match(steps[assetUpload].run, /if \(\$LASTEXITCODE -ne 0\) \{ throw 'Could not stage the full runtime candidate'/);
  assert.match(steps[verify].run, /release_candidate\.py verify --release-id \$env:RELEASE_ID --receipt/);
  assert.match(steps[promote].run, /release_candidate\.py promote --release-id \$env:RELEASE_ID --receipt/);
  assert.equal(steps[verify].env.APP_ARTIFACTS, "${{ steps.app.outputs.artifactPaths }}");
  for (const index of [assetUpload, verify, promote]) {
    assert.equal(steps[index].env.RELEASE_ID, "${{ steps.candidate.outputs.release_id }}");
  }
  for (const index of [guard, appRelease, assetUpload, verify, promote]) {
    assert.equal(steps[index].if, undefined);
    assert.equal(steps[index]["continue-on-error"], undefined);
  }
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
