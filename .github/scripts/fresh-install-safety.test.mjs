import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import test from "node:test";

const pwsh = spawnSync("pwsh", ["-NoProfile", "--version"], { encoding: "utf8" });
const fixture = fileURLToPath(new URL("../../scripts/fresh-install-safety.test.ps1", import.meta.url));

test("fresh-install admission rejects normal profiles, active networks and previous installs", {
  skip: pwsh.error && !process.env.CI ? "PowerShell unavailable on this local test computer" : false,
}, () => {
  assert.equal(pwsh.status, 0, "PowerShell is required for the hosted fixture test");
  assert.match(execFileSync("pwsh", ["-NoProfile", "-File", fixture], { encoding: "utf8" }),
    /Disposable profile and test port admission fixtures passed/);
});
