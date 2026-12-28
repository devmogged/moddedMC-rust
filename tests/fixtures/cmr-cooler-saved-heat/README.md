# CMR cooler saved decorations and creative heat cycle (opt-in)

Source-backed future paired native fixture for #5792, not a recorded game run.
Baseline means the exact pre-change CMR product; candidate means the complete
source-reviewed saved-decoration and heat-cycle product. Use the same current
26.4.1 host/bot, engine pin, two package identities, seed 2688 and fixture
bytes for both arms. Preserve both source checkpoints and artifact manifests.
Do not run with arbitrary current-main or old-preview packages.

## What the five placed coolers control

Each arm uses a fresh isolated arena and three **normal frozen** boots. The
first writes and asserts the synthetic BE preimages, then saves/stops. The
second proves the preimages survived a cold process before touching them; one
real player use per case follows, with a fresh native block ACK, exact typed
hand and cell preconditions and postconditions, neighbor-air refusal control,
foreign GuardToken and raw BE/inventory observations. CMR's content tick is
skipped while frozen, so the first interaction lazily loads the cold state
and the deliberately different block heat is not normalized by an ordinary
game tick before that interaction. This is a precondition to check, **not**
permission to repair or force a mismatched scene after it failed.

| Case | Frozen preimage | Baseline expected | Candidate expected |
|---|---|---|---|
| Byte zero | Normal fuel 400, both decorations Byte0 | Paid snow_block, fuel 2000, flags omitted | Same paid/fuel, flags canonical Byte1 |
| Valid non-Boolean NBT | Normal fuel 400, Goggles empty String, TrainHat empty Compound | Payment refused, saved data and exact marked hand retained | Paid snow_block, fuel 2000, both canonical Byte1 |
| Absent tags control | Normal fuel 400, no decorations | Paid snow_block, fuel 2000, no flags | Identical |
| Different block heat | Cooling block, no saved ordinary fuel | Creative cake retained, Cooling | Same retained cake, Freezing from actual block |
| Matched heat control | Cooling block and normal fuel 1600 | Creative cake retained, Freezing | Identical |

The creative actions require true creative-cooler marker and absent ordinary
fuel fields, not creative player mode. The same marked creative cake remains
in its original slot after both ordinary Survival actions. Three different
marked snow blocks begin in distinct slots; baseline has exactly one left,
candidate zero. No material is spawned, mined, thrown or used elsewhere.
Only the eight explicit divergent observation lines differ between arms; no
input, action, timing, common controls or save sequence changes. The third
boot reads the same persisted typed cells and player UUID/inventory without a
use or a new cell/hand setup. Each boot must retain equal actual completed and
ordinary Overworld game-time observations at its two boundaries; no assumed
starting age or cross-boot clock value.

This is an isolated authored state/interaction/readback diagnostic, not an
ordinary-world mismatch reproduction, crash atomicity proof, visual gear
inspection, full item inventory/cooler or original 1.21.1 parity. The
historical CMR normal fuel and goggles scenes only cover the canonical gear
writer, not these new preimages.

## Future execution prerequisites (not performed)

Use the existing `scripts/scenario.ps1` packaged-only mode and separate
fresh, absent RunDir for each arm. Prepare and verify independently authorized
exact matching host and bot binary SHA-256/source receipts and the two
ordinary `create.mmc`, `create-more-recipes.mmc` package manifests, same
Create hash and corresponding CMR before/after hashes. Do not acquire original
media, music, unrelated files or ambient asset JARs. If a matching permitted
package cannot be built or obtained, remain held. No default run-all entry.

For a future authorized run from the repo root, with explicit owned paths
already established, use a separate disposable PowerShell session. The
existing bot prints block acknowledgements only when `MODDEDMC_BOT_HARNESS`
is set; the runner itself does not set it, and this also keeps the bot in
manual rather than realtime movement mode. Set it only in the isolated run
shell, not machine-wide:

```powershell
# $Arm is baseline or candidate; $RunDir must not exist.
$env:MODDEDMC_BOT_HARNESS = '1'
# $ReceiptDir is an independently fresh owned output directory outside RunDir.
& pwsh -NoProfile -File scripts/scenario.ps1 `
    -Scenario "tests/fixtures/cmr-cooler-saved-heat/$Arm.txt" `
    -RunDir $RunDir -Keep -NoCache -FailFast -Seed 2688 `
    -Port $OwnedPort -Exe $ExactHost -BotExe $ExactBot `
    -ModsDirectory $ExactTwoPackageDirectory -RequiredMmcCount 2 `
    -PackagedAssetsOnly 2>&1 | Tee-Object -FilePath "$ReceiptDir/transcript.txt"
$LASTEXITCODE | Set-Content -Encoding ascii "$ReceiptDir/exit.txt"
```

Keep the full transcript, actual command exit status, raw `scenario.log`,
both package bytes and SHA-256 manifests, stopped world, exact input/host/bot
provenance and output hashes even on a failed arm. Do not rewrite logs or
reuse a failed run directory. Verify each arm with the independently recorded
digests, not hashes copied out of an arbitrary observed log:

```text
python scripts/cmr_cooler_saved_heat_receipt.py baseline --transcript <owned-transcript> --log <owned-raw-log> --create-sha256 <exact-create-sha> --cmr-sha256 <exact-baseline-cmr-sha> --exit-code-file <owned-status>
python scripts/cmr_cooler_saved_heat_receipt.py candidate --transcript <owned-transcript> --log <owned-raw-log> --create-sha256 <exact-create-sha> --cmr-sha256 <exact-candidate-cmr-sha> --exit-code-file <owned-status>
```

Both exact arms must pass. The checker requires the actual ordered authored
operations and awaited responses, forward raw-log witnesses in three
complete normal boot epochs, matching two-package hashes and packaged-only
terminal raw digest, both distinct cold login UUID observations, five
acknowledged actions, raw BE/inventory observations and exact within-boot
completed/ordinary clock pairs. The terminal rejection catches the pinned
native disk failure messages after the final normal stop. Independently
inspect actual raw typed fields/slots, pre/post state witnesses, unchanged
foreign sentinel and stopped package/world custody; the checker is not a
general forged-log/authenticity guarantee or a substitute for independent
artifact provenance. No GUI, audio or real game result is implied by
synthetic checker/unit tests.
