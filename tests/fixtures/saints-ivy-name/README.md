# Ivy chosen-name metadata and cold memory (held, opt-in)

Related issue: #201; umbrella remains open. These are authored same-scene baseline/candidate controls, not actual gameplay or a GUI/text-appearance test. No server/client or real user save was accessed to prepare them. Do not use original dialogue text or audio/media as fixture input. The only text values authored here are synthetic nicknames.

The existing `p2-ivy-dialogue-screen.txt` (5f1f194d) supplies the exact open/close/reopen route and four choice_0 actions, then choice_1 to the name input and name_action callback. Use a single uniquely named fixture player and explicit known logical Ivy UUID [I;5755,20261228,6,1] with no other actor or name-entry action. Input and post-input screens remain actual native screen payloads, not a guessed screen image.

The existing strict fast runner ff2ffaf8 decodes fixture lines as UTF-8 and at lines 1286–1300 writes the bot child stdin with UTF-8 explicitly. Bot main324cbb6a lines 138–146 trims the **outside** of its command line, and screen_click lines 507–525 encodes the exact interior name as JSON on the existing screen custom payload. Host pack_screen a43972cf lines 194–216 and 359–379 checks the current token/allowed action, nonempty free text with the existing 128 UTF-16-unit/no-control limit, resolves the literal name suffix, and dispatches the actual menu callback. The native host menu route917a12a3 directly calls pack_screen::show inside that callback, whose replyTo metadata preserves the actual prior screen token. Native Ivy still validates the current actor/session/nonce/range and typed input. None of those product paths is changed here.

The four cases are authored as separate fresh owned scenes and run unchanged against each product. They use interior Unicode separators and an ASCII first/last input scalar so the command-line trim is not part of the comparison. The cutoff input is 49 lower-case n characters, a no-break space and Y; the candidate keeps the no-break space as its fiftieth countable scalar. (The candidate output ends in no-break space, not the input.)

| case | input | baseline metadata/saved name | candidate metadata/saved name |
|---|---|---|---|
| ascii | IvyProbeA + two ASCII spaces + IvyProbeB | IvyProbeA + one ASCII space + IvyProbeB | same |
| em | IvyProbeA + U+2003 + IvyProbeB | IvyProbeA + one ASCII space + IvyProbeB | preserve U+2003 |
| nbsp | IvyProbeA + U+00A0 + IvyProbeB | IvyProbeA + one ASCII space + IvyProbeB | preserve U+00A0 |
| cutoff | 49 n + U+00A0 + Y | 49 n + ASCII space + Y | 49 n + U+00A0 |

The fixture checks the actual server player/actor UUID and same logical Ivy on both boots, typed screen token/action chain and one exact bot packet acknowledgement. After the name action and on cold interaction the response must include the exact chosen value in the native **localization metadata** `state.body_localized[].name` and/or `state.choices[].label_localized.name` (existing Ivy localized_text function). The checker only examines those synthetic-name metadata fields, not the dialogue body or rendered text. The cold boot has no second name input or summon and must open the remembered interaction on the same player/actor. Native SavedData92b7f1cf registers the owner's key as `saints-dragons:ivy_memory` (module/package hyphen, unlike logical content IDs), uses a flat NBT byte-array archive at `world/moddedmc/saved_data.nbt`, and actual Ivy writes JSON PlayerMemory entries by offline player UUID. The checker decodes only that owned key and requires exactly one fixture player row, known=true and the exact expected stopped name. Other values are not interpreted. No general save/identity/atomicity claim.

## Future matched execution

Use exact baseline `8f587879ae9fafccdc64d9f6c3dd0058241f1057` and candidate product `1b68dec50875b39e53a3adc3beedba01b14af79d` (ivy.rs a70ca563), the same compatible host and bot and engine `d06740ebd2739f98afb125ea2f076abf1cb89037` (Minecraft 26.4.1). No old release substitution. Build ordinary tracked packaged-only mod inputs, no original-assets feature, external asset JAR or audio/media acquisition. Require exact distinct package hashes with build provenance and identical host/bot hashes. Do not attempt a build if required inputs cannot be obtained within that scope.

For each arm and case only, use the exact reviewed common steps and scene, a fresh absent owned run directory and unused owned loopback port, same seed, only that arm's regular saints-dragons.mmc in a separate owned ModsDirectory. Use the current compatible strict fast_scenario runner (ff2ffaf8 at product checkout, or independently proved compatible descendant). Use UTF-8 Python stdout/stderr capture (PYTHONIOENCODING=utf-8) and retain the actual process exit status. Example **future** arguments:

```
python scripts/fast_scenario.py tests/fixtures/saints-ivy-name/<case>.txt --mods-dir <owned-package-folder> --exe <matched-host> --bot-exe <matched-bot> --run-dir <unique-absent-owned-case> --port <unused-loopback-port> --seed 8471 --strict-proof --no-cache --keep-run-dir --required-mmc-count 1 --tier cold -j 1 --fail-fast
```

No warm pool, speculative cache, prior world/player, third-party assets or real user save. Preserve both complete normal boots and all stdout/stderr, the actual raw scenario.log, full run world/mods and exit-status file even on failure. Record and verify input hashes before/after (both helper files, the selected scenario, checker, host/bot and selected package) and output hashes after normal exit (raw log, own stopped archive, transcript, staged package). Retain only the owned fixture artifacts. Require exact same staged package each boot, strict-boot loaded count, normal stop and terminal rejection of all four native save/flush/chunk/region failure strings and native local-asset-JAR admission/failure messages. The raw log and owned archive are mandatory; no synthetic log may substitute for a real receipt.

After actual execution, independently calculate SHA256 for the package, raw scenario.log and stopped native archive, and record actual runner exit code as plain decimal 0 on success. Only run this read-only verifier for the fresh owned run:

```
python scripts/saints_ivy_name_receipt.py <baseline|candidate> <ascii|em|nbsp|cutoff> <transcript> <scenario.log> <run/world/moddedmc/saved_data.nbt> <package-sha256> <log-sha256> <archive-sha256> <exit-code-file>
```

The verifier binds every actual response to the complete expanded scene and forward-only raw boot log, checks token linkage and exact synthetic metadata before and after cold restart, then the own stopped key/UUID. It checks receipt structure, not source/package provenance by itself, and deliberately does not inspect any non-Ivy archive data. The static tests contain inert synthetic parser controls only. A missing callback, unexpected screen, absent localization-name field, wrong cold name or incomplete raw/stop/archive proof must fail closed; do not change the name or skip a check to manufacture acceptance. Actual name-entry/runtime, actor custody, rendered text/GUI and broader dialogue behavior remain unqualified.
