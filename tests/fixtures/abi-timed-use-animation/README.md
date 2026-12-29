# Timed-use animation fixture

Four neutral paper-based items isolate the client-only component from native item-use callbacks. The legacy helper and explicitly selected Eat pose must use the same stock Eat presentation; the new opt-in Bow pose must have the same advertised duration but Bow presentation. A registered plain control without a pose and stock paper retain no consumable presentation. Registration checks zero-duration, duplicate old/new and foreign-ID refusal.

Use the ordinary source-only fixture package and stock protocol bot with the matching server. The scenario decodes received item stack components, then sends actual main/offhand start and release actions, lets one timed use finish, observes the native callback's authoritative non-consumable stack and verifies no item debit before and after reconnect. This is packet and server-state observation, not a rendered pose or projectile test.

From the repository root with matching ordinary host/bot binaries:

```sh
pwsh -NoProfile -File scripts/pack-mod.ps1 -Crate abi-timed-use-animation -ManifestPath tests/fixtures/abi-timed-use-animation/Cargo.toml -OutDir target/mods
pwsh -NoProfile -File scripts/scenario.ps1 -Scenario tests/scenarios/abi-timed-use-animation.txt -RunDir run/abi-timed-use-animation -Seed 1799152104185914547 -ViewDistance 4 -DefaultSimulationDistance 4 -RequiredMmcCount 1 -NoCache -FailFast -Keep
```
