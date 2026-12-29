# Opt-in cooking-pot mining GUI readiness (#4502)

**Prepared, not run.** This is the previously unmerged #3779 mining scene
(`6cf027ac`, `tests/client/farmersdelight-cooking-pot-mining.txt`) adapted to
the current merged #4920 native pot material and #5042 reserved brewing-stand
mining descriptor. The existing #4920 stock native proof measured all 24
logical pot states (.5 strength, 6 resistance, no correct-tool requirement)
and actual dry/wet custody; the older #3779 exact pack receipt witnessed
all 24 logical states and the five lantern identifiers on 12 shared wires.
Neither is a new current-build graphical test. The ordinary current
`tests/client/farmersdelight-cooking-pot.txt` scene checks the menu/food,
not the actual mining behavior in both physical templates.

This remains opt-in outside default client discovery. Before a separately
authorized graphical run, select a clean matching app/engine build containing
both fixes (merged #4920 and #5042), verify actual engine gitlink and matching
host/bot/harness, ordinary self-contained FD .mmc, Companion/testkit or pinned
client bundle identities; retain full commit and artifact SHA-256 receipts.
Do not substitute an old frozen preview or private asset overlay. Use an
isolated `X:\Dots Work` profile/run and free ports, existing graphical
machine-wide slot, and verified normal packaged resource delivery. No
external asset/audio fetch or user launcher is needed for this preparation.

```text
moddedmc-harness client tests/fixtures/farmersdelight-cooking-pot-mining/scenario.txt --subject <matching-pack-dev> --bot <matching-bot> --subject-mods <isolated-exact-pack-dir> --client-launcher <matching-isolated-launcher> --run-root <new-owned-run-root> --port <unused-game-port>
python scripts/check_fd_pot_mining_receipt.py <actual-run>/report.json
```

### What a future actual run must establish

- Separate exact dry cauldron-template and wet stone-slab-template logical
  pot cells, positive baked cooking-pot model, actual issued vanilla tripwire
  carrier, emitted terrain geometry and collision, real client aim. Retain
  distinct dry/wet 1280×720 screenshots for visual inspection. A shared
  tripwire wire's raw vanilla fluid state is not a logical waterlogged-state
  witness; inspect the actual wet/dry picture and verify the authoritative
  wet state and actual level-0 water restoration.
- Same empty Survival hand in dry and wet cohorts. Short five-tick attack
  produces actual **lantern hit**, intact pot and no item. Distinct held
  attack samples observe the real client's destruction overlay in increasing
  ranges 0–4 then 5–8 while the key remains held, followed by release,
  cleared overlay and authoritative intact/no payout. These are observed
  crack stages, not a synthetic damage-progress float or guaranteed timing.
  Completed twenty-tick attack must produce **lantern break**, exact
  authoritative air/level-0 water and one paid pot in inventory, no surplus.
- Independently prepared wet pot and marked pickaxe damage11→12, one paid
  pot and restored level-0 water. Ordinary stock tripwire/string is still
  targeted as a real raw tripwire and breaks from just one client attack tick.
  This is an ordinary mining control, not proof of absent sound events.

The current testkit `assert_sound` reads actual SoundEngine
`PlayResult.STARTED` events. Its omitted `since_tick` uses the beginning
of the preceding client command. Every lantern assertion immediately follows
its own attack, not a session-wide `since_tick:0` window. The report checker
independently requires five positive, strictly later STARTED ticks, the exact
source-step and matched console order, real captured crack stages and model
results, exact command-owned item counts, and both screenshot receipts.
The SoundEngine receipt has no positional payload, hardware-audibility or
negative sound-count assertion; do not claim a microphone recording, absence
of all other cues, or all five original stock sound actions from these
hit/break checks. Separate unheated isolated specimens and actual aim/blocks
attribute the controlled attack, not a raw sound-position record.

Only synthetically validate report shape and failure discrimination in CI.
The actual graphical procedure must still be executed on a qualified exact
build; a report without actual matching artifact provenance or wet/dry
manual visual review is incomplete. Do not close #4502 on preparation alone.
