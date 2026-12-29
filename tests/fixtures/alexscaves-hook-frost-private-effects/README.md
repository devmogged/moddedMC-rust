# Candy Cane Hook and Frostmint Spear: private packaged item cues

These are exact selected nonmusical item-effect qualifications for the [Candy Cane Hook](../../client/alexscaves-candy-cane-hook-far-flung-straight-paid.txt) and [Frostmint Spear](../../client/alexscaves-frostmint-spear.txt) Stock scenarios. Neither the original sound files nor the derived sound index is published in this repository. No soundtrack, music, or whole release archive is included.

## Authorized input

Use only the already-authorized local/private Alex's Caves 2.0.2 release artifact (74,871,657 bytes, SHA-256 `131e205ce3eed384d701b336d8a0d4a671108ed56b6eff6014f0e407db2997f0`). Read only its existing sound-definition index metadata and the four specified nonmusical item-effect files below. From the index retain exactly the four event objects named below, without alteration; serialize the four-event map with sorted event and object keys, compact JSON separators (comma and colon with no interposed whitespace), UTF-8, and no trailing newline. Verify the resulting index size and SHA-256 before using it. No other event definitions, music, soundtracks, effects or release content are selected. If the exact local authorized files are unavailable, do not fetch or substitute media, and leave the private cue qualification unverified.

The actual selected private bundle `encounters-hook-frostmint-exact-four-local-nonmusical-effects-dec29.zip` was 56,983 bytes, SHA-256 `d5c30f51bec5083724cd7c8bb6e6a3f0c39883eca4634767e9e01c217ebf8606`, with five members expanding to 59,264 bytes.

## Exact candidate package profiles

Use the existing private package and authorized bundle read-only, under the existing `scripts/pack_mod.py` no-build path in a fresh isolated scratch manifest/resource directory. Copy only the original verified regular members, original exact native module (as scratch `pack/libalexscaves.so`), license and original Cargo manifest/metadata plus the five selected entries; set an explicit scratch-only `CARGO_TARGET_DIR`; run the existing packer with `--manifest-path`, `--no-build`, `--profile pack` and `--store` and a fresh output directory. Independently compare the entire old/new ZIP inventory: every original member name, size and uncompressed SHA-256 must remain identical, and only the five listed members may be added. Reject all unselected audio or nested archive members before reading member content. The source custody wrapper actually used SHA-256 `4689b9f8d2ea9a29349a0f26c453d65208e5531536b3a1f324e9aa7a15846a30`. No compiler or publication of private media is necessary.

### Candy Cane Hook

- Original immutable package: 7,096,061 bytes, SHA-256 `bbf8781125f433c7d0266cf4180c4ccf191a069fdfbb9fb45ac3b006e5e11fcb`; 1,362 members, manifest `fddd52672b3ffd23cdc4a7cd4c4b88981d9ff0c268de74766c467463f90c2810`.
- Exact qualified private candidate: 7,156,327 bytes, SHA-256 `18be14a0d853c8d2b232f5cb990c422649804d404540d28be6b24a4e92716b84`; 1,367 members, manifest `3655379a2799ea165c54f13b44b4b8126729d9663872460bdb2e3b0b1886c4bf`.
- Byte-identical native module: 6,165,552 bytes, SHA-256 `593c2df73730a807075099179cd77f175ab1a03ac3cf9ac9760221a746a1a58b`.
- Private package receipt: SHA-256 `d65cbb33ebfafb89d00ef279500330a1743c69acd13b1ea1ef516d656ab27b35`.

### Frostmint Spear

