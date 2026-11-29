# Runtime block-state capacity

## Capacity survey (2026-11-28)

Create alone has previously reached runtime ID 61,381, leaving 4,154 IDs through 65,535. Vanilla 26.3 has 35,723 states. The current Create implementation already allocates 56 × 324 = 18,144 wall states alone. See [Create gaps](ws/create-gaps.md). The five concurrent add-on workstreams have been limited to a combined 3,800 states.

The table covers every `port` row in [BUJA](BUJA.md). Each published JAR was inspected without executing mod code. For each `assets/<namespace>/blockstates/*.json`, collect distinct property values explicitly named by variant keys and multipart conditions and multiply domain sizes (empty domain product = 1). Sum over files. Latest stable Modrinth versions were used where available; Enchantment Industry uses the Fabric 2.5.4 beta explicitly selected for issue #69, and Siege Weapons uses its published beta. Modrinth downloads were checked against published SHA-1; CurseForge downloads are pinned by file ID and their locally calculated SHA-1 is given below. The [machine-readable inventory](STATE-IDS-INVENTORY.json) preserves each resolved download URL and SHA-1 for reproduction.

**These are asset-derived estimates, not exact registered state counts or guaranteed bounds.** A model can omit gameplay properties, and assets can describe unregistered blocks or partial combinations. For example, the complete Create release estimates only 8,868 visible combinations by this method, below the already registered wall states alone. Runtime registry dumps across the corresponding Java loader/version combinations are required to convert these estimates to exact counts. The total includes already-ported blocks and cannot simply be added to the current high-water mark.

