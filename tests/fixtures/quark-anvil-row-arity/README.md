# Quark anvil repair-row arity readiness

This authored **unrun** isolated native scene supplements the held row-arity draft.
The existing `quark-anvil-config.txt` and graphical `quark-anvil-tweaks.txt`
scenes remain unchanged and separate controls.

The only two authored override rows share the release's exact delimiter grammar:

- `diamond_pickaxe=emerald,minecraft:amethyst_shard=invalid` has an interior
  extra separator and must be rejected as a whole. Ordinary emerald insertion
  must leave output empty; the marked tool and emerald must return to their
  original slots with no level debit. The vanilla diamond fallback must still
  accept one marked diamond, repair damage 800 to 410 and charge one level.
- `netherite_pickaxe=emerald,minecraft:amethyst_shard==` ends in empty Java
  split fields, so both materials remain admitted. Preview the first emerald
  with no output take, return it to its original slot, then actually pay the
  last marked amethyst. Damage 800 must become 293 and one more level must be
  charged. The returned emerald and already paid diamond pickaxe remain intact.

The exact existing anvil bot slot layout is used, with a new block before the
second ordinary use so random anvil wear cannot invalidate it. There are
exactly two output takes, five initial marked stacks and no replacement after
those initial writes. The full raw player-inventory list (not a partially
matched component or inferred output slot) is retained after all six
conditional markers, together with the actual XP query and paid damage
receipts. The intermediate first-preview inventory omits the netherite input
because it is still in the open anvil menu; this is not a no-loss inference
from that one list. The subsequent bot take and full paid inventory are
required. Both marked repaired tools and the marker-bearing emerald must
persist into the second normal boot, without recreating inventory or arena.
The verifier rejects duplicate identities/slots, unexpected items, wrong
counts, missing original markers, wrong damage/XP, mixed package hashes,
folded NBT, reordered receipts and nonnormal stops. It intentionally does not
claim a new repair-cost/component normalization contract outside the tested
identities, marked custom data and damage.

## Future verification (authorized matched isolated runtime only)

Use the exact matching current private pack-dev, headless bot, Quark .mmc,
draft head and engine pin, already staged without additional media. Require a
fresh private run directory, actually unused game/pack ports, and existing
supported disabled-updater/no-outbound test environment. From the repo root,
with those matched artifacts already available:

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-anvil-row-arity.txt -RunDir run/quark-anvil-row-arity-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
python tests/fixtures/quark-anvil-row-arity/verify.py run/quark-anvil-row-arity-proof
```

Use an actually unused port, not automatically the example. The separate
checker requires exact copied configuration bytes, complete ordered raw
inventory/XP/damage receipts, both successful normal stops and equal package
SHA-256. It rejects the pinned engine's known save, flush, write, sync and
map-task errors even if the process exits 0. The checker cannot observe the bot's preview/output-click assertions
itself, and cannot prove the matching host/bot executable identities or that
the original Java client was tested. Retain independent actual scenario PASS,
full raw log, matched artifact hashes and complete process exit evidence.
Synthetic checker tests do not start a game. No actual paid/refusal, custody,
restart, graphical or whole-mod parity has been proved by adding this
fixture; the draft remains held for real matched acceptance.