- Original immutable package: 7,056,587 bytes, SHA-256 `d446de93cb4f1a1b6164280f6bd7594404756a844502373738bcbb00e0e47ab1`; 1,360 members, manifest `f92ba30fb9d09cd930d4488e2001e9e65092a6ae63ff80b191df288937a5b9b5`.
- Exact qualified private candidate: 7,116,853 bytes, SHA-256 `8b319edcecd06615f23a36a1aa69d7949d4895408458b5667f21d3ad957f5ba2`; 1,365 members, manifest `f2037e3a46cd14e3a15eada0383009ec01c0cc15637a586372bd230845776f01`.
- Byte-identical native module: 6,127,176 bytes, SHA-256 `7f629dc55ae5e230ac89882300d08f8f45afa930fb4934e609e8ba0a4df8884d`.
- Private package receipt: SHA-256 `ea99d46d4496f1ecd8798e517bad37773f3bba2377558cbf0d434ef4fbfc0fac`.

The two actual server-generated Stock resource-pack manifest files each contain 896 asset entries, including the exact five selected rows (all expected names, sizes and SHA-256). The Hook manifest SHA-256 is `9b74458d12a3f224b7e0385a319dfdd64475f5292586021cacede3ad196ef779`; the Frostmint manifest SHA-256 is `c9fbab3f81fca72a9792b1014973e2bdcaaa6c665b5f53a482102cb6743ae549` (134,896 bytes each). These are observed generated resource manifests, not a public copy of the effects.

The verified old inputs and new candidates are retained through the existing authorized private artifact route. The two historical packages have different native module inputs; do not substitute one profile for the other. A newly built current package is not either historical qualified artifact and requires its own affected real Native and Stock run.

## Exact selected member metadata

- `assets/alexscaves/sounds.json` — 611 bytes, SHA-256 `ca67a2322a80e27bb5d747ba2def931b91ab7d2165f149859ae191e3ed0aca0d` (only the four event objects).
- `assets/alexscaves/sounds/item/candy_cane_hook/candy_cane_hook_launch.ogg` — 11,498 bytes, SHA-256 `4d3578026a50bb91911f1633edf3e0e87e6d61295d42daca0462d1725e68aa71`; exact event `candy_cane_hook_launch`.
- `assets/alexscaves/sounds/item/candy_cane_hook/candy_cane_hook_reel.ogg` — 21,002 bytes, SHA-256 `c3a180fe05029b0ecac8bcb09636e0e76c7b60e5663809b28f9fe9b510245a50`; exact event `candy_cane_hook_reel`.
- `assets/alexscaves/sounds/item/frostmint_spear/frostmint_spear_throw.ogg` — 9,086 bytes, SHA-256 `11f54ac27ba55b36b289ac93d94bae79950b98f0730ef2994b50525f4149cb75`; exact event `frostmint_spear_throw`.
- `assets/alexscaves/sounds/item/frostmint_spear/frostmint_spear_hit.ogg` — 17,067 bytes, SHA-256 `e57febba389e023fca4fbb23d1d9ced2fbdbbec0b917a38a2a3fdb8ba85b6c34`; exact event `frostmint_spear_hit`.

## Actual narrow paired observations

The exact Hook private candidate passed all 338 Native and 395 Stock steps, including five physical launches and five paid reels, ten exact launch/reel cue observations in each lane, the 28 completed game-age receipts through age 119, same held and launched actor identity, and normal cold custody of all five separately marked hooks with one damage each. Stock reported one event per required cue. Distinct horizontal changes for Far Flung levels I and III and the selected level flight of Straight Hook were independently observed within each lane. No claim is made about inherited dispersion, later gravity threshold crossing, Sharp Cane, model/line rendering, or subjective sound quality.

The exact Frostmint private candidate passed its 66 Native and 70 Stock directives with ordinary paid wall throw, preserved wall and loose diamonds, freeze timers within the exact asserted range, one plain recovered spear, and ordinary kept marked melee item. Stock observed one exact throw cue, one exact impact cue, and 18 snowflake particle observations. The separate Native offhand direct hit deals six, but is not a Stock offhand claim. This legacy pair has one boot; cold persistence is a distinct scenario. The pre-existing released wave-living injury discrepancy, broader radial behavior and special thresholds remain held, as do all other presentation and subjective audio qualities.

Both Stock runs retained their exact original graphical/strict render and gameplay gates. These are explicit private packaged cue observations, not a claim that a public package without the selected input contains the original sound effects.
