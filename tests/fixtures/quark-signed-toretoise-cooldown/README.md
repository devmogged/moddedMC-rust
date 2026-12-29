# Quark signed Toretoise cooldown readiness

This is an authored **unrun** native fixture for the held signed-cooldown
draft. It leaves the existing ordinary Toretoise scene and production
source unchanged. Use the ordinary positive-cooldown scene as a separate
matched control; these new checks do not replace its observations.

The configured `cooldownTicks` is -7, with the released chance-one regrowth
control. A real Survival egg spawns the native carrier. The scene checks
one ordinary Silk Touch harvest, an actual paid taming feed, and a paid
regrowth feed using the same marked stack of four glow berries. It reads
the registered entity's actual UUID and raw state before saving and again
on a second cold boot. The same ore state and signed -7 must persist, and
the player must still hold two berries with the identical custom mark.
Nothing reconstructs the entity, writes its custom state, or replaces
the paid stack after the first boot.

A further ordinary pickaxe harvest clears its ore without resetting the
cooldown. A recognized feed still costs one berry in the existing native
interaction, but the negative state must refuse *regrowth*: no newly
grown ore, cooldown unchanged, exactly one marked berry remains. Read it
again after two independently completed frozen overworld fences separated
by exactly 120 actual game ticks. This checks the observed state sequence,
not the internal execution count of a particular actor callback. Both
harvests witness one nearby item entity and read its actual item identity
and positive stack count; the raw verifier matches the identity to the
preceding owned ore type. The loose test drops are disposed of in the
fresh controlled arena after their observations, so this is not a player
pickup or exact randomized loot yield test. Pickaxe wear is observed
at one and two paid harvesting uses. No audio/GUI assertion.

The `data.moddedmc.state` query is the current host's persisted
`NbtTag::ByteArray` of serde JSON fields (the native owned state, not a
network display inference). Pinned d06740eb's actual data command prints
signed byte suffixes and caps at 128 bytes; this state is much shorter.
The checker decodes complete ASCII JSON itself, rejects folded/malformed
states, duplicate keys, wrong field types and ranges, checks the signed
value/ore/taming transitions, and requires identical real UUID IntArrays
for every observation. It checks exact copied configuration bytes, both
same-package boot identities, ordered conditioned paid-state markers,
the save receipt, both completed tick fences and exact raw state replies.
Synthetic log validation alone is not a real paid/custody/restart test.

## Future verification (authorized isolated matched runtime only)

Use an exact current matched native host, pack-dev, bot and Quark package
for the held draft commit and engine gitlink. Do not reuse a stale preview,
an ordinary launcher profile, public relay, fetch external media, or
weaken platform admission. Use a supported existing disabled-updater/no-
outbound test environment, a fresh private world and actual unused port
including its resource-pack listener. From the repo root with all
matching private builds already available:

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-signed-toretoise-cooldown.txt -RunDir run/quark-signed-toretoise-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
python tests/fixtures/quark-signed-toretoise-cooldown/verify.py run/quark-signed-toretoise-proof
```

The displayed port is only an example; use an actually free pair. Keep
the exact matched host/bot/package SHA evidence, both normal process
exits, retained stage config, scenario log, actual harness PASS and raw
checker result. The synthetic tests never launch a server. No actual
gameplay, paid/refusal, pickup/custody, source/original-client parity or
restart acceptance has been run by adding the fixture.

The raw receipt also requires two normal native process exits: the first after the warm save and before staging the second package, the second after the final cold observation. Known native save, flush, sync, write and map-task failures invalidate either boot even if the executable exits 0. A normal registered trapped chest is exempt only when its entire timestamped INFO line matches the real engine format. These checks do not replace an actual successful interaction run.

Each conditional stage waits for its canonical plain server announcement. A second unsigned chat copy of the same announcement is not a separate stage and cannot substitute for the plain echo; a repeated plain stage is rejected.
