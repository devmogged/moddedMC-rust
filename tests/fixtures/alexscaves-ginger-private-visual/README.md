# Gingerbread ordinary delivery: private packaged visual fixture

The companion [Stock scenario](../../client/alexscaves-ginger-oven-ordinary-delivery-expiry-paid.txt) uses a private, packaged-only resource overlay. The native scenario and product source contain no original artwork. No media files are part of the public repository. The verified screenshot is a private test artifact, not a portable public asset.

## Authorized input and actual qualification

Use only the already-authorized local/private Alex's Caves 2.0.2 release artifact, SHA-256 `131e205ce3eed384d701b336d8a0d4a671108ed56b6eff6014f0e407db2997f0` (74,871,657 bytes). Select only the 16 exact nonmusic resource files below from that authorized artifact; do not transfer the full release, sound files, or other media, and do not fetch or distribute unavailable assets. If those files are not available with the required authorization, the packaged visual fixture remains unqualified.

The actual private input bundle named `encounters-ginger-authorized-exact-sixteen-nonmusic-release-assets-dec29.zip` was 10,253 bytes, SHA-256 `00030d8c0bdfb38ce841b8f1e07bba2dd5bbad9da683a65bf28e5ba1fbcb1894`. Its expanded member total is 7,231 bytes. The exact original tested private package was 7,096,061 bytes, SHA-256 `bbf8781125f433c7d0266cf4180c4ccf191a069fdfbb9fb45ac3b006e5e11fcb`. The qualified private package was 7,106,292 bytes, SHA-256 `c4daa16fc54e5ba9e70144a85155d4089cebf0ab4a7518f5e907312689e80780`. It retained all 1,362 original members including the exact module binary (6,165,552 bytes, SHA-256 `593c2df73730a807075099179cd77f175ab1a03ac3cf9ac9760221a746a1a58b`) and had exactly 16 additional members.

The existing private input route keeps the selected bundle and the exact original immutable package read-only. It uses the existing `scripts/pack_mod.py` no-build route in a fresh private scratch manifest/resource directory containing only the verified original package members and the selected 16 additions. Set an explicit scratch-only `CARGO_TARGET_DIR` containing the original verified `pack/libalexscaves.so`, preserve the original Cargo manifest, license/dependencies and original resources, use `--manifest-path`, `--no-build`, `--profile pack` and `--store` with a fresh output directory, and verify every original member name, size and uncompressed SHA-256 plus the exact additions. No compiler or source/artwork publication is needed for this private candidate. The source custody wrapper used in the actual private qualification had SHA-256 `aef2d01311501881f615d19651ce87a4df41ef9a9d83c18cd1c3a58532296ecb`; the actual original and new member manifests had SHA-256 `fddd52672b3ffd23cdc4a7cd4c4b88981d9ff0c268de74766c467463f90c2810` and `69f2f9681bbeab7c42ecc8b45de95b2ac8a8c003be0431f48a98e983333e629a`. The actual private candidate receipt was SHA-256 `0c011e5cfba1c75b372edd78869c72590f3e53ca678f6aa5fdd4883b46b6f1c2`. Use the already retained exact private candidate where authorized, or the exact private input and member proof; a newly built current package is not the historical qualified artifact and requires its own actual paired run.

All 382 Native and 563 Stock steps passed with that exact private candidate, including real paid delivery, expiry and cold custody. The Stock test records the physical carrier separately from the exact logical baked model, and requires its original particle and terrain-quad sprites, collision, actual same-player camera/frame and server logical block; the observed 1280×720 private frame showed the red candy floor as intended. The screenshot SHA-256 was `4ac5c274eb449df1b0296f13467249ff171677df5f05d5e09ef6b8bcecacf59b`. This does not qualify general oven presentation, audio, other models or an ordinary public package without these inputs.

## Exact selected members (path, bytes, SHA-256)

- `assets/alexscaves/blockstates/rock_candy_red.json` — 112 bytes, `53c3d42a02f49a0c690d4fc0df996beb93c7d4a2a317b50cc96ebfa2c97f6d91`
- `assets/alexscaves/models/block/rock_candy_red.json` — 127 bytes, `05558290684c4509de0924e0cf5a907403694cf819c124450468db53cf8d151c`
- `assets/alexscaves/models/item/rock_candy_red.json` — 55 bytes, `c5da8fb07de1d9767ffbc8c4b7835637beebb9e4dd111e86a4788c24c609d89c`
- `assets/alexscaves/textures/block/rock_candy_red.png` — 372 bytes, `e75a50f381375d2a79fbb51ddc63662f2355e670cb1c16b9022485b24c902950`
- `assets/alexscaves/blockstates/confection_oven.json` — 1978 bytes, `4b0f8aa1a921cac2bbb54bd7e078ec8b4bce7cf5c633fcd5fecd8609ed8f9911`
- `assets/alexscaves/models/block/confection_oven.json` — 129 bytes, `85e871eba2c58033e3b200b156779bc9f293b81ef271fa41426abb7a78264309`
- `assets/alexscaves/models/block/confection_oven_template.json` — 816 bytes, `78e3c20830ca0c72399c713066163355971d2000e351bc6b12c5182fb7ba095b`
- `assets/alexscaves/models/block/confection_oven_spawning.json` — 138 bytes, `f1b7549f4f1baf682e3cd0b8693acd81f924a6782d314f9c4d7139f016017cc0`
- `assets/alexscaves/models/block/confection_oven_cooling.json` — 137 bytes, `eb89a5f60a74b705588f15818317164d830e6dcb0959745b78c099cb457f1d4f`
- `assets/alexscaves/models/item/confection_oven.json` — 52 bytes, `68845c02654231e96a621bc301a11260f2ef57261f8b2c008a183a58cada24c8`
- `assets/alexscaves/textures/block/confection_oven_side.png` — 588 bytes, `166b9615557492524cad5bd9bfa8abc373245243dd3ea2ae644d4b3784dff89c`
- `assets/alexscaves/textures/block/confection_oven_top.png` — 391 bytes, `62391097c06a25b4f8252014ee07d0c8e658c69224d2d7e546abe2f8e669c409`
- `assets/alexscaves/textures/block/confection_oven_bottom.png` — 504 bytes, `17138bcaaac6a3d5a72d70a7503f94ff710eda32af6d1625418e2e45800c8010`
- `assets/alexscaves/textures/block/confection_oven_front.png` — 583 bytes, `e53c61a48c53b027581500a3deeb2ff73d5c25558564643acd6ecf77f4bb5c98`
- `assets/alexscaves/textures/block/confection_oven_front_spawning.png` — 639 bytes, `31bbd2a43cad0713c5d474a5781358a09b7ea2361f7f1f1665ff483b72101be0`
- `assets/alexscaves/textures/block/confection_oven_front_cooling.png` — 610 bytes, `015ad426f921df9621c45e98cb130e2363b8924a1f5a40aa9c8f8c0467cb6c95`
