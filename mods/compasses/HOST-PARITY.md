# Remaining generic capability contracts

Source baselines:

- [Nature's Compass 26.3-3.3.1](https://github.com/MattCzyr/NaturesCompass/tree/2202890ba7eec2312e6ea5c7734b2847e6b3a1c7/src/main/java/com/chaosthedude/naturescompass)
- [Explorer's Compass 26.3-3.3.2](https://github.com/MattCzyr/ExplorersCompass/tree/3dcbd585fc100719fd6aac078941a818047395cc/src/main/java/com/chaosthedude/explorerscompass)
- [Stock 26.3 compass item definition](https://github.com/misode/mcmeta/blob/26.3-assets/assets/minecraft/items/compass.json)

These contracts distinguish source implementation from verified behavior.
The Compass mod currently uses only the published interfaces.

## Needle

Both upstream AngleState classes fall back to the level respawn position
outside the found state. They reconstruct a found target in the current
dimension using saved X/Z, which can point to unrelated coordinates after
a dimension transfer. The native adaptation intentionally stores the
actual generating dimension and preserves it on transfer. It must not
invent a successful lookup in another world.

The vanilla 26.3 item model selects between two compass range dispatches
by the presence of the lodestone tracker component. The frame thresholds
in the host's existing `compass_item_definition` already match those in
both vanilla branches. The shared host now implements the following
generic behavior:

1. Wrap the existing frame dispatch in a `minecraft:condition` with
   property `minecraft:has_component` and component
   `minecraft:lodestone_tracker`. Use a lodestone dispatch when true
   and a spawn dispatch when false.
2. Atomically remove the lodestone tracker data component when the existing
   held-item or player-stack compare-and-replace operation receives
   `target=None`. An empty target *inside* a present component is not
   equivalent: vanilla's predicate still selects the lodestone branch.
   The host's new `TrackerUpdate::Clear` removes the component in both
   held-item and inventory-CAS paths, with no extra ABI field.
3. Preserve the registered item-model identity on the wire. Its reverse
   mapping is how the client stack is reconstructed as the custom item.
   Do not select a different item model by mutating the server stack.

The mod's MCc1/MCc2 codec projects a tracker only in Found state, using the
saved dimension and exact locate position. It rejects coordinates outside
the host's horizontal bounds or the signed 12-bit wire Y field. Old or
malformed state is repaired on use even when the current catalog is empty.

Acceptance should check both component presence and its exact target,
including reset, active search, failure, successful search, hand swap,
restart, and cross-dimension transfer. Existing `expect tracker none`
checks only absence of a target, not absence of the component. Real
stock-client needle animation remains a separate visual verification.
The shared bot now provides `expect tracker SLOT absent`, which requires
the entire component to be missing and rejects a present tracker with
an empty target. Negative, same-item and extended interrupted fixtures
passed this strict assertion on idle/reset/searching/restarted stacks
on the coordinated optimized host and 221,308-byte Compass package.
The host model-definition unit test checks the conditional property,
component name, two target kinds and equality of all 33 frame entries.
It does not substitute for checking the resource pack actually delivered
to a stock client, or the actual presence of the component on the wire.
The tracking client scenario in #2126 exercised the delivered items across
reconnect and restart. Its new GUI model assertions compare both native items
with the vanilla compass using the same stack components, before and after
finding a target. They compare the baked sprite and geometry for the current
view. Side-by-side needle animation and direction after changing dimensions
still require visual review.

## Dimension catalog

Source `BiomeUtils.getAllowedBiomeIds` and
`StructureUtils.getAllowedStructureIds` enumerate global registries and
filter hidden/blacklisted identifiers. Their generating-dimension helpers
then inspect the biome source of every server level. Structure eligibility
for the original metadata is the intersection of the structure's biome
holder set with a world's possible biome set, even when there is no
locatable placement. The actual search uses the active generator's
placement list, not that metadata as a substitute for generation.

The appended worldgen registry snapshot API supplies all registered entries
and their generating dimensions, including known-empty sets. The mod applies
config and hidden tags, displays the metadata in each target's tooltip, and
intersects eligibility with the live dimension's locator list before admitting
a search. The menu defaults to canonical ID order and can cycle source, generating
dimension, XP cost and (Explorer) structure group order. Close the dialog and
use `/compasses filter <text>` to narrow the current catalog by ID, name,
dimension or group; the empty command resets it. These operations retain the
exact original catalog for validation and issue a fresh page token. An unavailable entry is
informational: clicking it refuses the search before XP or stack mutation.
Every navigation and search rechecks registry metadata, current eligibility,
group order, dimension and exact stack state. An unavailable snapshot fails
closed rather than displaying a partial registry.

## Search costs and repair

The source General configs specify default and per-target XP levels (0–3),
and optional durability (0–10,000 successful searches). Both item classes
charge XP on search start, including retry and unsuccessful search; the
group start uses the group ID, while find-next uses the previous actual
member ID. Infinite-material players are exempt. Damage increments only
on success, not cancellation or failure, and a broken compass remains an
item to repair. Sneak reset clears search state but not damage.

XP charging is implemented via the #51 exact-stack CAS and level-debit
transaction, with sufficient-level validation. The native mod implements
successful-search wear as custom MCc3 state written atomically with the
result and tracker through the existing CAS. It queries the existing
player-mode interface at completion; creative players consume no wear.
An ordinary tool break operation that deletes the item is not
source-equivalent. Both
upstream repair recipes are ordinary shapeless recipes: one mod compass
plus one vanilla compass produces a fresh compass of the same mod type.
The native resources already ship these recipes. A fresh result must not
copy the input's custom data, damage, history or lodestone tracker.
There is no upstream requirement for a damage-gated repair recipe.
The stock dialog and result chat show remaining uses. The companion projects
wear onto the item bar without changing breakage or repair mechanics.
The #2126 tracking scenario measured both wear bars after restart.
Positive durability and
independent same-ID stacks are verified in the coordinated protocol run;
group exhaustion, search interruption, cancellation, and world transfer
do not consume wear. Stock-grid repair produces a fresh blank compass.
See the scenario evidence for the full restart and creative-mode checks.
The current default (zero cost and no durability) remains unchanged;
positive XP settings reject startup only on hosts without the debit extension.

Paid-search acceptance (verified on the upgraded host, see scenario evidence):

- Start a three-level Nature search with only two levels. It must neither
  replace the held stack nor debit XP nor enqueue a worker. Retry with
  sufficient levels, then replay the original action; only the accepted
  search may debit XP. The prior found tracker must survive a rejected start.
- Configure a two-level Explorer group, a one-level actual member B, and a
  three-level actual member A. In the deterministic weighted-pair fixture,
  charge two levels for selecting the group, one for finding the next member,
  and three for the final exhausted search. Exhaustion still costs XP; it
  must not consume successful-search durability. A zero-level override
  must not fall back to the default cost.
- Verify that a stale action after dropping, repairing, or replacing the
  stack cannot charge the player, even when enough levels remain. Creative
  starts must not debit XP. Navigation and sneak reset must also be free.
- Exercise sufficient-level validation and exact-stack replacement in one
  host transaction, including rejection of ambiguous duplicate stack data.
  Separate calls to query/debit XP and replace a stack would permit races
  and are not equivalent to this contract.

## Teleport

Source `PlayerUtils.canTeleport` checks operator status or singleplayer
cheats, plus the Nature's Compass permission node. The config description
also mentions creative, but the checked implementation does not grant
teleport merely for creative status. `TeleportPacket` rechecks permission
server-side and requires a found stack. It scans up/down from sea level
for a two-block free space above a non-free block.

The native action rechecks the listed-operator or Nature named permission
before acquiring a chunk lease and again before moving the player. It requires
the exact compass in hand, in the saved target dimension. The engine scans
outward from sea level for a dry standing position and refuses an unsafe or
unavailable landing. The protocol fixture exercises both items, permission
revocation, hand changes, and a target retained across restart.

The dedicated server has no integrated singleplayer cheats context. The native
action uses a dry, collision-checked landing on safe support instead of the
source's permissive block check or fixed Y=256 fallback.

## Exhausted searches

The optimized seed-42 protocol scenarios verified both terminal results
across process restart. `compasses-nature-exhaustion.txt` exhausted the
one-sample Nature search, retained its zero-block radius and one sample,
and had no tracker component. `compasses-absent.txt` exhausted Explorer's
vanilla desert-pyramid search after a datapack placement override, retained
a 12,500-block radius with no tracker, and then found the namespaced
pyramid at the expected coordinates.

## Authorized original art

`scripts/pack-compasses.ps1 -Authorized` stages both releases' 32 original
texture and model frames and language files from the ignored cache. The original
custom angle predicate is adapted to the stock client's spawn/lodestone
dispatch using the same frame thresholds and model identities. The host accepts
this bounded descriptor and resolves every referenced frame. The ordinary
package retains its vanilla-compass fallback when release assets are absent.
No release jar or artwork is committed. Live needle animation with the staged
pack still needs a graphical check.

Nature's Compass also exposes live biome tag memberships in target tooltips, filtering, and its tag sort mode. The exact climate columns (temperature and rainfall) still need an authoritative generic biome metadata interface; no fixed biome values are substituted.
