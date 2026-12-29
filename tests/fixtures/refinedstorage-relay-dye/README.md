# Actual Relay in-world dye dispatch control (#46)

**Opt-in, unrun fixture only.** The exact held product
`c904b485695177c7486ef15a22a7ab6a3bc04700` corrects the separately
registered Relay palette and the actual native crouch-held dispatch
admission. The existing `tests/scenarios/refinedstorage-world-dyes.txt`
(df9902e3), `refinedstorage-release-catalog.txt` (0649f8d3) and
`refinedstorage-relay-restart.txt` (1494ba71) remain unchanged. Recipe
recolor of a crafted Relay and ordinary Controller dyes do not establish
these in-world Relay paths.

The released 3.2.1 exact source
`refinedmods/refinedstorage2@fd249f18ab285fdbbf73beaef6044a7879638b07`
uses all sixteen actual registered Relay colors, default light blue, and
one Survival dye debit for a different color, preserving state. Current
native host content 8547fa9c and engine d067 use_item_on62b4a2fe require
the explicit registered sneak-use flag; only actual Relays join the
already-admitted Managers. The native Relay path now returns Pass for
non-dyes and the same color **before** generic held-wireless/menu logic,
preserving the former skipped block path. Both empty hands and ordinary
non-sneak keep existing handling. This fixture discriminates those exact
stable player interactions, not arbitrary permissions or concurrent
hand/target changes.

## Discriminating observations

- Use the existing Relay arena topology: Creative Controller at
  (1025,100,1025), actual east Relay at (1026,100,1025), 1k Storage Block at
  (1027,100,1025), low-signal mode `rm:2`. The real active property must
  become true before the one authored nested typed preimage
  `RelayDyeProof:{Token:731,Keep:1b}` is staged. Subsequent unique
  conditional markers require the actual colored state, active/direction
  and selected typed fields, not complete NBT byte equivalence.
- In Survival, the first actual crouch-held red dye changes the base Relay
  to red and pays exactly one of two uniquely marked dyes. The second
  same-red use leaves the remaining dye, block state and typed preimage
  unchanged. No menu is open according to the actual bot's closed-menu
  generation observation after its block ACK.
- Distinct clicked-empty main hand control: the real prior red dye remains
  in hotbar 0, selected hotbar 8 is empty (typed actual SelectedItemSlot Int 8 before and after), marked stick stack in actual
  offhand (named slot weapon.offhand / saved Slot:-106b). The explicit
  main-hand use must preserve both real stacks, leave main empty, preserve
  the Relay and not open a menu. The fixture explicitly clears this
  authored offhand preimage after observing it.
- While still Survival, crouch-use marked polished andesite on the north
  face of the red Relay. Its actual ordinary adjacent block placement and
  one-item debit must occur, not a Relay menu open. Only the known
  disposable placed block is removed by command *after* that receipt;
  this is not a refund/recovery claim. Separate actual non-sneak empty-hand
  use must now open a newer complete 90-slot native menu and show the
  Low-signal redstone item in real slot 45; close normally. It is not
  an inferred old-menu or generic GUI proof.
- Apply redstone above the Relay and observe actual low-signal inactive
  state. Different colored red→blue Survival use debits one uniquely
  marked dye while preserving inactive east and typed preimage. Creative
  blue→default light-blue use retains all three marked dyes and keeps the
  inactive state and same typed fields. Remove the signal, require active
  true, then a final independently paid Survival red-dye use re-establishes
  an actual red Relay for the cold control.
- Save, quit, normal stop, then cold boot the same world and same named
  player. No new block placement, NBT merge, item seeding, player teleport
  or mode change in the cold half. Require active east red Relay,
  exact selected rm/preimage and one retained marked Survival red dye.
  All three actual raw UUID int-array observations must match the exact
  deterministic offline `alice` UUID, including cold. The current pinned
  engine derives it from the MD5 of `OfflinePlayer:alice` (v3); the
  isolated runner explicitly disables online authentication. Native state and selected typed fields are not a proof of whole
  world or inventory equivalence.

The independently authored conditional receipts distinguish actual selected slot0 on paid/no-op held actions and typed SelectedItemSlot Int8 before and after the clicked-empty offhand and ordinary empty-hand menu arms; raw selected-slot replies accompany those boundaries. No selected slot is inferred from only the authored hotbar command.

All eight block-use receipts require real increasing bot ACKs in the
same first boot. Current bot main324cbb6a prints them only under
`MODDEDMC_BOT_HARNESS=1`; pinned current player768950dd processes
previous-tick ACK after the authoritative block flush and before the next
incoming packet batch. Actual cumulative menu generation receipts use
actions c182f32d and inventory84250bbf (no fabricated old menu). Require the
actual authored unique conditions, raw integer/byte block data and raw
UUID results, unchanged package digests, both normal save/stop receipts
and complete final console, including exact current native map/chunk/entity/region save failures in both boots but not ordinary network packet-close warnings; the source-only test verifies authored
structure and does not create these observations.

## Future matched isolated execution only

Use an already available matching exact 26.4.1 native server/bot and the
exact held Refined Storage package from a source/pin-matched build:
engine `8619917b0f2ba9c49119889b81b03e6a001c09d1`, fresh owned RunDir,
actually unused loopback game/pack ports, packaged-only mode. No artifact,
asset/media acquisition, real launch or access to a normal player profile
is part of this fixture. A later authorized PowerShell runner execution
must use `MODDEDMC_BOT_HARNESS=1` only in the isolated process/session,
`-Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1`,
`-Scenario tests/fixtures/refinedstorage-relay-dye/scene.txt`, and exact
matching executable/mod paths. Retain exact artifact SHA-256 receipts,
both raw boot/stop logs, overall actual PASS or failure, all markers,
raw typed/UUID and actual menu observations. Keep the existing ordinary
Relay/dye scenarios as separate controls.

No denied player authority, stale CAS/concurrent hand, permission
synchronization, pixel/artwork or real current game evidence has been
established. Those actual cases and the original broader issue remain
open. Do not infer that a synthetic static pass is an actual paid or
restart observation.