| Port | Audited version | File ID | Blockstate files | Visible combinations |
|---|---|---|---:|---:|
| Alex's Caves | 2.0.2 | [lC8HHXOF](https://modrinth.com/version/lC8HHXOF) | 354 | 2,452 |
| Alex's Mobs | 1.22.9 | [XoIASRVU](https://modrinth.com/version/XoIASRVU) | 37 | 277 |
| Chunky | 1.5.66 | [86FKD9qx](https://modrinth.com/version/86FKD9qx) | 0 | 0 |
| Corpse | neoforge-1.1.22+26.3 | [OkV9zOJe](https://modrinth.com/version/OkV9zOJe) | 0 | 0 |
| Create More Recipes | 1.2.1-fix1 | [CF 7159789](https://www.curseforge.com/minecraft/mc-mods/create-morerecipes/files/7159789) | 4 | 7 |
| Create | 6.0.10+mc1.21.1 | [UjX6dr61](https://modrinth.com/version/UjX6dr61) | 643 | 8,868 |
| Create: New Age | 1.2.0+mc1.21.1 | [IwtuwMZy](https://modrinth.com/version/IwtuwMZy) | 36 | 152 |
| Create: Central Kitchen | 2.6.2b | [qZxkZR8W](https://modrinth.com/version/qZxkZR8W) | 0 | 0 |
| Create: Copper and Zinc | 2.0.0 | [1Z1LCW5Z](https://modrinth.com/version/1Z1LCW5Z) | 0 | 0 |
| Create: Enchantment Industry | 2.5.4 (Fabric beta) | [mtiLMpfe](https://modrinth.com/version/mtiLMpfe) | 20 | 212 |
| Create Recycle Everything | 1.0.2 | [CF 4714469](https://www.curseforge.com/minecraft/mc-mods/create-recycle-everything/files/4714469) | 0 | 0 |
| Create: Ultimate Factory | 2.2.4 | [pNPvDSxA](https://modrinth.com/version/pNPvDSxA) | 0 | 0 |
| Create Crafts & Additions | neoforge-1.21.1-1.7.2 | [hsjVajlP](https://modrinth.com/version/hsjVajlP) | 25 | 222 |
| Easy Villagers | neoforge-1.1.49+26.3 | [OrdSOsKe](https://modrinth.com/version/OrdSOsKe) | 8 | 32 |
| Epic Knights | 10.18 | [Vdzcp58k](https://modrinth.com/version/Vdzcp58k) | 13 | 28 |
| Explorer's Compass | 26.3-3.3.2-neoforge | [MhLYpmvJ](https://modrinth.com/version/MhLYpmvJ) | 0 | 0 |
| Farmer's Delight | 1.21.1-1.3.4 | [XTVZDOol](https://modrinth.com/version/XTVZDOol) | 132 | 539 |
| L_Ender's Cataclysm | 3.33 | [PsPYpoCC](https://modrinth.com/version/PsPYpoCC) | 138 | 1,192 |
| Legendary Monsters | 2.2.4 | [zkH9rSlF](https://modrinth.com/version/zkH9rSlF) | 46 | 405 |
| Lootr | 1.24.41.124 | [HegkPUoM](https://modrinth.com/version/HegkPUoM) | 15 | 35 |
| Musket Mod | 1.5.4 | [hro6S6DK](https://modrinth.com/version/hro6S6DK) | 0 | 0 |
| Nature's Compass | 26.3-3.3.1-neoforge | [PijZPpB6](https://modrinth.com/version/PijZPpB6) | 0 | 0 |
| Polymorph | 1.1.0+1.21.1 | [VEburL70](https://modrinth.com/version/VEburL70) | 0 | 0 |
| Quark | 4.1-489 | [PVhkl2hW](https://modrinth.com/version/PVhkl2hW) | 809 | 11,173 |
| Recruits | 1.15.2 | [IYZdzeH9](https://modrinth.com/version/IYZdzeH9) | 6 | 6 |
| Refined Storage | 2.0.9 | [PMoDGaFz](https://modrinth.com/version/PMoDGaFz) | 352 | 3,948 |
| Siege Weapons | 0.2.5 (beta) | [wtETPu9o](https://modrinth.com/version/wtETPu9o) | 1 | 1 |
| Simple Storage Network | 26.1.2-1.13.2 | [YznUL5Pm](https://modrinth.com/version/YznUL5Pm) | 16 | 28,684 |
| Small Ships | 2.0.2-fabric-1.20.1 | [EVC4lV4p](https://modrinth.com/version/EVC4lV4p) | 1 | 4 |
| Sophisticated Backpacks | 26.3-3.26.23.2266 | [876hPUgq](https://modrinth.com/version/876hPUgq) | 6 | 24 |
| Sophisticated Storage | 1.20.1-1.5.23.2248 | [HkN8yBHE](https://modrinth.com/version/HkN8yBHE) | 65 | 729 |
| Steam 'n' Rails | 1.7.3+forge-mc1.20.1 | [7Uk6lWkU](https://modrinth.com/version/7Uk6lWkU) | 1,447 | 41,790 |
| Waystones | 26.3.0.3+neoforge-26.3 | [CEfraVFf](https://modrinth.com/version/CEfraVFf) | 31 | 323 |
| **Total** | | | **4,205** | **101,103** |

CurseForge SHA-1: Create More Recipes `9cdb73e11d1a201d5849a26939bad917081cd25d`; Create Recycle Everything `e388ad4db938eaeddcaac49b49d5997794a3cfc8`.

Reproduce offline using `py -3 scripts/state-id-audit.py --cache cache/state-ids` with the pinned JARs, or add `--download` to retrieve missing JARs using the inventory's URLs. The verifier checked all 33 SHA-1s and independently reproduced the table's totals.

Quark, Simple Storage Network and Steam ’n’ Rails alone account for 81,647 visible combinations; the network cable models expose six four-valued connections (4,096 combinations per cable). The exact number of new states remains unverified, but a 16-bit global state budget is already unsuitable even without assuming every visible combination becomes a runtime state.

## Exact Java registry measurements

The first isolated dedicated-server audit completed on Minecraft 1.21.1 / NeoForge 21.1.219 / Java 21.0.5 with the pinned Create 6.0.10 JAR (SHA-1 `0e97e49837bed766e6f28a4c95b04885d6acc353`). It reached server readiness, accepted a normal stop and exited successfully. The instrumentation agent enumerated every loaded block and its actual state definition; it rejected malformed or duplicate keys and incomplete registries.

| Registered namespace | Blocks | Actual possible states |
|---|---:|---:|
| minecraft (1.21.1) | 1,060 | 26,684 |
| create (6.0.10) | 643 | 31,389 |
| Total | 1,703 | 58,073 |

Create therefore has 31,389 registered Java states, not the 8,868 visible asset combinations. That count plus the 35,723 target vanilla 26.3 states is already 67,112; exact native requirements can differ because the port has its own state domains. The complete measured Create per-block counts are in [STATE-IDS-CREATE-JAVA.csv](STATE-IDS-CREATE-JAVA.csv). The unfiltered registry CSV SHA-256 was `431f5427020d85d11b7fe93a20d5207555a55af47ab7a9ba082211dd690445f8`.

The second isolated run used the same loader and Create release, together with five additional pinned releases. All six mods appeared in the loader's mod list; the server reached readiness and stopped successfully. Create's count was unchanged.

| Additional namespace | Blocks | Actual possible states |
|---|---:|---:|
| cmr (1.2.1-fix1) | 4 | 22 |
| create_copper_and_zinc (2.0.0) | 0 | 0 |
| farmersdelight (1.3.4) | 132 | 2,548 |
| polymorph (1.1.0+1.21.1) | 0 | 0 |
| recruits (1.15.2) | 6 | 6 |
| Total additional | 142 | 2,576 |

The second unfiltered registry contained 1,845 blocks and 60,649 states (SHA-256 `6d0622ee49e11db943bc1da832893874f03bd880df24b8a9d8ab49c3ded92508`). Six audited mod namespaces account for 33,965 states.

The third run used Minecraft 1.21.1 / NeoForge 21.1.268 / Java 21.0.5, retaining those six mods and adding six more pinned releases. All appeared in the loaded mod list and the dedicated server started and stopped normally. The original six mod counts were unchanged.

| Additional namespace | Blocks | Actual possible states |
|---|---:|---:|
| create_new_age (1.2.0+mc1.21.1) | 36 | 657 |
| createaddition (1.7.2) | 22 | 2,287 |
| create_central_kitchen (2.6.2b) | 0 | 0 |
| quark (4.1-489) | 762 | 144,098 |
| cataclysm (3.33) | 134 | 7,338 |
| musketmod (1.5.4) | 0 | 0 |
| Total additional | 954 | 154,380 |

The full third registry contained 2,818 blocks and 215,463 states (SHA-256 `1df1d4a54d2e9280fda546227bba5ec4479468a5bdd496d423a71c46418342aa`), including 26,834 Minecraft states and 284 Create: Dragons Plus dependency states. These are counts in the observed mod configuration; interactions and configuration can change registration. The twelve measured BUJA releases account for 188,345 states.

Third-run dependency versions and SHA-1: Zeta 1.1-41 `494fda38fd83341e5b72d026e79218e61c2d9212`; Biolith 3.0.14 `8b041bce1cd0c5f5223c285784a3e8498273d6ea`; Create: Dragons Plus 1.11.9 `67ffcb61207a7dbc6b1e70f0473ddbacb19d44eb`; Lionfish API 3.1 `353ca00ed118eb67cf11085abbbd699884722326`; Curios 9.6.1+1.21.1 `0655348ff267e114dff016332ea7ed4527b43284`; Cloth Config 15.0.140 `c3e5733ba4503b102589a026000fd5ce0212f6f2`. ESL, Flywheel, Ponder and Sable Companion were supplied by the pinned mod JARs.

The fourth run added Legendary Monsters 2.2.4 (loaded mod ID `legendary_monsters`) to the same 1.21.1 NeoForge setup: 46 blocks, 2,679 states. All previous namespace counts were unchanged. Full registry: 2,864 blocks, 218,142 states, SHA-256 `f188c588f00d9b2e78fa26a1b93bff1a4643b37db38be266c3028f8970d05486`.

The fifth successful audit used Minecraft 26.3 / NeoForge 26.3.0.118 / Java 26.0.1, with six additional pinned BUJA releases. All six appeared in the loaded mod list, reached readiness and stopped normally.

| Additional namespace | Blocks | Actual possible states |
|---|---:|---:|
| corpse (1.1.22+26.3) | 0 | 0 |
| easy_villagers (1.1.49+26.3) | 8 | 32 |
| explorerscompass (26.3-3.3.2) | 0 | 0 |
| naturescompass (26.3-3.3.1) | 0 | 0 |
| sophisticatedbackpacks (3.26.23) | 6 | 768 |
| waystones (26.3.0.3) | 31 | 3,368 |
| Total additional | 45 | 4,168 |

Full registry: 1,331 blocks, 39,891 states including 35,723 vanilla states, SHA-256 `54a100065992ef5cc6ac85c5984c4d5d6856b3d83dec525bf1243151b4eb0e58`. Dependencies: Sophisticated Core 1.5.43.2503 SHA-1 `21f0962f41d86ddf9c3348da2fd9c1bbe001fc53`, Shogi 26.3.0.3 `b639f1025fc28985aa1f68ea43cc9abcb7784b90`, Balm 26.3.0.3 `a42f20df25844e8cbf198d43f9b21fc0ed91344d`.

The remaining four isolated loader groups and the final Forge group also reached dedicated-server readiness, dumped the live registry, accepted stop, and exited successfully. The pinned releases were confirmed loaded (including zero-block mods). The full-registry hashes identify the unfiltered measurements, including vanilla and dependencies:

| Minecraft / loader | Selected namespaces | Full registry SHA-256 |
|---|---|---|
| 1.20.1 / Fabric 0.20.1 | Enchantment Industry, Small Ships | `3993aaf1f9ad4d742a83e7476c042813dfbbe73f1dbf410a3748f404452bfc1a` |
| 26.1.2 / NeoForge 26.1.2.130 | Epic Knights, Simple Storage Network | `c0c2378eb3cdc23b6f4ce49ce675f136aef6da9314fd39a5b346aaa3980fa649` |
| 1.20.1 / Forge 47.4.5 | Alex's Caves, Alex's Mobs, Recycle Everything, Siege Weapons, Sophisticated Storage, Steam 'n' Rails | `c2787c5ef6fecfdf922a07102758fdca000399f0b4bc073e80773060782d26ca` |
| 1.21.1 / Fabric 0.20.1 | Refined Storage | `167f32c0c79997e9e219a056a20ac5a36992de7d6aa0926fa9c7953a6c2b095f` |
| 26.2 / Fabric 0.20.1 | Chunky, Lootr, Ultimate Factory | `e91c9b09521d61b5370917d6d5027fc1f460135a29f0ff7578e778f0fda9379f` |

The 1.20.1 and 1.21.1 audits used Java 21.0.5; the 26.x audits used Java 26.0.1. Additional external dependencies, with SHA-1:

- Fabric 1.20.1: Create Fabric 6.0.8.1 `f750d019bc1230c8c7a8a4ccf549d1db192d7a69`, Create: Dragons Plus Fabric 1.11.9 `5f1ae15f4a8888941492a7d8c644453a729d7097`, Fabric API 0.92.12+1.20.1 `3e9cdd3e2f827ca9a259df9eb8e31949437b6bd4`.
- NeoForge 26.1.2: Architectury 20.1.18 `ef3d154e2acf0872fb3dee5da6b61ccc5c80cff5`, Cloth Config 26.1.154 `1700599980477b0ea72608bfdadee7bdde8b9b75`, FLIB 26.1.2-0.2.11 `f96ecfd06b00128f415b5588238e720ec48b60a6`.
- Forge 1.20.1: Citadel 2.6.3 `fb0b1fa96ce28e4be77b38ad95d83c3da7ec8316`, Sophisticated Core 1.5.41.2500 `c55b727cfcc64781fb5a9ba82b6e2d96c3e61cc5`, Create Forge 6.0.8 `b13d912b9247a38d66d11598c121442585a1c1e9`.
- Fabric 1.21.1: Fabric API 0.116.18+1.21.1 `584d303f646287ee6be059ecb2fc451255be9ee9`; Cloth Config and Team Reborn Energy are bundled by Refined Storage.
- Fabric 26.2: Create Fly 6.0.9-2 `d38f0a3d701a390c06def77fa54409df2d6f8d57`, Fabric API 0.161.0+26.2 `332da34ebb72171e603a0c538de17f4c54ea9e29`.

### Complete measured port inventory

| Port | Registered namespace | Blocks | Actual possible states |
|---|---|---:|---:|
| Alex's Caves | `alexscaves` | 352 | 22,641 |
| Alex's Mobs | `alexsmobs` | 25 | 719 |
| Chunky | `chunky` | 0 | 0 |
| Corpse | `corpse` | 0 | 0 |
| Create More Recipes | `cmr` | 4 | 22 |
| Create | `create` | 643 | 31,389 |
| Create: New Age | `create_new_age` | 36 | 657 |
| Create: Central Kitchen | `create_central_kitchen` | 0 | 0 |
| Create: Copper and Zinc | `create_copper_and_zinc` | 0 | 0 |
| Create: Enchantment Industry | `create_enchantment_industry` | 10 | 180 |
| Create Recycle Everything | `create_crush_everything` | 0 | 0 |
| Create: Ultimate Factory | `create_ultimate_factory` | 0 | 0 |
| Create Crafts & Additions | `createaddition` | 22 | 2,287 |
| Easy Villagers | `easy_villagers` | 8 | 32 |
| Epic Knights | `magistuarmory` | 12 | 177 |
| Explorer's Compass | `explorerscompass` | 0 | 0 |
| Farmer's Delight | `farmersdelight` | 132 | 2,548 |
| L_Ender's Cataclysm | `cataclysm` | 134 | 7,338 |
| Legendary Monsters | `legendary_monsters` | 46 | 2,679 |
| Lootr | `lootr` | 12 | 190 |
| Musket Mod | `musketmod` | 0 | 0 |
| Nature's Compass | `naturescompass` | 0 | 0 |
| Polymorph | `polymorph` | 0 | 0 |
| Quark | `quark` | 762 | 144,098 |
| Recruits | `recruits` | 6 | 6 |
| Refined Storage | `refinedstorage` | 352 | 5,061 |
| Siege Weapons | `siegeweapons` | 1 | 1 |
| Simple Storage Network | `storagenetwork` | 16 | 114,700 |
| Small Ships | `smallships` | 1 | 4 |
| Sophisticated Backpacks | `sophisticatedbackpacks` | 6 | 768 |
| Sophisticated Storage | `sophisticatedstorage` | 65 | 15,538 |
| Steam 'n' Rails | `railways` | 1,162 | 35,855 |
| Waystones | `waystones` | 31 | 3,368 |
| **Total (33 releases)** | | **3,838** | **390,258** |

The [per-block CSV](STATE-IDS-JAVA.csv) contains only the selected port namespaces, using the chosen Create 6.0.10 registry rather than duplicate Create dependencies from other loaders. The independent Create: Dragons Plus dependency contributes 284 states in the measured 1.21.1 group; dependency-only and vanilla states are excluded from the total. Combined with the target vanilla 26.3 registry, the measured sizing reference is 425,981 states before additional dependencies. These are real registered state definitions in the observed dedicated-server configurations, not an exact native pack count: the versions cannot all run together on one Java server, and conditional registrations, native property domains, and client-only definitions can differ. The Forge run had optional Sophisticated Backpacks recipe/advancement warnings, Epic Knights had missing optional material tags, and Ultimate Factory logged an unavailable schematic mixin target; the registry measurement succeeded but does not certify gameplay of those Java configurations.

To reproduce, compile `scripts/StateAuditAgent.java` with `javac --release 17`, package it with the manifest entry `Premain-Class: StateAuditAgent`, then pass `-javaagent:<agent.jar>=<absolute-output.csv>` before the loader arguments of the isolated Java server. After full startup, create `<absolute-output.csv>.ready` to trigger the live dump; wait for the atomic CSV output, then stop normally. Earlier measurements used a shutdown hook, but modern NeoForge closes Minecraft modules during shutdown, so the live dump avoids that teardown race. The agent supports Mojang, Fabric intermediary, and Forge SRG names and reflects on common base types to avoid loading client-only mod subclass signatures. Validate the loaded mod list and registry CSV.

## Representation decision

Keep all gameplay-significant state properties and the persistent namespaced registry keys. Widen the global runtime state ID to `u32`, reserving `u32::MAX` for the native ABI unloaded-state sentinel. Keep generated vanilla table indices narrow, the block and item registries unchanged, and client wire states mapped to vanilla carriers. The existing native ABI uses `u32` already. Legacy WIT state IDs remain 16-bit: wide state observations are projected to carriers and wide IDs cannot be resolved through that interface.

| Option | Cost / limitation |
|---|---|
| Widen global IDs | Indexed sections keep their 4,096-byte index cube; palette entries grow by 2 bytes. Dense sections (>256 distinct values) grow from 8 KiB to 16 KiB for their cube. Registry keys grow 2 bytes, with allocator/alignment effects to measure. No extra lookup per block access. |
| Elide properties | Smaller registry, but requires per-mod proof that properties are redundant for behavior, collision, rendering, redstone, persistence and round trips. Cannot guarantee pack coverage; existing IDs must remain reserved. |
| Per-section remapping with narrow dense cells | Dense cells could remain narrow by adding indirection/local palette indexing; more complexity and potentially extra lookups on the dense hot path. Existing indexed sections already benefit from local indexing. Consider only if measured RSS or tick results require it. |

The old Pumpkin binary block palette modes 0, 1 and 2 remain byte-compatible for IDs <= 65,535. Modes 3, 4 and 5 respectively encode homogeneous, indexed and dense sections using 32-bit IDs when needed. Anvil palette names and properties are unchanged. The numeric registry file accepts old IDs without migration and keeps removed IDs reserved. Java chunk palettes and update packets still emit vanilla IDs. The theoretical state budget is 2^32−1 IDs including vanilla; it is not a promise that memory or independent carrier/item/block limits support that many definitions. Older engines cannot read new wide modes or wide registry entries.

## Validation

The focused `pumpkin-data` and `pumpkin-world` test targets type-checked. The machine-wide build gate's `cargo test -p pumpkin-data -p pumpkin-world --lib wide` completed successfully: the wide-state regression exercises homogeneous/indexed/dense binary palettes, truncated input rejection, NBT and full chunk codecs, and stock-client palette projection. Two other filtered-in world tests passed. The gated `cargo test -p pumpkin-data --lib state_allocator_crosses_u16_and_preserves_saved_ids` also passed: ID 65,536 is assigned, looked up, reopened and preserved across removal and re-addition. Full engine compile and gameplay scenarios remain separate checks.

The gated full engine `cargo check -p pack-dev -p moddedmc-bot --tests` passed, including the native host, both legacy WASM hosts and the protocol. The gated `cargo test -p pumpkin-protocol --lib custom_ids_are_translated_at_the_java_wire_boundary` also passed after seeding the registry so its block-update packet carries internal ID 65,536 and verifying that the emitted VarInt is the vanilla carrier.

The baseline/candidate M1 comparison uses the **pack** profile for both binaries, on the same machine, with matching inputs and isolated run folders. Release-profile attempts before the machine-wide gate were interrupted and provide no usable benchmark. The candidate optimized pack build succeeded (16m 15s, gated, exit 0) at superproject `136e120b8d955adea3b98791f995c098d002a8a0`, engine `3e335a91dec8428aa92e9b27c4ddc88c8368f615`. Server SHA-256 `9fb4e0b84ecbf2bc45e8dc74d48418692b96af168ec27d0145e55803a56f5204`; bot SHA-256 `4dbbc98389b92d5f3c5a17bb7f3e466e6f1d4f40d063a9f5cac211b8678a18e2`. The original baseline (superproject `3900c7c91f353587088deeff032682ee7ecc03b1`, engine `ecd25fd6148262b41ab8656cfe9b6674d1dcad96`) built successfully in a separate target directory (12m 43s, gated, exit 0). Baseline server SHA-256 `25020f42f8fd5a3a380b0d38e4550648d20389d3576c46d00120bc97f7459994`; bot SHA-256 `c27130215f6b3b6929a0cd92dd9c608b5e00fb60498142ce7ec172eaeae2cf92`.

### M1 measured before/after (original isolated branches)

Windows, i9-13900HX (32 logical CPUs), seed 20261126, one bot, view distance 4, 200-tick statistics windows and 20-second process RSS sampling. All eight runs below completed their scenario checks. Values are the last full 200-tick window (not pooled percentiles), and the sum of eight actual chunk-region files under `region/` only, excluding POI and entity regions. The same counter package (SHA-256 `6b3aec0c564e64fd86728d26edb2ba17388e6f62c4f43b70b18fc77154faf93d`) was used for all counter runs.

| Workload | Engine | p50 ms | p95 ms | p99 ms | RSS MiB | Chunk region bytes |
|---|---|---:|---:|---:|---:|---:|
| Fresh 10,000 barrels | Baseline | 7.584 | 10.207 | 12.008 | 375.4 | 35,041,536 |
| Fresh 10,000 barrels | Wide | 9.258 | 13.995 | 18.131 | 412.1 | 35,071,744 |
| Fresh 10,000 counters | Baseline | 11.673 | 20.620 | 23.296 | 400.1 | 35,259,392 |
| Fresh 10,000 counters | Wide | 12.332 | 20.869 | 23.745 | 451.1 | 35,254,272 |
| Same saved barrel world | Baseline | 6.759 | 8.320 | 9.424 | 242.4 | 40,835,072 |
| Same saved barrel world | Wide | 7.306 | 9.290 | 17.697 | 280.8 | 40,711,168 |
| Same saved counter world | Baseline | 10.814 | 18.707 | 23.022 | 289.1 | 41,182,976 |
| Same saved counter world | Wide | 10.552 | 13.750 | 22.046 | 331.2 | 41,261,056 |

The original fixed 20-second counter placement wait failed on the baseline, because placing all 10,000 took approximately 28 seconds. The complete log records both `placed 10000/10000` and `10000 live` despite that early assertion failure. Retained as a failed run, not included above. Both engines passed the acknowledgement-based fixture [state-ids-counters-ack.txt](../tests/bench/state-ids-counters-ack.txt), which retains both assertions and allows a 20-second settling period after placement. Both engines also loaded identical copies of the original saved barrel and counter worlds and confirmed persisted contents via [state-ids-loaded-barrels.txt](../tests/bench/state-ids-loaded-barrels.txt) and [state-ids-loaded-counters.txt](../tests/bench/state-ids-loaded-counters.txt). Saved-world manifest hashes: barrels `76dffefdd0c09c2576f3525203cab982fd643b6cdb5e9004db34b24ecfccb3a3`; counters `f6028db0487bc0503d9897da987fa925abc235b69eabed7e6429f87a101ff496`.

Observed RSS increased 37–51 MiB on fresh worlds and 38–42 MiB on identical saved-world inputs. The wide `ProtoChunk` generation buffer and dense section storage have a direct 2-byte-per-cell cost; the current measurements do not isolate their contributions. Chunk-region file sizes differed by less than 0.4% within each pair. All reported p99 windows remained below the 50 ms tick budget, but the barrel tail increased in both pairs. Concurrent builds were observed during these measurements and differ between runs, so these are preliminary measured costs, not a claim of statistically established performance parity. M1 uses the legacy counter fixture, not a registered wide-state block; high-ID gameplay and persistence require separate scenarios. Rebased integration validation remains pending.

On reinspection, the original baseline fresh-barrel log reports the 10,000-block fill acknowledgement after the RSS measurement. That pair is not a controlled steady-state placement comparison; retain it as preliminary evidence, not acceptance. The follow-up uses [state-ids-barrels-ack.txt](../tests/bench/state-ids-barrels-ack.txt), which waits for the complete fill, then settles for 20 seconds and verifies both corner blocks. The counter acknowledgement and identical-world replay fixtures remain unchanged.

The follow-up candidate restores two-byte storage in `ProtoChunk` for all runtime IDs that fit, including low custom IDs. The generation buffer promotes once to four-byte cells when a genuinely wide ID is imported or generated. A validated compact ID type preserves the full runtime identity (not a carrier) without a registry lookup for every read. This removes the unconditional doubling of ordinary generation cell storage. Dense section storage still uses full-width cells; measurement of the optimized implementation is pending.

The rebased full engine type-check passed after correcting the newly introduced native `compare_state` callback to accept full-width IDs. The gated `cargo test -p pumpkin-data -p pumpkin-world --lib wide` also passed (three world tests): the palette/chunk regression now uses runtime ID 425,982, verifies two-byte generation cells before promotion, and tests preservation of old cells and high IDs after promotion and growth. This is focused validation, not full M1 or gameplay acceptance.

### Live high-ID smoke tests (rebased candidate)

The optimized `pack` build at superproject `19fd31e1bf092ab657ba272bd632d6446637c889` and engine `a1eb872fe0426ae14ac0b6168fb102a4de6115e3` completed through the machine-wide gate (7m 18s, exit 0). Server SHA-256 `e73ba46b0f83724b6634d147bc32fb83bd5dd97da2d84624c443893e89dc68d7`; bot SHA-256 `97f064aaf7af559af4c8b09b78a082be39bd794ec07ac3dea3a93f43f14fdd03`. Both scenarios used seed 20261126 and a saved removed-state reservation at 425,981; the persisted registry was checked after the full scenario to establish that all newly allocated custom state IDs exceeded that reservation.

| Scenario | Registered states | Runtime range | Result |
|---|---:|---|---|
| `create-stone-walls.txt` | 28,059 | 425,982–454,040 | Pass: registration, placement, neighbour shape, waterlogging, loot, vanilla carrier and display entity, full restart |
| `p2k-saints-dragons-crucible.txt` | 48 | 425,982–426,029 | Pass: resource pack, native state transitions, recipe job persistence, output and item attributes after restart |
| `create-addon-kinetics.txt` | 28,064 | 425,982–454,045 | Pass: independent native module, service resolution, stress/overstress, axis change, restart and removal |

Create package SHA-256 `1033c66994d097c5d0aeb023aab642757fe05df7ea8d8e36df80bca083de1761`; Dragons original-assets package SHA-256 `867cf03452fd87e49515ba3e74726bb3abde2be898cd149ad03faf1b93ea6723` (rebuilt with the pinned Crucible rig assets); kinetic fixture package SHA-256 `07a356509d5f8d3bd571d65207de77d2cfe8343eb497d0170be2b7fbb053b77c`. Scenario log SHA-256s respectively `f2014a1534cef0ca94ce0532ec976302951ae03d26604ae77299a5ebdeeadfcc`, `32435891642e2e736f333e7d1dea90898b5910f0b64d1c9559a4b1517e2949fe`, and `3ff51ff279e0a7a84442708bb7dde66814a219a7fc4c352b2e66f2580ec5c971`. Registry SHA-256s respectively `973e18332913c2aa827f99a96fccb5588718907dff27f594ed7437dadfb62b82`, `1a70937cee7b338a2ff32f7db36dc73d5e883808d4bc5091aea2eb5b8e431fda`, and `44561fda0a1b4df25ec0759fac41d25501100c74dd5889c4b2a2c83211c15831`. These are three focused live passes, not completion of the full scenario suites or M1 acceptance.

**Independent stock-client carrier constraint.** A combined startup probe with that same Create package and New Age package `113fb8b13e319a348a1b4d409834cf06cb978caf8716072e774126856c7ee4df` failed before world initialization: `Could not open world content: custom block carrier slots exhausted`. Both native modules loaded. Log SHA-256 `532c6d270b5cb961911be3c16a6c75a305bf703e8630838b4ff1462ec6157564`. This independently reproduces the report in issue #72 and is not an ID allocator failure. Widening internal state identity does not make the finite vanilla model/shape carrier pool unlimited; a carrier solution must independently preserve stock-client rendering and collision. The failed run is retained, not counted as a pass.

### Controlled follow-up: identical saved worlds

The matching pre-W6 baseline uses superproject `d93f6d3bf45bbaa255bd0d7384d96ec013ac2042` and engine `5e706851fb9837d43a8301ffcbf45bf726d298ab`, built using the same incremental `pack` profile (8m 48s, exit 0). Baseline server SHA-256 `4da83caf12ee8caa129192aa1e124c9fa46ac03114990eb91180c8cc9acc4659`; bot `5bbec5a21d80620af39a8ea68af1fcc24ec317e833848d7b71975053d4a311de`. The candidate is the compact-generation build above. The exact same saved-world inputs and counter package (`b2e7295b5ee4a583e4111e7a69d7e4f36257509518e73a9137001e9d9d9d4f98`) were used on both sides. Two repeats alternate baseline/candidate order. All eight scenarios passed and none of their 30–31 two-second process samples detected a Cargo/rustc process; neither endpoint detected one either. This controls compiler contention, not every source of system noise. The tick values are medians of the two full reported 200-tick windows preceding the RSS marker in each log, not pooled percentiles. RSS is the process working set at the end of the 20-second measure step.

| Workload | Engine | Repeat | p50 ms | p95 ms | p99 ms | RSS MiB | Chunk region bytes |
|---|---|---:|---:|---:|---:|---:|---:|
| Saved barrels | Baseline | 1 | 5.887 | 7.791 | 9.075 | 242.0 | 40,818,176 |
| Saved barrels | Compact wide | 1 | 5.884 | 8.262 | 10.294 | 240.5 | 40,732,160 |
| Saved barrels | Compact wide | 2 | 6.130 | 7.992 | 9.615 | 241.1 | 40,744,448 |
| Saved barrels | Baseline | 2 | 5.995 | 8.056 | 10.881 | 239.4 | 40,856,576 |
| Saved counters | Baseline | 1 | 9.485 | 17.628 | 21.753 | 287.4 | 41,222,912 |
| Saved counters | Compact wide | 1 | 9.027 | 16.702 | 22.745 | 292.8 | 41,212,928 |
| Saved counters | Compact wide | 2 | 8.399 | 13.458 | 19.010 | 290.1 | 41,119,744 |
| Saved counters | Baseline | 2 | 7.564 | 12.014 | 17.986 | 286.6 | 41,268,480 |

Median of the two run summaries: saved barrels p50 +1.11%, p95 +2.57%, p99 −0.24%, RSS +0.04%, chunk bytes −0.24%; saved counters p50 +2.21%, p95 +1.75%, p99 +5.07%, RSS +1.55%, chunk bytes −0.19%. The large original memory increase is no longer observed; the counter RSS increase is small but consistent in these two pairs. The sample count is insufficient to establish statistical equivalence.

### Controlled follow-up: fresh worlds

Same binaries, seed, package and measurement method, alternating order. Each fixture waits for acknowledgement of all 10,000 placements before settling and measuring. All eight additional runs passed, with zero compiler processes in every 49–51 two-second sample and at both endpoints.

| Workload | Engine | Repeat | p50 ms | p95 ms | p99 ms | RSS MiB | Chunk region bytes |
|---|---|---:|---:|---:|---:|---:|---:|
| Fresh barrels | Baseline | 1 | 5.924 | 8.068 | 9.675 | 385.0 | 34,880,256 |
| Fresh barrels | Compact wide | 1 | 6.630 | 9.212 | 11.909 | 384.6 | 34,716,160 |
| Fresh barrels | Compact wide | 2 | 6.782 | 9.379 | 11.017 | 392.3 | 34,804,224 |
| Fresh barrels | Baseline | 2 | 6.458 | 9.331 | 12.051 | 384.1 | 34,850,816 |
| Fresh counters | Baseline | 1 | 8.227 | 14.868 | 20.441 | 413.1 | 35,184,896 |
| Fresh counters | Compact wide | 1 | 7.968 | 12.710 | 20.882 | 415.1 | 35,257,088 |
| Fresh counters | Compact wide | 2 | 8.303 | 13.116 | 17.594 | 414.9 | 35,210,752 |
| Fresh counters | Baseline | 2 | 8.249 | 12.802 | 19.276 | 412.1 | 35,180,032 |

Median of the two run summaries: fresh barrels p50 +8.31%, p95 +6.85%, p99 +5.52%, RSS +1.01%, chunk bytes −0.30%; fresh counters p50 −1.25%, p95 −6.66%, p99 −3.12%, RSS +0.58%, chunk bytes +0.15%. Across the 16 quiet runs the previous 37–51 MiB working-set increase has been reduced to median differences of 0.1–4.45 MiB. All measured full-window p99 values stayed under the 50 ms tick budget. The fresh-barrel median latency remains higher, and the modest remaining RSS differences and two-repeat sample size do not establish zero regression. Keep these limitations separate from correctness and the absolute tick budget.

The [machine-readable M1 evidence](STATE-IDS-M1.json) records all sixteen accepted runs, including individual 200-tick windows, input world identities, executable and fixture hashes, raw log hashes, process-sampling hashes, and chunk-region byte totals.

### Full-width gameplay regression checkpoint (2026-11-29)

The compact candidate engine (`3b49b2b0c849fc85bc21c5de6f4cddbf097235b2`) was exercised with a reserved historical state ID of 425,981. Create allocated IDs 425,982–454,040; Saints Dragons allocated 425,982–426,029. Candidate server SHA-256: `1BB8D25A48D4D54C2859234DA1FDFB4AD139725A3D20AFD6A57E121D068D106E`.

Create: 53 scenarios passed before the funnel scenario failed two assertions. A matching low-ID control passed; the high-ID failure remains unresolved. Saints Dragons: 11 initial scenarios passed before Ivy dialogue failed; the same fixture also failed at low IDs (issue #145). Subsequent high-ID passes include nucleus and ore world generation, spawn appearance (synchronized End platform fixture), roosts, custom spawners, egg trampling, Ivy trades, stun taming, breeding, wild taming, advancements, juvenile hunger, Dragonlord equipment, additional breeding, Varasuchus care, Nulljaw juvenile persistence and swarm combat, and Draconic Crucible. Natural spawning failed at high IDs and passed at low IDs, but the generation spawner uses unseeded random draws, so that comparison cannot isolate an ID-width effect. World-generation fixtures used their explicitly prescribed seeds; the first wrong-seed nucleus run is excluded. These are partial suite results, not a full-suite pass or a release sign-off.

The saved player inventory narrows the funnel failure: `run/state-ids-create-create-funnel-20261129040801/world/players/data/9bba5c53-a054-5e0c-8018-4b946153c9f5.dat` (SHA-256 `913FB2DAE7887DD176519328507254BC06FC4D7535A486BFDDA8607F55468979`) contains the two iron ingots in slot 1. The matching low-ID control's player file (SHA-256 `D3F6803916141CD686377D12FC9D8C27EFCE6FA105DB0A8725BF395CE5CD1A4E`) contains no iron ingots. The high-ID log also records the player's iron-ingot advancement immediately before the failed belt-display assertion. The items were conserved but reached the player rather than the barrel; the cause of that misrouting is not yet established. The next controlled experiment keeps the player at (2125.5, 100, 2116.5) during transfer, returning to (2121.5, 100, 2112.5) before opening the barrel, with all original assertions unchanged. Run both ID ranges on the same freshly built server and packages; a passing pickup-isolated fixture alone does not establish the original fixture passes.

The rebased pack build completed in 17m 46s (engine `523a4a8c506761a57802d5b4a7038e992ae927d1`, server SHA-256 `1B917C0D363D32E7A37C57470FBC9B34A88F3E55B9E256F022196606410A5EF0`, bot SHA-256 `CEE2FD8EAF4C1A6F27316F0B8EB1AE973130C75F3694AECDCD28E97C1F85E591`). The pickup-isolated high-ID run failed before meaningful transfer assertions: simulation panicked at the checked legacy conversion, followed by generation failures and shutdown. Scenario log SHA-256 `E967F6E7EEFB5EB4ADEE196F29EE132F66164C111F33BFB855E50A775B248883`; crash report SHA-256 `BEB0D88F88DF3C7A1F2DE2CBBB75034D7178270170DEC696FB3127FC2B4C6E2B`. The crash backtrace lacks symbols. The upstream flowing-fluid property decoder performed unchecked narrowing of arbitrary runtime states; engine `7b9a5ebe6` guards that vanilla-only arithmetic and extends the wide-state regression. The legacy WASM block-display getters also now project wide IDs instead of truncating them (`768492b2b`). Both corrections require a fresh build and tests; the fluid guard is a plausible cause-specific fix, not yet a proven resolution of the crash.

### Fluid guard and restart validation

The gated pack build at superproject `b6aa8b698533cba18014b26ad5a546fb6f87b00e`, engine `7b9a5ebe6aa992e5916d7f3bc8525bb2b9f8d16f`, completed in 332.82 seconds. Server SHA-256 `6671FD4BAB286B6863046DA488895946A9E39807DD81D8085BBD53EDF037B802`; bot SHA-256 `6433635F6F52B25761B7DF861963CD5C5C399E0E62CBEFA65FD6DB6F1A24862D`. The freshly compiled pack-profile test executables were run directly, serially: data 108/108 (`61897F3D44845E6AD9E477D46A2F3FF1E3802ADC680C8BD9716BB93D4997597E`), protocol 181/181 (`14EC9908CC6D463E99E09243FCA49768C4C014D4DC34E2872F6C77E2380BBE09`), world 353/354 (`B310CB13440CEFDEC832146C72C65B2F8306DD68B02E7FD0C6BA03B660C371FD`). The world failure was `nether_biome_hashes_match_vanilla` at chunk (121290, -208809), actual `a62625148d35cdbab88d402e191b82ec`, expected `f363263c99ccc91d32a2fb6311fd5a9a`. The same executable passes that test alone but fails when running the three biome-hash tests in order (after the End test). Its dependence on test order is confirmed; whether it also occurs on the matched narrow engine is untested. All wide-palette regressions passed.

The high- and low-ID pickup-isolated funnel controls both completed without a server panic, using the same Create package (`3B6D81DAB63713C5B597E4B81705BF6CDD04D038AB93B634671D0CCA122CC1D5`), fixture (`086EB54BE7EEF7EE1C9315231E3EBF39128EB1850A684C278E330A93A243F61C`) and seed 20261126. High IDs: four failed assertions, starting with two missing belt funnels during setup; startup fell 42 ticks behind with competing compilation. Low IDs: both setup checks passed, but the belt display and barrel inventory assertions still failed. Furnace, hopper and chute/depot transfer checks passed in both. Log SHA-256 high `48990B0B0B0BE1852EF5CF598DE1AA908056D938A989BF55C858DA4458A9E3A1`, low `64D64D5FA8219DE9FBDB9FBEC3BD37DEB797BF4AC41256F8796DA7E719262DEA`. Thus the earlier panic did not recur, but the transfer failure persists in both ranges with this changed fixture; setup differences prevent attributing it to ID width or ruling out a width regression.

The original Create stone-walls fixture (`464A13F815DE10DE34A3D7CFD705BFB679E4F9707A049740E3F377C52D41FF18`) passed every assertion on this corrected binary, including server-side state, vanilla wire state, display model, loot, waterlogging, save and restart. The registry contained 29,288 custom states spanning 425,982–455,269. Log SHA-256 `E6F0C59BFF6AD8492DF93CCC28C1AFA873BB545570BFA3098B39C3EBA9B7DDB4`.

Saints Dragons Crucible (`F4347C038E7DA5F159B47B0846E15F60C53767F57185AA5DDC2E9BB514B6134C`, package `37E402AAF32FF8845D10A20D152BC377214604ACD955122A5CAE0C3DF8244424`) also passed every assertion, including resuming a batch through restart, custom inventory output and subsequent vanilla output. Its 48 states spanned 425,982–426,029. Log SHA-256 `57DBBDBCD2FE42ECA0024157093B2C5BA8B7651D7ECC53CF0C592608330C0310`. These two positive restart tests are not a full-suite pass.

The synchronized original funnel fixture (`496FFC89D442ADCD90D750A373648785DB6B4E708AC6B7B9BA12E2A0DD926CE5`) passed at both ID ranges on the same corrected server, package and seed. It waits for login, both setup teleports and item replacement acknowledgements, and asserts the shafts, middle belt and both placed funnels before exercising the unchanged gameplay assertions. The high-ID run allocated 425,982–455,269; both runs showed the expected belt item display and exactly two ingots in the destination barrel, and passed furnace, hopper and chute/depot checks. High log SHA-256 `9A3FB5DD242899B25CE6B325BE240BF20932403B8521F7399AEEB1268CC37B9B`; low `C46B6F1BFAE716167ACF5E5BEE48692CB3024C51B4411EDD5446A2DE6CEAA796`. No player displacement during transfer or weakening of original assertions was needed. This supports fixture setup/timing as a contributor to the earlier failures, but does not prove every underlying transfer timing condition is identical across ID ranges.
