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

test("the Companion staging work does not change the tag-only release or payload destination", () => {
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
