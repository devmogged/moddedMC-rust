import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { readFileSync } from "node:fs";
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

const source = readFileSync(new URL("../../scripts/fresh-install-test.ps1", import.meta.url), "utf8");

test("fresh-install smoke gates all writes and keeps user app data intact", () => {
  const firstGuard = source.indexOf("Assert-FreshInstallProfile @admission");
  const lastGuard = source.lastIndexOf("Assert-FreshInstallProfile @admission");
  assert.ok(firstGuard >= 0 && firstGuard < source.indexOf("Get-ItemProperty -LiteralPath"));
  assert.ok(lastGuard < source.indexOf("New-Item -ItemType Directory -Path $root"));
  assert.match(source, /Parameter\(Mandatory\)\] \[string\] \$DisposableProfileRoot/);
  assert.match(source, /Get-CimInstance Win32_ComputerSystem/);
  assert.match(source, /Get-NetAdapter \| Where-Object Status -eq 'Up'/);
  assert.match(source, /Get-NetRoute \| Where-Object DestinationPrefix -in/);
  assert.doesNotMatch(source, /Rename-Item|Remove-Item[^\n]*\$appData/);
  assert.deepEqual([...source.matchAll(/Remove-Item[^\n]*/g)].map(m => m[0]),
    ["Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue"]);
  assert.ok(source.indexOf("$script:installAttempted = $true") < source.indexOf("Start-Process $installerCopy"));
  assert.match(source, /Copy-Item -LiteralPath \$copy\.Source -Destination \$copy\.Destination/);
  assert.match(source, /Get-FileHash -LiteralPath \$copy\.Destination -Algorithm SHA256/);
  assert.match(source, /Start-Process \$installerCopy -WorkingDirectory \$root/);
  assert.match(source, /Start-Process "\$root\\app\\moddedMC\.exe" -WorkingDirectory "\$root\\app"/);
  assert.doesNotMatch(source, /Start-Process \$Installer\b/);
  assert.match(source, /-InFile \$modCopy -ContentType application\/octet-stream/);
});

test("fresh-install smoke only sends local requests and stops its identified processes", () => {
  assert.doesNotMatch(source, /playit\/claim|https?:\/\/(?!127\.0\.0\.1)/i);
  assert.match(source, /if \(-not \(Test-AgentOwnsPort\)\) \{ throw/);
  assert.match(source, /Get-OwnedProcess 'moddedmc-agent' \$agentExe/);
  assert.match(source, /Test-OwnedPort 'moddedmc-server' \$exe \$Port/);
  assert.match(source, /if \(-not \$NonBlocking\) \{ throw \}/);
  assert.match(source, /if \(\$installAttempted\) \{\s*Check 'Uninstaller runs silently'/);
  assert.match(source, /-InputObject \$process -Force/);
  assert.match(source, /if \(\$name -cin \$allowed -and \$context.Request.HttpMethod -ceq 'GET'\)/);
  assert.match(source, /not an actual Minecraft gameplay join|Not an actual Minecraft gameplay join/);
});

test("fresh-install smoke stages the named candidate and requires its actual gzip transfers", () => {
  assert.match(source, /Parameter\(Mandatory\)\] \[string\] \$CandidateDirectory/);
  assert.match(source, /Parameter\(Mandatory\)\] \[string\] \$ReleaseTag/);
  assert.doesNotMatch(source, /v0\.0\.0-fresh/);
  assert.match(source, /rehearsal_candidate\.py'\) --source \$CandidateDirectory --destination "\$root\\release" --tag \$ReleaseTag/);
  assert.ok(source.indexOf("Check 'Stage exact candidate runtime payload'") < source.indexOf("Start-Process $installerCopy"));
  assert.match(source, /version -ceq \$ReleaseTag/);
  assert.match(source, /version\.txt" -ErrorAction SilentlyContinue\) -ceq \$ReleaseTag/);
  assert.match(source, /-ccontains 'moddedmc-server-windows-x86_64\.exe\.gz'/);
  assert.match(source, /-ccontains 'moddedmc-agent-windows-x86_64\.exe\.gz'/);
  assert.match(source, /Assert-FreshRuntimeDownloads -Completed \$requests -Attempted/);
  assert.match(source, /AppendAllText\(\$attempts, "\$name`n"\)/);
  assert.ok(source.lastIndexOf("Assert-FreshRuntimeDownloads -Completed") > source.indexOf("Stop-Job $listener"));
  assert.match(source, /Attempted loopback GETs: /);
  assert.match(source, /Runtime fixture receipt: /);
  assert.match(source, /Completed loopback GETs: /);
});
