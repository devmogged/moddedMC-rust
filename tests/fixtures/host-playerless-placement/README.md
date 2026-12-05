# Playerless block-item placement

Build the standalone probe through the worktree build gate with its own target:

```powershell
& ..\build.ps1 cargo build --manifest-path tests\fixtures\host-playerless-placement\Cargo.toml
& tests\fixtures\host-playerless-placement\pack.ps1 -Library "$env:CARGO_TARGET_DIR\debug\host_playerless_placement_fixture.dll" -OutDir target\fixtures\host-542\mods
```

Run the matching server scenario and graphical client scenario using the
same server and probe artifact. Check exact state, item components, survival,
waterlogging, same-block merge, obstruction, no neighboring fallback, invalid
arguments and unloaded and out-of-border rejection. The door must create both
halves, an obstructed door must leave both cells untouched, and the named chest
must retain its exact custom name after restart. The player roster must remain
unchanged (zero in the console scenario, one in the graphical scenario).
The client must show the placed blocks in the world and no render errors.

Run `tests/scenarios/host-playerless-placement-journal.txt` with the same
artifact. It checks source/destination atomicity and stale/unchanged/overlapping
debit rejection, occupied and unsupported targets, and restart recovery before
commit, after commit and before retirement. The initial durable path accepts
plain vanilla single-cell blocks only; stateful hooks are not replayable yet.

The appended plan entry is exercised by
`tests/scenarios/host-playerless-placement-plan.txt` and
`tests/client/host-playerless-placement-plan.txt`. Pack the same fixture into
`target/fixtures/host-1986/mods`. The scenarios exercise a replaceable grass
cell, both door halves, component-bearing barrels and shulker boxes, stale
and unchanged source rejection, obstruction, survival and repeated crash
recovery. The original restricted journal scenario remains a regression.
