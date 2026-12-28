# Neutral food-overlay fixture (#2698)

This isolated native fixture provides two logical items with the **same** paper
carrier and stock apple model. `abi_food_overlay:snack` has 5 nutrition and 2.0
saturation, normal eating time and no effects; `abi_food_overlay:lookalike`
is not consumable. Real vanilla paper and apple are separate controls. No
external art, audio, addon, engine or production SDK change is required.

Build with the repository-pinned Rust and the existing portable packer, with
the dependencies already provisioned:
```
cargo build --locked --release --manifest-path tests/fixtures/host-logical-food-overlay/Cargo.toml
python scripts/pack_mod.py -c abi_food_overlay --manifest-path tests/fixtures/host-logical-food-overlay/Cargo.toml --profile release --no-build --out-dir target/fixtures/host-logical-food-overlay/mods
```

Run the ordinary native-only headless scenario on an already-built matching
server and bot, in a fresh owned directory (choose a free game/pack port pair):
```
pwsh -NoProfile -File scripts/scenario.ps1 -Scenario tests/scenarios/host-logical-food-overlay.txt -Exe <server> -BotExe <bot> -RunDir run/<new-id> -Port <port> -Compression -NoCache -Keep -FailFast -PackagedAssetsOnly -RequiredMmcCount 1
```

The host reads the effective registered defaults, not a separate supplied food
manifest. Require exact full-hunger refusal; paper and same-carrier/same-model
lookalike refusal at measured empty hunger/saturation; brief actual use/release attempt without debit (not an observed animation or
authoritative active-use duration); one logical item paid for 5 food and 2.0 saturation with no active effects,
remaining 1/2/2/2 custody, and a new server/player connection restoring those
values. The ordinary stock apple then pays once and adds 4 nutrition and 2.4
saturation (different food value despite the shared displayed model). This is
only a native server prerequisite, **not** an AppleSkin or Jade result.

## Future manual client acceptance

The stock prebuilt client bundle does not support additional client mods.
Use the ordinary isolated source launcher on the same frozen host/Companion/
testkit and only independently hash-verified, compatible, already provisioned
Fabric 26.3 addons. The repository's corpus metadata lists Jade Fabric 26.3.5
and AppleSkin Fabric 3.0.10; this is not evidence of installed dependencies.
Keep stock, Jade-only and AppleSkin-only profiles separate; optional joint
profile after both pass. Retain the actual startup loaded IDs/versions,
configuration, server and client artifact hashes, screenshots and exact
independent server observations. Never use the owner's launcher or profile.

- **Jade:** use the neutral `host-opaque-leaf-carriers` fixture alongside stock
  stone and ordinary leaves. Prove logical block state and raw client carrier;
  independently establish correct/incorrect tool outcomes and actual drop/
  tool debit. Same target and camera, addon enabled/disabled control; inspect
  actual addon name and harvest indication, including after state replacement
  and reconnect. Companion's own tooltip is not Jade evidence.
- **AppleSkin:** use this fixture with measured empty hunger/saturation and real
  logical snack, same-model logical nonfood, raw paper and ordinary apple.
  Compare actual held-food preview and saturation, then actual interrupted and
  completed use with separately queried `foodLevel`, `foodSaturationLevel`,
  exact logical item counts and reconnect. Use identical HUD scale and
  addon-on/off controls across multiple frames to distinguish preview from
  actual food display.
- Retain HUD-visible captures and the actual addon identity/activation witness.
  Record observed values and reviewer decision. Missing/unreadable addon
  output is BLOCKED, an observed mismatch FAIL. A capture alone is
  MANUAL_REVIEW, never automatic PASS.

Current testkit `assert_block_tooltip` directly reads Companion's rows;
`assert_hud_text` only captures some component text during the HUD extraction
without addon attribution, and raw screenshot pixel counts do not identify
AppleSkin's food/saturation semantics. Therefore there is no speculative
automated addon assertion here. #2698 remains open until both actual addons
are independently observed.
