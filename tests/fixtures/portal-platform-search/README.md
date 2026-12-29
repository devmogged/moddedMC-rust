# Future stock portal platform-search qualification (engine #615)

**Not run or qualified.** This opt-in fixture is outside normal scenario discovery.
It requires a separately qualified app/host/engine build containing
[engine #615](https://github.com/devmogged/mmc-engine/pull/615), merge
`510f0ea673ea848623b834b91d60289c87ab141f`. The app pin used to prepare this
fixture (`876ed03c`) predates that merge. Do not run against the old pin or
adopt the engine solely to run this fixture. This is not a benchmark or a GUI
test; it tests neutral in-game portal placement and saved custody only.

Existing stock `survival-nether-portal-health.txt` and natural portal entry
fixtures check travel/persistence and a single portal. The merged #615 source
implements horizontal squared-distance traversal and strict three-dimensional
distance comparison, plus a snapshotted world border. Its actual
`nether.rs` tests cover all offsets and border method equivalence; those are
not an end-to-end competing-platform witness.

## Deliberately constrained terrain

The independent authored datapack replaces only the vanilla Overworld and
Nether chunk generators with flat stock blocks in an isolated fresh world. The
native `Level` reads per-dimension flat settings and uses the dimension's
vertical extent; the native FlatGenerator fills from that chunk's bottom Y.
Nether terrain is netherrack Y0–119 and air above. Before excavating either
candidate, the scenario requires actual loaded chunks over the full bounded
search square and witnesses the flat generator's Y0,69,119 and120 blocks in
each chunk. It does not claim those sample points independently scan every
block of the world; the pinned generator data and a fresh world are essential.

Each cavity is exactly four X cells × three Z cells × four air Y cells, with
solid twelve-cell netherrack floor and ceiling. The scenario checks the actual
48-cell excavation (no preexisting air) and all 72 air/floor/ceiling blocks.
This gives exactly one **ideal** X-oriented lower corner per cavity under
`NetherPortal::is_valid_portal_pos` (an axis-Z candidate needs four Z cells).
Its side rows are the ideal-position witness; individual edge rows can be
merely acceptable. No prebuilt destination portal is inserted. The source
ordinary Overworld frame is built from vanilla obsidian and ignited using
fire, its real native interior verified. Explicit Overworld setup/contact commands place a Survival bot on the lit
source frame only while an actual dimension-local selector admits that
player. The native server resolves teleport destination from the command
source world. The real portal contact, not a cross-dimension command, must
cause transition. The post-arrival clearance command likewise executes in
Nether only after the actual winner-area selector proves that player is
already there.

| Case | Native target (x,y,z) | Expected lower corner | Other ideal cavity | Predicate |
|---|---|---|---|---|
| A | (0,70,0) | (6,70,0) | (1,76,0) | 36 < 37 squared 3D even though the other cavity is horizontally closer; four-air boundary exercises Y-cap pruning. |
| B | (96,70,0) | (92,70,0) | (100,70,0) | Equal squared distance 16; sorted (horizontal square,dx,dz) and strict replacement pick negative dx. |
| C | (191,70,0), clamped from (192,70,0) | (185,70,0) | (190,70,0) | Fresh center (0,0), actual diameter384: x190 fits first-cell test, x191 fails required second-cell east boundary. |

The two equal-distance cavities in case B deliberately have equal **horizontal**
distance. #615's source ordering differs from pre-#615's outer dx/dz loop
for some equal total distances with unequal horizontal distances. This fixture
does **not** assert general old-engine or vanilla equal-distance tie parity.
It also does not assert that an entire frame can never intersect a border in
other orientations, concurrent border movement, fallback placement, or
persistent border settings.

Each case uses an independent named Survival player with a distinct exact
stock paper count. A successful native transfer is required within 1.75 blocks
of the expected lower corner's interior, with the actual six portal and
fourteen frame blocks. The losing cavity must remain completely unchanged.
After observing arrival, a same-dimension setup move places the player in the
adjacent safe cell to prevent recrossing; that exact saved player position and
paper count, winning frame, and untouched losing cavity must survive a clean
cold restart. A fourth new player enters the **existing** saved case-A source
portal after the cold boot and must arrive at the same existing case-A portal,
not create a new portal at the other otherwise-valid cavity. No claim about
the player's precise sub-block exit offset or a general exhaustive POI
membership search is made.

## Future execution and receipt

Only after separate authorization and qualified matching pin: use an absent
owned run directory and isolated loopback port, exact same-source host
(`pack-dev`) and bot, `-NoCache -Keep -FailFast -Compression -Seed 23410
-ViewDistance 4 -DefaultSimulationDistance 4`, explicit `-Scenario
tests/fixtures/portal-platform-search/scenario.txt`. Do not use `-Fresh` on
an existing world or reuse an older save. Keep the two engine/app commit IDs,
host/bot and exact fixture/scenario/receipt SHA-256 values and actual logs.

No .mmc, JAR, source archive, mod overlay or protected assets. Zero-mod stock
is not the positive-archive `-PackagedAssetsOnly` runner contract. Use a clean
owned checkout/run/cache-ancestor inventory (metadata only), prohibit local
release asset fallback with `MODDEDMC_PACKAGED_ASSETS_ONLY=1`, clear
`MODDEDMC_ASSET_JARS`, inspect actual fallback/load diagnostics without
reading or fetching original media, and retain actual raw normalized
`scenario.log`. The stock benchmark/default gate and engine pin stay
unchanged. No private/release client or graphical session is needed.

The scenario must actually complete all commands and native conditions.
After that use the receipt reader. Ordinary Scripts discovery also invokes
the standalone offline synthetic unit controls through
`scripts/test_port_portal_platform_search.py`; no server is launched.

```sh
python3 tests/fixtures/portal-platform-search/receipt.py <exact-scenario.log>
python3 -m unittest discover -s tests/fixtures/portal-platform-search -p 'test_receipt.py'
```

The bounded receipt reader checks seven actual bot joins and eighteen ordered
plain chat markers emitted by native conditional `execute ... run tellraw`
after stronger full geometry, dimension, inventory and loaded checks. It
rejects malformed, stale, missing, extra or misordered markers and failures.
It is not an independent Anvil block scan, a cryptographic attestation of
arbitrary logs, or an alternate way to pass a failed scenario. Require the
same exact successful scenario and artifact hashes. Synthetic tests only
exercise receipt framing and deterministic fixture geometry.
