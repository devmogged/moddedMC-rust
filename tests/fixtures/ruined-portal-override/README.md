# Ruined portal setup: discriminate baseline and override differences

The historical #5040 pair on engine `876ed03c` observed identical
locate coordinates [80, ~, 48] and zero differences in 15 positive
frame/masonry witnesses; its full sampled box still had 386 differences
across 524,288 blocks. Their cause is unknown. These new **unrun**
controls add an independent baseline, not a new parity pass or a change
to the earlier receipt.

`baseline.txt` uses the exact same seed 20261120, Nether locate,
force-loaded region, tick and 16 loaded-chunk checks as the existing
`probe.txt`, without staging the authored override. The baseline and
current-version override also require explicit enabled-pack receipts:
only vanilla (plus the native built-in `pumpkin-unit-test`), and exactly
one additional `file/portal-probe` in the override arm. The stock
reference receipt must retain its built-in/world annotations; a forwarded
system-chat log prefix is optional. Unexpected,
missing or extra packs fail the corresponding receipt; these patterns do
not themselves prove the staged bytes were applied. Both are opt-in
manual fixtures outside automatic run-all discovery.

## Future qualified captures

Require four separately owned fresh worlds: baseline stock reference
and native subject, and override stock reference and native subject.
Use the same verified server/harness/bot builds, seed, generator options,
world format and loading/probe order, no mod packages, no existing
worlds or profiles. Record exact binaries, source/engine pin, settings,
staged authored bytes, actual enabled-pack and seed/locate receipts,
normal exits and retained checkpoint paths. Do not fetch external
media or bypass pack admission. The historical `probe.txt` and `pack.mcmeta` (format 121)
remain unchanged. The separate `probe-26.4.1.txt` stages the new
`pack-26.4.1.mcmeta` (DATA129.0) and the same authored structure JSON.
Pinned `8619917b` `assets/game_version.json` declares that exact data
format. Its generated `Structure::RUINED_PORTAL_NETHER` declaration
has the same biome tag, surface-structures step, terrain adaptation,
empty spawn overrides and eight setup fields, except the intentional
`replace_with_blackstone` true-to-false override. This is a current
source-matched authored fixture, not a verified load. Require actual
matching version, admission and rule receipts; do not relabel the old
pack or substitute old runtime evidence. If the same setup cannot be
admitted, stop with an unqualified result.

With that authorized matched setup, use the existing manual runner
with `--keep --json` for both the baseline and the reviewed override.
Keep the two reports and do not reuse a run directory:

```sh
moddedmc-harness run tests/fixtures/ruined-portal-override/baseline.txt \
  --reference vanilla:/approved/matched/server.jar --subject /built/pack-dev \
  --bot /built/moddedmc-bot --keep --json
moddedmc-harness run tests/fixtures/ruined-portal-override/probe-26.4.1.txt \
  --reference vanilla:/approved/matched/server.jar --subject /built/pack-dev \
  --bot /built/moddedmc-bot --keep --json
```

The second command names the current-version authored override; use it
only with a verified 26.4.1 matched runtime (or independently review a
future version). The 26.3 historical override is a separate fixture,
never a substitute. Require the actual positive frame/masonry witness
and strict saved comparisons documented in HARNESS.md, including the
historical broad mismatch criteria.

Then compare all four stopped Nether region directories (substitute
the actual retained report paths):

```sh
moddedmc-harness compare-block-deltas \
  <baseline>/checkpoint-1/reference/world/dimensions/minecraft/the_nether/region \
  <baseline>/checkpoint-1/subject/world/dimensions/minecraft/the_nether/region \
  <override>/checkpoint-1/reference/world/dimensions/minecraft/the_nether/region \
  <override>/checkpoint-1/subject/world/dimensions/minecraft/the_nether/region \
  48 0 16 111 127 79
```

The diagnostic reuses the existing bounded area parser and saved
coordinate/Full-chunk block-state reader, with a 524,288-cell cap for
this four-map diagnostic (the full historical box). It refuses repeated canonical
region directories, missing terrain chunks and invalid records rejected
by the existing reader. It does not itself
prove seed, settings, pack or capture provenance. It counts baseline
and override mismatches, changes on each side, each before/after
transition class, and the first observed cell with all four states
for each nonempty class. An unchanged mismatch means this cell differed
in the same way in both captured runs; it is not by itself proof that
surrounding terrain caused it. A different transition can include
two sides converging to the same final state after different baselines.
No classification asserts that a processor caused a change.

Exit 2 means an unqualified/no-observed-effect or malformed-input
comparison, 1 means differing observed transitions or remaining
override-state mismatches, and 0 requires matching nonempty sampled
transitions with no remaining override mismatch. Zero does not
qualify the full portal, production generation or #7; both actual
matched reports and the earlier strict material and saved comparison
remain required. No allowances or acceptance gating are changed.
Ordinary synthetic tests exercise the per-cell classes, zero-effect
refusal, exact authored baseline, positive/negative enabled-pack receipts
and repeated-directory refusal
without launching either server or opening game worlds.
