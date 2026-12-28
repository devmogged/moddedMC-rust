# Mossback saved byte interpretation (opt-in held acceptance)

Related issue: #201; umbrella remains open. This is an authored paired fixture and inert receipt-checker tests only. No server, bot or stock client was run to prepare it. The scope is the saved `BabyMossback` byte on the existing captured-item use path, not capture/throw motion, landing, toxin, effects, sound, growth timing or ordinary play.

The existing pinned Saints 0.9.88 item release route reads the saved bit; the Rust correction admits any nonzero actual NBT Byte while retaining the old behavior for absent/invalid/non-Byte tags. It does not attempt Java's broader numeric conversion. The six one-item cases are absent, Byte 0, Byte 1, Byte -1, Byte 2, and Int 1 (native wrong-type control). Expected saved `Age` Int values, in that order:

| arm | absent | 0b | 1b | -1b | 2b | Int 1 |
|---|---:|---:|---:|---:|---:|---:|
| baseline | 0 | 0 | -24000 | 0 | 0 | 0 |
| candidate | 0 | 0 | -24000 | -24000 | -24000 | 0 |

Both arms freeze before the first game tick. In the pinned engine, the frozen server iteration still processes player and network input (server/mod.rs 039459df, lines 2509–2525 and 2544–2567); SUseItem dispatch reaches the ordinary direct handler (net/java/play/use_item.rs 88911837, lines 8–33 and 119–126). The existing mod's actual roster/spawn path is synchronous and the Native wolf carrier can expose an ageable body; engine ageable.rs 1c5a365b line 178 and 325–342 and mob/mod.rs 9bba05df lines 4935–4951 write `Age` as Int. The existing item reader/age setter and runtime path are unchanged apart from the scoped bit interpretation. This authored expectation is not evidence that the scenario has actually processed a use while frozen.

Six distinct forced-loaded test regions, spaced 16 blocks apart, avoid an unrelated actor or repeated selection. No Mossback is summoned by command, moved, killed, or otherwise mutated after use by the fixture. The single fixture player is teleported to each region. Each case admits precisely one prepared stack to hotbar 0, checks its saved ID/count and actual typed bit (or confirmed absence), actual selected slot and read-only whole-player item count, and presents one use packet. There must be one matching logical Mossback in the empty region, a wolf carrier with the expected saved Int age, the same raw actor UUID before and after the age query, exactly the cumulative number of logical Mossbacks, and empty saved player inventory afterward. The verifier requires six distinct actor UUIDs and the exact offline player identity. Positive health/landing, output effects, extra world/cursor custody and later cold growth are outside the claim; no game step is requested. Completed tokens 701–707 and adjoining ordinary time queries must all return the same actual age within each frozen arm. The initial age is not assumed to be zero.

## Future matched execution

Use exact baseline product tree `84f43b5e7557d7e43ef7c06567ad8edd7a3d9a06` and candidate product `f15722f0db3fb5b93271f81cf34581ceada1577d` (sole changed product blob 15ec5f36), the same exact compatible host and bot and engine `d06740ebd2739f98afb125ea2f076abf1cb89037` (Minecraft 26.4.1). Build and execute on an authorized isolated computer using ordinary packaged-only builds of the existing tracked Saints crate; no original-assets feature, no external asset JAR or audio/media retrieval. Do not reuse an unverified release or earlier runtime. Require distinct package SHA-256 values and exact source/build receipts, identical host/bot hashes, same seed, and the reviewed fixture bytes.

For each arm, stage only its regular saints-dragons.mmc in a separate owned `-ModsDirectory`, and use the fixture's exact legacy `scripts/scenario.ps1` runner fe901fcf or independently proved compatible descendant (current main 0011c78e changes only the unrelated config-file destination guard). Example **future** arguments:

```
-Scenario tests/fixtures/saints-mossback-byte/<arm>.txt -RunDir run/<unique-absent-arm> -Exe <matched-host> -BotExe <matched-bot> -ModsDirectory <owned-package-folder> -Seed 8471 -Port <unused-owned-loopback-port> -Keep -NoCache -FailFast -PackagedAssetsOnly -RequiredMmcCount 1
```

These are isolated fresh owned worlds, never a previous player or world. Record input SHA-256 before and after, including both scene files, checker, exact server, bot and separate mod packages. Capture **both stdout/stderr** and real PowerShell exit status in the owned receipt folder, preserving even failures. Retain the complete actual scenario.log, run world/mods, transcript, exit status and input/output SHA-256 manifests. Recompute and verify retained hashes before acceptance. Normal stop, console drain, absence of the four exact native save/flush/chunk/region failure strings and absence of local asset JAR admission/failure lines are mandatory. Do not run if exact source/package provenance or safe isolated execution is missing.

Check each actual retained raw log and complete transcript with the independently computed package digest and exit status (plain 0 on success):

```
python scripts/saints_mossback_byte_receipt.py baseline <transcript> <scenario.log> <sha256> <exit-code-file>
python scripts/saints_mossback_byte_receipt.py candidate <transcript> <scenario.log> <sha256> <exit-code-file>
```

The checker uses the complete selected arm, ordered forward-only actual log replies, the native package/one-normal-boot and terminal raw-log-digest receipts, typed input/Int age responses, the distinct identity pairs and unchanged completed/ordinary frozen clock. Review both actual results and matched build provenance, not synthetic test strings. If frozen use cannot be processed, if `Age` or any typed identity/stack receipt is absent, or if a required actual package/media-free build is unavailable, this remains held rather than stepping the clock or substituting a guessed observation. No actual gameplay, consumption/custody, growth or broader Java numeric parity has been qualified.
