# Future stock village guardian admission witness

Engine [#617](https://github.com/devmogged/mmc-engine/pull/617), merged at
`9871ca0e0eab9d56d68b3fb75c16a15ff75a7959`, skips the ordinary guardian's
villager query when there are no players or no eligible nearby players, and
keeps the previous pending-selection fallback. Existing registered iron-golem
pattern and ordinary village scenarios do not observe this exact goal's
admission result. Native goal debug keys expose managed goals, not this
ordinary native goal. An empty target after general world ticking would not
establish which goal was considered.

This is an ignored, future **admission-only** native integration test. It
compiles against the existing public engine APIs; it is not a currently
qualified run. Only after a separately authorized, source-matched,
#617-inclusive **qualified app pin**, run the following from the repository
root:

```sh
cargo test --locked --manifest-path engine/Cargo.toml -p moddedmc-host \
  --test village_guardian_admission -- \
  --ignored --exact future_village_guardian_admission --nocapture
```

Retain the exact app/engine commits, test executable/source identity and
complete child output. The isolated parent must receive one actual successful
child with its final completion receipt. The child constructs an ordinary
native iron golem and villager in one fresh, ticketed terrain chunk, waits for
the genuine scheduler's load notification and verifies the same loaded chunk
and every floor/air cell. It admits an ephemeral simulated player through
the engine's own public player path (no network client). Telemetry and update
checking are explicitly disabled, along with the existing external chat-key
and Bedrock online authentication controls. It directly checks the
public native goal's admission predicate, without calling its start or tick
operations, and never advances the server/world ticker.

The ten cases distinguish:

- No players before admission and after the same player disconnects.
- Nearby Creative and Spectator, with authored reputation exactly at the
  ordinary cutoff.
- One present Survival player outside the true scan box (still in the same
  loaded chunk), then nearby Survival just above the cutoff (-95), then
  eligible nearby Survival at -100.
- The same goal instance's retained preselection when that still-present
  Survival player leaves the scan box, and refusal when that same player
  is Creative or Spectator. This is existing fallback semantics, not a new
  choice to clear the pending state.

The actual player UUID, mode, physical position, membership and scan-box
query are checked. Every result must leave the guardian with no active
target and no running registered guardian goal. The same guardian, villager
and player health and unchanged native game clock are witnessed. The
reputation is authored only as a controlled test precondition; no attacks,
damage, movement AI, natural reputation changes, goal activation, measured
query/raycast counts or throughput are tested or claimed. The ordinary
required CI, including existing performance decisions, remains unchanged.
Do not execute this test to bypass any held engine adoption gate.
