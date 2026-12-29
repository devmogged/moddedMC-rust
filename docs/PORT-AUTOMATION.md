# Automating native ports

The first milestone is a playable BUJA pack. Use its gaps to build tools that also work on the next mod. Start with [the importer](PORT-IMPORT.md) and [the mechanics list](MECHANICS.md). The importer reads release data and JVM instructions. The player runs a native package.

## How to choose the next job

1. Start with a player action that fails, for example feeding two animals or retrieving a stack after restart. Record the exact release, dependencies, defaults and expected outcome. Use existing scenarios where possible.
2. Run the pack plan. Check for an existing SDK operation, importer adapter, equivalent handwritten port and relevant Java method. On an update, focus on changed code, data, dependencies and configuration. Unchanged callers can inherit a change.
3. Rank gaps by distinct affected ports, then distinct behaviors. Break ties in favor of something players need to progress. Look for the smallest shared rule that removes repeated work. A one-off boss phase can stay handwritten.
4. Translate a well-defined subset. Test one positive example, one similar case that must be refused and a release change. Apply it to an actual port in the same batch of work. Keep shared host changes independent of mod changes.
5. Check the outcome in the running pack, including failure cases. Keep the reusable test. Record any remaining exception with its class, release and player impact. Use the next run to choose what to tackle next.

## What to automate

| Stage | Available now | Next useful result and how to prove it |
| --- | --- | --- |
| Release intake | [Modrinth pack and version intake](PORT-IMPORT.md#prepare-releases-from-modrinth), locked replay, digest verification, canonical paths and method deltas | Resolve loader, side, nested dependency and configuration constraints. Report incompatible or ambiguous inputs before generating. Compare the old and new dependency closures on a pack update. |
| Triage | Data families, registration shapes, Mixin targets, events and SDK candidates | Link handlers, overrides and callees to mechanics and scenarios. Start with Quark modules. Show disabled, client-only, ambiguous and unobserved cases separately. A hook match is a place to read. Factory override checks reuse this triage at the exact callback; stale or ambiguous notes do not become linked scenarios. A module default is reported separately from callback activity. |
| Registries and assets | Ordinary blocks, items, food, models, block families and selected tags | Recognize repeated factory helpers and components. Compare IDs, defaults, state space, drops and placement with the live registry. Stage restricted assets locally and check the resource pack using the client harness. |
| Recipes and processing | Crafting, stonecutting, cooking, [composting and fuel maps](PORT-IMPORT.md#generate-composting-and-fuel-rules), [Farmer's Delight pots and cutting boards](PORT-IMPORT.md#try-a-recipe-add-on-from-scratch), several Create processes and recipe add-on trials | Read machine inputs, duration, catalysts, residual fluids and byproducts where their meaning is known. Test the last unfinished tick, blocked output, cancellation and restart. |
| Creatures | [Registered factories, attributes, egg tests](PORT-IMPORT.md#generate-living-entities-and-test-spawn-eggs), fire immunity, reviewed goals, [food and temptation tags](PORT-IMPORT.md#read-food-predicates-and-temptation-goals), [births and persistence](PORT-IMPORT.md#check-births-and-persistence), [aquatic travel and one-tick checks](PORT-IMPORT.md#generate-aquatic-travel-and-check-swimming), sounds and biome pools | Extract repeated spawn, interaction and inheritance rules. Check priorities, target changes, offspring, carrier interference and reload against the release. |
| Interactions | [Seed placement, crop growth and harvest](PORT-IMPORT.md#generate-age-based-crops), hook ranking and SDK methods for use, damage, inventory and world changes | Translate repeated guards and effects only when side, order, cancellation, hand, return value and ownership are known. Check both hands, failed actions and two players. Use the existing transaction journal for item transfers. |
| World generation | Biome spawn lists with reviewed habitat rules, [ore additions](PORT-IMPORT.md#import-underground-ores), [plant patches](PORT-IMPORT.md#import-plant-patches-into-native-biomes) and [Jigsaw dependency tracing and staging](PORT-IMPORT.md#trace-jigsaw-structures-and-stage-local-templates) | Extend coverage to other configured and placed feature types and the placement of wild crops. Compare seed, biome, height and neighboring chunk boundaries, then save and reload. Keep custom terrain and structures explicit until their rules are understood. |
| Stateful systems | Native menus, shared storage, [configuration defaults and saved-slot checks](PORT-IMPORT.md#generate-release-settings-and-verify-saved-slots), [transfer recovery checks](PORT-IMPORT.md#generate-transfer-recovery-checks) | Derive transfers and machine transitions from storage and Create ports. Check item conservation during disconnects, chunk unloads and crash replay. |
| Presentation | Companion definitions, local asset staging and isolated client checks | Map reusable variants, sounds, poses, animation triggers and menus. Check actual frame and interaction results. Keep custom animation code separate. |
| Acceptance and updates | [Batch generation](PORT-IMPORT.md#generate-and-test-a-batch-of-native-projects), [project updates](PORT-IMPORT.md#keep-a-verified-project-across-releases), server probes, bot scenarios, [client harness](CLIENT-HARNESS.md), release comparisons | Link each reviewed selection to its source and relevant tests. Rebuild affected packages, run the shared pack probes once, then exercise changed behaviors and dependent ports. Surface stale outputs and missing test evidence. |

When a release changes, the impact report keeps possibly affected old and new handlers visible. Only current, non-stale bindings belong in its suggested scenario lists.

## What a generated feature owns

Keep the release digest, class or data path, signature, selector and arguments in machine-readable analysis. Use a typed operation with explicit preconditions, output and refusal reasons for each supported behavior. Reuse the same operation for Rust output, update diffs and test inputs. Extend these records as real adapters need them.

A checked-in rule chooses what the generator owns. Generated modules are replaceable. Custom behavior, initialization, local fixes and dependency wiring live beside them. Compare against the previous release before writing. Refuse to overwrite edits, remove saved IDs, silently change ordering or turn a custom predicate into a default. Require an explicit migration decision for saved state. A missing rule, an unsupported shape and a tested handwritten implementation mean different things.

The existing `--modules` lock can own a generated `src/release_item_catalog.rs`. Its ordered `catalog-rules.json` keeps reviewed native IDs, compatible vanilla carriers, typed components and module gates. The pinned release supplies labels and models. Quark, Alex's Caves and Create Crafts & Additions use this path for existing registrations; a label or model does not admit a new item. Named dynamic profiles still belong to the native consumer.

For container admission, `port_native.py RELEASE.jar --nesting-policy POLICY --port MOD --check`
regenerates the game-facing `moddedmc:non_nestable_container_items` tag with `--write`.
It derives each literal Shulker entry from the allocated class and matches Create package
variants through the tagged, registered factory and its released tag. It can also prove
a direct server Boolean with a false default; that fragment is conditional and its
native provider **must** disable only its own contribution when the setting is true.
Backpacks retains its existing setting for that purpose. An absent override, unresolved
factory or arbitrary dynamic predicate does not establish that an item can be nested.

For an ordinary recipe consumer that needs to admit annotated materials, use
`port_native.py <release-jar-directory> --crafting-materials <policy> --port <crate> --check`
(or `--write` to regenerate). The policy pins each release and selects actual
shaped or shapeless recipes. The emitted Rust lists their direct ingredients
only when the original factory proves a base `Item` with default properties;
it does not infer purity from a resource name, model or recipe output. The
consumer still checks its own stack admission. The Backpack grid uses it for
Caves Pewen Sap, Farmer's Delight Straw and Create Andesite Alloy without
making containers, private annotations or other unsupported components eligible.

For Create processing, Crafts & Additions charging, and New Age energising, `machine-rules.json` binds an existing recipe family to its native book. The emitted loader shares stable datapack-generation checks and, for the item machines, memoized tag resolution and native stack validation. It never publishes a book read across a reload. Recipes remain live datapack inputs: the native parser, input selection, energy debit and output settlement keep their own rules.

The reviewed loader policy may also generate item ingredient dispatch. Charging and energising
retain their strict item/tag unions: a malformed nested choice refuses the ingredient, and item
IDs are not rewritten. Create processing retains legacy string and tag forms, default Minecraft
namespaces, and skips unknown alternatives. The renderer does not pick candidate stacks, alter
tag contents, debit power, or write the outputs. Result-field profiles preserve each family's original
representation: wrapped or flat Create outputs with an optional fluid amount, charging's
double-precision chance, or energising's single-precision chance. The native consumer still
validates component semantics, counts, chance bounds and registration. Both selected profiles
are visible beside the recipe family in the existing generated-module report.

New reviewed machine ports select one `codec`: `create_processing`, `charging`, or
`energising`. The codec binds the envelope, ingredients, and result shape to the pinned family.
Create retains its singular and list forms and legacy aliases. Charging and energising borrow
the source recipe's input and results without cloning them, but still distinguish required versus
defaulted energy and keep their own result limits and chance widths. Older separately selected
ingredient and result policies remain reproducible; they cannot be mixed with a named codec.

The existing machine-reload scenario exercises those distinctions when its override pack is
enabled. Create accepts bare IDs and tag strings with a wrapped result. Charging and energising
must select a matching leaf from a nested strict union. The same three phases still assert the
original exact outputs, empty buffers and remaining energy; this does not add a second scenario.

For these three release codecs, use the generated `roll_processing_count(n, chance, next_float)`
for each nominal result stack. It keeps each unit whose draw is at most the chance; guaranteed
stacks take no draws. Create processes each paid input separately, while New Age multiplies the
*realized* stack count by the paid input count. This is not a loot-table or sequenced-assembly weight.

The same three codecs generate a result-template binding. Its shared Rust implementation keeps
set, absent and explicitly removed item components distinct. The 1.21.1 enchantment
`levels` wrapper is flattened for 26.3; `show_in_tooltip: false` hides that enchantment
component without discarding the enchantment or unrelated tooltip settings. Ports still validate
their own count, chance and energy contracts, and the running host must accept a patched stack
before the recipe can take input. This is not a generic migration of every historical component
payload, or an interpretation of an unrecognised recipe serializer.

For machine inputs, the emitted decoder indexes candidates by item ID but retains each
typed ingredient as a predicate on the actual stack. Strict components compare complete
component sets; non-strict predicates compare just the requested components. A legacy enchantment
predicate retains its own tooltip flag without comparing unrelated hidden components. The shared
evaluator also composes unions, intersections and differences. Original 1.21.1 accepts
level-zero enchantment entries but stock Java 26.3 cannot represent them. A recipe with
such an entry is rejected in full, not broadened to its remaining entries. A plain item/tag recipe
uses its existing release-specific decoder and does not read components at selection time.
A burner that matches a normalized fluid stack or a block recipe that matches a default
item is not an instance of a paid live-stack predicate.
Adopting a named profile requires the target crate to depend on the two small shared
processing crates and to pass the live item to its recipe book. Regeneration owns the
bindings and lock entries; it does not edit a handwritten machine's payment logic.

A port can generate multiple independent machine books in one module with `profiles`. The release
verifies each exact recipe family separately. Charging and Rolling Mill share the same generated
generation and tag-resolution machinery without sharing recipe matching or settlement. The
`legacy_json` loader keeps singular-over-plural recipe precedence and deterministic recipe ID
order for the Enchantment Industry printer and grindstone; both use the same generated reader.

A release need not ship a sample recipe to declare its family. A reviewed registration binds a
literal resource ID to its exact serializer allocation and constructor callback. The importer
follows the Forge registrar or Fabric recipe-info wrapper without running the Java mod. It stops
when the name, factory, registry or constructor argument cannot be traced. For the Nuclear
Furnace it emits the SimpleCooking serializer's default duration (100 ticks before the furnace's
speed multiplier), not extra recipes. Caves and Enchantment Industry continue to read actual
datapack values at runtime. A single generation is published only when the complete load is
stable; individual parser refusal, output bounds and payment remain native port logic.

For moving model parts, `parts-rules.json` selects reviewed static Flywheel fields and the states
that use them. The importer follows the literal ResourceLocation factory and accepts only a
model JSON present in the pinned JAR. It emits native model identities and maps the chosen
display aliases, preserving unrelated or custom entries in the installed manifest. The module
lock covers just the selected aliases, so unrelated authored parts can change independently. The Create
Fluid and Storage ports and the Crafts & Additions Energy provider use it for the three
shifting parts. Central Kitchen also binds both chef-hat sizes to the existing Burner Hat
service. Pose, connection, simulation and payment stay native.
Regeneration does not copy release models or textures into the repository.

The machine layout pass also follows a released Forge WorldlyContainer's guarded core facing,
ordered literal slot arrays and stock insert/extract overrides. For Alex's Caves it generates the
furnace's bottom output/waste order and side-specific recipe, rod and barrel routes. Unknown
branches and out-of-bank indices are refused. Recipe matching and the physical payment still
belong to each port. Across Create Millstone, Crafts & Additions Rolling Mill and New Age fuel
acceptors, a shared output proposal now returns a unit only after the native owner accepts
the exact debit; probing never runs the owner's commit.

The same command owns `src/release_saved_fields.rs` through an explicit `persisted-rules.json`.
The pinned block-entity class must load and write each selected primitive through a literal NBT key
and the same instance field and CompoundTag argument. A reviewed positive guard must enclose the
pair on both paths, or both operations must be unconditional on normal exits. A single, direct
same-receiver/tag tail call may reach a verified private reader. Create tank shape,
Quark trough RNG, and Alex's Caves furnace progress use the resulting Rust accessors. Unknown or
changed keys require migration review; bounds, inventory, and machine transactions stay in the
handwritten implementation. The native policy decides missing/wrong-type behavior, rather than
copying Java's coercion rules into the Rust world format.

A single-value storage codec can instead use `scalar_codec: "I"` or `"J"`. Give the exact
read/write descriptors and one field. The importer derives the literal key and width from both
methods: an original tag argument must receive the write, and the read must reach a typed setter
or an unmodified optional-value callback. If the latter takes an action, `scalar_action` names
the reviewed enum class and execution constant, so a simulation path cannot match. See the Tesla Coil, Energiser and Refined Controller
policies: `energy` (Int), `Energy` (Long) and `stored` (Long) are distinct. A renamed key on
one side, conditional or computed IO, multiple writes and transformed optional values stop
generation. Capacity, component nesting, malformed-data handling and payment stay with the port.

Direct modern block fields can use `value_defaults: true`: select a void instance
`ValueInput.getBooleanOr/getIntOr` literal-default assignment and the same key, type and field
written by `ValueOutput.putBoolean/putInt`. The writer must be unconditional on normal exits
or a single same-boolean branch that omits precisely its released default. Computed defaults,
ambiguous writes, reassigned arguments, opaque control and unrelated conditional stores are refused.
For each field, choose the existing native behavior explicitly: `native_read` is `default`,
`reject` (absent defaults, wrong type rejects), `required` (both absent and wrong type reject),
or `none`; boolean readers require `boolean: "nonzero"`. `native_write` is `explicit`,
`omit_default` only for a proved nondefault Java store, or `none` when the caller owns writing.
Optional `expected_key` and typed `expected_default` guards refuse changes to reviewed literals.
An explicit `child` may select one same-literal `ValueInput.childOrEmpty/ValueOutput.child`
of the original tag, stored once to a local that dominates each selected operation. Reassignment,
conditional initialization, alternate receiver, copied/nested alias and mismatched child/key
are refused; exception-containing methods stay opaque.
Refined Storage's Autocrafter `locked`, `wp`, and `vaum`, Easy Villagers' Auto Trader `Trade`,
and Simple Storage Network's import/export `operation.limit` use this form. The native caller
retains visibility inversion, required versioned fields, absent outer defaults, index/range
checks, item/slot data and transactional ownership. The SSN connectable class has an unrelated
exception handler and is not a generated owner; its independently reviewed matching literal
is guarded by the exact raw `peer_class` member SHA-256, with missing, changed or active
version-specific definitions refused without interpreting opaque methods. Do not infer Java
coercion, field layout, or payment from these direct operations.

A port can add a `profiles` map to the existing policy for additional block entities.
Each named entry is another complete persisted-field policy, emitted in its own Rust module.
The importer checks one release digest and batches all selected class reads. Create's gauge dial
and Quark's bottled cloud lifetime now share their ports' existing generated file with the tank
and trough; New Age uses the same pass for heater temperature. The native caller still owns
finite-value checks and the distinction between a missing field and a malformed saved value.
A profile or field change remains part of the saved-state migration review.

## Capture behavior once

The static importer never runs a mod. For trusted releases with hard-to-read behavior, use the existing isolated reference harness and the same actions on both servers. Start with one reproducible action. Record release and engine digests, configuration, seed, initial state, ordered inputs, relative tick and observable changes. Compare inventory and cursor counts, block states, entity state, emitted events and failure results. Normalize only unstable identities such as generated UUIDs. Recheck random behaviors with controlled seeds or distributions. Keep opaque code under review when only one path was observed.

Prefer a small replayable scenario over a permanent recording of a whole world. Keep binaries and restricted data in cache. Promote reproducible fixtures that detect a real regression. Reference observations should supply expectations independently of the Rust generator.

## How to know it saves work

Keep recognition, reviewed selection, matching generated output and verified gameplay separate. A generated goal can leave an entire custom movement controller outstanding. A checked file can still be unwired. Report checks that failed, were skipped or never ran.

For the current pack use the same pinned release manifest before and after an adapter. Record changes in distinct ports, selected behaviors, skipped cases, manual investigations, edit and build rounds, checks passed and active time. Include token counts only when measured. Separate first-time tooling cost from reuse on another mod or update.

For transfer to new mods, freeze a small licensed holdout from the existing corpus with release hashes, dependencies and acceptance scenarios chosen before adapting. Cover a recipe add-on, ordinary blocks or food, a creature and a stateful interaction. Compare equivalent manual and assisted work through the same acceptance checks. Keep failures and unfinished cases in the result. A whole-port speedup needs this end-to-end evidence.

### Replay the four-release transfer trial

The [frozen NeoForge 1.21.1 releases](../tests/fixtures/port-import/four-releases.lock.json) came from outside BUJA and the 15-release sample. They are now regression cases. Use fresh releases for future claims about unseen mods. Supply a trusted native Farmer's Delight package and the 1.21.1-1.3.4 Java release (SHA-256 `139ad7696462c89c03eea463f805abffa552526c5dadaadae221dd9624cb197c`). The add-on uses that dependency even though its Modrinth entry omits it. The MoAnimals release also requires Architectury.

```sh
python scripts/port_intake.py --locked tests/fixtures/port-import/four-releases.lock.json --fetch --out cache/four
python scripts/port_pack.py cache/four/manifest.json --verify --all-stations --catalog --dependency target/mods/farmersdelight.mmc --dependency-jar cache/FarmersDelight.jar
```

Omit `--fetch` for a cached replay. Compare against the same command with `--asset-jar` in place of `--dependency-jar`. The first run used importer code from `e3b2f2a809`. The live checks below used the same native packages and release hashes on both sides.

| Release | Acceptance cases chosen before adaptation | First run | With provider lookup |
| --- | --- | --- | --- |
| CHA-S | Craft saddle and three horse armors, check ingredient debit and missing string | Four outputs passed | Same. The stock-table `--craft-debit` and `--craft-missing minecraft:string` adapters produce explicit debit and saddle refusal checks; the refusal is not yet run on this release |
| Veggies Delight | Bake sweet potato, eat it in Survival, place and break broccoli crate after restart, grow and harvest broccoli | 36 foods including the baked potato, 27 recipes | 59 foods, 32 recipes, including 23 checks for the nourishment effect. Raw potato, crate and crop still missing |
| MoAnimals | Spawn a duck from the egg, check motion and reload | No generated package | Still open |
| Storage Drawers | Craft and place oak drawer, store ten stone, reject another kind, restart and retrieve all ten | No generated package | Still open |

The factory scan on the same lock traced 124 direct supplier constructions in Veggies Delight, 69 in Storage Drawers and six in MoAnimals. It found nine further nested constructors in MoAnimals, including Duck. The broccoli crate resolves to a Block and a BlockItem, and the framed controller to BlockFramedController. The reader leaves the builder, properties and stateful gameplay for review. These are source locations only. Replay with `python scripts/port_factories.py cache/four/manifest.json --json`.

The same command locates 13 non-constructor returns for review. Storage Drawers has seven terminal `build` calls (two block entity types and five components). MoAnimals reads four serializer fields. Veggies Delight builds a creative tab and returns a placement callback reading a codec field. `return_site` records the instruction just before the object return; `preceding_calls` and `reads` describe the supplier, not argument flow. A `callback_field` belongs to the returned callback, not the supplier itself. None of these rows can bind a constructor. The caller warning still applies outside an unconditional initializer.

For block registrations forwarded through wrappers, inspect `variant_families` separately from `factories`. Each site lists the wrapper, captured arguments (zero-based wrapper positions), opaque config calls, allocation and any following method or cast. Its `variants` give literal caller values, destination field, assembled ID and matching blockstate hash. The reader checks a final block-registry holder, an optional forwarding overload and exact Java string joins or literal boolean choices. It never infers an ID from the field name, executes an initializer or binds these entries to Rust.

Storage Drawers 13.11.4 adds **138 IDs at 17 review sites**. It traces 91 captured variants, including `oak`, `1`, `false` → `storagedrawers:oak_full_drawers_1`. It traces another 47 literal wrappers with no captures, including controllers, a framed trim, the framing table and 43 meta blocks. For those meta blocks, `side_list_append` records the name added to a previously initialized final list. The separate `item_guards` evidence follows those entries into the same block-to-item iteration, verifies the path-membership check, and records the matched item registry and bypassed helper. `matched_ids` includes only entries whose registered path equals the literal actually appended. In the locked Drawers release, that one verified pass skips all 43 names. It says nothing about other explicit registration sites or creative-tab contents.

Return analysis proves that 84 of these suppliers return the allocation after a same-receiver setter; 54 return it directly. A declared superclass result must follow the exact class chain in the release. Missing methods, replacements, conditional paths and unknown casts stay review-only. Five other blockstates were already named by direct factory evidence. The lone asset with no matched registration in these scans is `keybutton_personel.json`; do not guess a binding from its spelling. These are Java source results, not loader behavior or native gameplay parity.

The separate `block_entity_factory_links` section follows two of those builder sites to precise source inputs. In Storage Drawers 13.11.4, `trim` passes the actual `framed_trim` block holder and references `PlatformBlockEntityTrim`; `framing_table` passes the framing-table holder and references `BlockEntityFramingTable`. Each has a literal block array, an exact supplier method reference and a single hash-pinned local service declaration. This records the archive's declared provider, not which provider an external classpath selects. Dynamic drawer-block lists, persistence and native block-entity behavior remain unproven.

A `component_codec_fields` witness identifies the actual final fields passed to a literal `DataComponentType.builder()` before `build()`. The same Drawers release has five persistent fields (`controller_binding`, `drawer_count`, `keyring_content`, `frame_data`, `detached_drawer_content`); only the first and fourth explicitly pass a network codec. Although the keyring class exports a stream codec, this builder does not pass it. This distinction is source-only: no codec schema, wire fallback, NBT compatibility or native behavior is inferred.

The same reader handles direct NeoForge `DeferredRegister` component calls, including builders created with `new`. Fields outside the inspected archive are unresolved references. Cached Sophisticated Storage 1.5.140 (SHA-256 `e9fc8ad47089ed8603f4d26bf7fe080a2ced42d4b19e0d714d469a1b00048832`) has exact operands for all 25 sites: 15 local final fields, 33 unresolved external field reads, and two literal `Codec.intRange` calls. The tank height passes 1 and 5; the render capacity passes 0 and 2147483647. The two item-mode codecs are exact local enum-typed fields. This records the operands, not enforcement or wire encoding. Cached Sophisticated Core 1.5.48 (`121230fb0333a16c7007c6be177075cb57ca9515e138eaea207a347921b876ec`) has 58 of 63 sites, with 34 local and 82 unresolved external reads. Unrecognized or computed codec operands stay review-only.

A separate `literal_read_defaults` witness records only whole scalar getters that return one exact `ItemStack.getOrDefault` result. In Storage, the absent `locked` component reads as false while absent `tier_visible` reads as true. These are source operands, not evidence about component writes, stored values, game behavior, or encoding.

The locked archives retain all 221 original factory rows. Check the same IDs, methods, source hashes and refusal behavior on cached releases (no download):

```sh
python scripts/port_factory_holdout.py tests/fixtures/port-import/four-releases.lock.json \
  --jars cache/port-jars/updates --expect tests/fixtures/port-import/four-factory-evidence.json
```

Both runs retained five unresolved tag failures for review after the first attempt. One inspection of a provider and consumer led to a reusable adapter. There was no matched manual port or measurement of billed tokens. Count the actions above separately from whole-mod completion.

In Veggies Delight 1.9.3, the same audit now links 19 NeoForge block items to the exact registered block used by the constructor. For the broccoli crate, the source reads the final broccoli crate block holder, calls its getter, and passes the result as the first BlockItem argument. The properties come from a no-argument Farmer’s Delight helper; its contents are not assumed. Each pair requires matching class and asset evidence, not equal names. The three other frozen releases retain their exact previous results. The links are source evidence, not placement, drops, or restart proof. With the exact Java and canonical native dependencies supplied and both SHA-256s explicitly locked with `--plain-properties-provider FARMERSDELIGHT_ID:JAVA_SHA256:MMC_SHA256`, the ordinary block generator can verify that the external `basicItem()` is public/static and returns exactly a fresh, unmodified item properties object. The block and item IDs must agree, the item's typed block holder must match the actual registered block, and the existing model, ordinary block properties and self-drop checks still apply. The generated report pins the dependency archive and helper class. Adding this proof changes Veggies Delight from zero to seven generated crates on the frozen inputs; other linked items remain outside the ordinary-block reader. Missing, modified, shadowed or ambiguous helpers never supply defaults. The pinned native package must also match the SHA-256 of the bytes copied into each trial, not just the package inspected during source analysis. This is a check against the caller's receipt at staging time, not an operating-system seal on the output directory.

The same offline factory audit can pair Architectury block and item wrappers by the actual final holder read by the item constructor. The locked MoAnimals release adds one exact source link: `moanimals:duckweed` is a `WaterlilyBlock` with a vanilla lily-pad property copy and `noCollission`, and the `PlaceOnWaterBlockItem` reads that exact holder. The three matching state/model assets are hash-pinned. This does not establish native water placement, loot or world generation. A property factory outside the understood shape remains review-only without invalidating the exact holder link.

The MoAnimals `serializer_holder_fields` audit follows four exact NeoForge registrations through unchanged suppliers, `EntityDataSerializer.forValueType`, and a holder stream codec into the key's literal initializer. These are **writable** registry-key fields, each with one exact initializer write and no other directly observed writer or setter in the archive. The serializer ID `raccoon_variant` and initial holder registry `racoon_variant` are deliberately kept distinct; the four matching registry paths contain 16 pinned entries. The same reader verifies the concrete entity's `SynchedEntityData.defineId` and default invocation against that field and registry. The preferred entries are robin, monarch, mallard, and rusty for Bird, Butterfly, Duck, and Racoon respectively. If unavailable, the source calls `Registry.getAny` on the same captured registry, then throws if empty. No fallback order is assumed. This does not guarantee external immutability, runtime selection, a numeric serializer ID, or packet encoding.

The duckweed holder also appears in one literal compost Invoker call (0.65f). The common mixin declaration and exact `ComposterBlock.add(float, ItemLike)` target match, but the observed lifecycle only calls it after `Platform.isFabric()`. The frozen release declares NeoForge, so the branch is inactive on that loader. `guarded_compost` reports that source evidence and its condition; it neither enables a compost entry nor guesses precedence over data maps.

Run `python scripts/port_crop_interactions.py <jar>` to inspect a mature right-click harvest separately from the plain crop generator. On the frozen Veggies Delight release the two rows are bellpepper and zucchini. Both read their registered age property, call the drop routine with 1–2 of the exact registered produce, then reset age 7 to 4 and discard the write result. Bellpepper uses a literal age plus `setBlock` flag 2; zucchini computes age minus 3 and uses `setBlockAndUpdate`. The immature branch forwards to the vanilla crop callback. Versioned JAR entries that could shadow a callback, supplier, holder, registry or vanilla parent are excluded. These are source operands and candidate checks, not evidence of client behavior, unloaded-target handling, or atomic drops and state changes. Both crops still require review before generation.

#### Isolated creature regression

The [living entity reader](PORT-IMPORT.md#generate-living-entities-and-test-spawn-eggs) also accepts Architectury registries and straight-line attribute tables wired to a loader event through a `BiConsumer`. For a platform-forwarded egg, the verified item registry supplies the namespace. The helper must preserve the name, holder, colors and item properties through to the constructor. Conditional calls, swapped arguments and ambiguous attribute bindings do not qualify.

The later static replay on the same lock found eight supported MoAnimals entity and attribute definitions (previously none) and eight egg-to-holder mappings. The Seagull's static reference resolves to the nearest recorded superclass declaring the same method and descriptor. A conditional override stops resolution. The two sets differ: the crocodile's water movement efficiency needs review (2.0 versus the engine maximum of 1.0), and one bird egg color exceeds the RGB limit. The crocodile's separate `factory_review` row retains the exact holder, supplier, dimensions and five literal attribute operands. The raw Java value of 2.0 is left visible for review; it is not clamped, passed to native bindings or treated as a runtime value. The direct and nested factory reports for all four releases were unchanged.

After the intake above, isolate the MoAnimals row in PowerShell. Set `$bin` to the directory containing matching `pack-dev` and `moddedmc-bot` binaries. Use a fresh run directory and replace `<trial>` with the output path printed by the pack command.

```powershell
$duck = Get-Content -Raw cache/four/manifest.json | ConvertFrom-Json | Where-Object port -eq "mods/moanimals"
ConvertTo-Json -InputObject @($duck) | Set-Content -Encoding ascii cache/four/duck.json
$fixture = "tests/fixtures/port-import/moanimals-duck"
python scripts/port_pack.py cache/four/duck.json --creatures "$fixture.json" --creatures tests/fixtures/port-import/moanimals-seagull.json --verify --bin-dir $bin --port-number 26670
$env:MODDEDMC_ASSET_JARS = (Resolve-Path $duck.jar).Path
$trial = "<trial>"
$attempt = (Get-Content -Raw "$trial/attempts.json" | ConvertFrom-Json)[-1].directory
$crate = "$trial/$attempt/crates/generated-moanimals"
python scripts/port_native.py $duck.jar --port $crate --entities "$crate/entity-rules.json" --entity-restart --scenario "$trial/reload.txt"
$ext = if ($env:OS -eq "Windows_NT") { ".exe" } else { "" }
foreach ($case in @("$fixture.txt", "$trial/reload.txt")) {
    ./scripts/scenario.ps1 -Scenario $case -ModsDirectory "$trial/verified/mods" -Exe "$bin/pack-dev$ext" -BotExe "$bin/moddedmc-bot$ext" -RunDir run/duck-trial -Port 26671 -Compression -NoCache
}
```

The opt-in `--entity-restart` scenario tags each dispenser-spawned or summoned mob and checks identity, release attributes and duplicate counts after an ordinary stop, without a manual save. Duck and Seagull both passed. The separate Survival check spent one egg and saw the tagged Duck move outside its spawn area and survive restart. The reviewed proxy is a parrot: the chicken proxy lost flying speed on restart. Adult duck eye height uses the inherited 85% of 0.55; custom baby scaling, original flocking AI and artwork are not covered. Only the native package runs; the Java release still needs Architectury to run upstream.

Run `python scripts/port_mob_bucket_sources.py <jar>` to review direct mob-bucket operands without generating capture or release behavior. MoAnimals 0.2.0 supplies one witness: the unchanged platform wrapper sends `snail_bucket` and its supplier to the typed NeoForge item registry; the bucket constructor reads the exact `moanimals:snail` holder, water and bucket-empty sound fields, a stack limit of one, and an empty bucket-entity-data default. The class separately declares `use`. A fluid operand does not prove that this handler places fluid, and the report does not prove capture, payload persistence or release. The archive and each source class participating in the binding are hashed. The guarded-use audit distinguishes direct fluid-placement instructions from inherited content calls and preserves the hit-cell and destination-cell checks as separate obligations.

#### Food helpers and independent returns

On Farmer's Delight 1.3.4, recognizing short literal effect helpers and named food conversions raises the source scan from 46 to 73 food profiles. With the matching provider's reviewed drink class, 26 additional item registrations resolve without changing previously recognized items. Alex's Caves 2.0.2 is unchanged, and a source-only replay without external providers leaves all four locked holdouts unchanged (including 37 registered Veggies Delight foods).

The native item and crafting probes also ran against a synthetic plain item with both returns. It refused use with a full hunger bar, and when eaten it gave one Bowl. The same item gave one Stick and no Bowl in a Survival table craft; a use-only variant had no crafting remainder. An intentionally wrong Bowl expectation failed after the craft succeeded. This checks the distinct return paths, not the upstream stew override or Nourishment gameplay.

With the matching native Farmer's Delight package installed, two fresh server runs consumed the generated Beef Stew, Chicken Soup, Bone Broth and `RABBIT_STEW_BUFF` profiles under fixture IDs. All four yielded a Bowl and applied Nourishment. The shipped Beef Stew, Chicken Soup and Bone Broth item IDs separately passed the same assertions. `RABBIT_STEW_BUFF` is a source profile for a vanilla stew override, not a newly registered item; the override and client animation were not tested.

### Structure transfer check

The initial importer could inspect JSON changes and import ore features. It could not follow Jigsaw links inside NBT or check a package for the reachable templates. Repeat the [structure checks](PORT-IMPORT.md#trace-jigsaw-structures-and-stage-local-templates) against the locked inputs from `port_intake.py xIZY0Uqm fqnsIp6d --fetch --out cache/structures`. Keep the local archives private. These two outside releases received no native mod edits or server play tests.

| Release | Structure sets without a reported dependency gap | Acceptance evidence |
| --- | --- | --- |
| Legendary Monsters 2.2.4 | 11 of 13 | An ordinary package lacked 17 templates. The local build passed all 11 native set checks. Seed 4267 reached Cloudy Temple and encounters in three dimensions. Tested seeded chest inventories across restart. Two custom generators remain open. |
| Dungeons and Taverns 6.2.0 | 7 of 35 | 388 distinct templates across the seven sets. Staged and checked `nova_structures/worldgen/structure_set/end_ship.json` with 142 resources including 122 templates. Dynamic aliases and custom features still require review elsewhere. |
| Terralith 2.6.5+26.3 | 0 of 8 | Followed 137 template references. Staging `terralith/worldgen/structure_set/rare_dungeon.json` stopped on a release override of `minecraft:frozen_river`. Six reachable templates alone do not establish the habitat. |

These counts measure the resource graph. They exclude any claim of complete gameplay, agent hours or token savings.

### Vegetation patches

Alex's Caves 2.0.2 had four named random patches absent from its native data.
The importer generated three and attached them at four sites across three
biomes. Mixed double-height plants still need review. The seed 12345
[server scenario](../tests/scenarios/alexscaves-biome-patches.txt) exercises
both Underweed habitats, the Forlorn Hollows mushroom and a Flytrap. Removing
the new data failed every sampled placement in a separate control run.

Regions Unexplored 0.6.3 (SHA-256 prefix `e7f2edd7bab869c2`) has 85 named
placements referencing these patch types. Handling single target strings,
heightmaps, water-depth filters and layer counts raised recognized shapes
from zero to 34. Of these, 31 have direct biome references at 99 sites.
This was a static holdout. Block support, native biome integration and
gameplay remain unverified for that release.

### Storage release updates

The first replay replaced handwritten defaults with two reviewed module policies. Repeat with `port_intake.py O68qXE0b Hcv9im6q --fetch --out cache/storage` and use the saved paths with [the settings reader](PORT-IMPORT.md#generate-release-settings-and-verify-saved-slots).

| Release pair or holdout | Generated Rust | Observed behavior |
| --- | --- | --- |
| Sophisticated Storage 26.3-1.5.137.2257 to 26.3-1.5.140.2274 | The original 66 fields (138 defaults) plus six provider-backed cooking profiles reproduce 72 fields (162 defaults) across the pair with Sophisticated Core 26.3-1.5.48.2535. | All 48 blocks matched the selected NBT fields on placement and kept larger saved counts after restart. Separate checks passed for general settings, inventory and upgrade overrides, limited barrel upgrades, tank configuration and tank columns. |
| Sophisticated Backpacks 26.3-3.26.23.2266 to 26.3-3.26.29.2294 | Six two-value profiles. Identical across the pair. | A filled backpack retained its inventory when crafted into copper. The update also contains optional Comforts recipes outside the selection. |
| Storage Drawers 13.11.4 | A parent-bound constructor scan found eight `unitsPerSlot` and seven `storageMultiplier` defaults, previously none. | A temporary reviewed Rust module compiled, matched all 15 values and reproduced its receipt. Drawer interactions remain open. |

The [cooking checkpoint](../tests/scenarios/sophisticated-storage-cooking-provider-checkpoint.txt)
starts each smelter with one stick and three sand. Under different speed
and fuel overrides, the manual buffer yields two glass and automatic storage
receives one. The server saves the first manual result and exits forcibly
before finishing the batch. Six source row-width defaults describe the
original screen and do not change the stock menu.

To repeat the Storage Drawers scan, pass the locked JAR to `port_settings.py` and
inspect `forwarded` on both declaring classes. The trial selected positive
Java integers saved as `u32` in a separate directory, not a checked-in
policy for the holdout. This change left the settings scans for the other
three locked releases and all four registration-factory reports unchanged.

Both original BUJA updates changed only the module receipts. The configuration test checks persisted slot counts. It does not measure fluid capacity, every upgrade effect or the cost of porting a whole mod.

### Accessory release checks

Curios 17.0.2+26.3 and the 26.4 preview have the same two [menu defaults](../mods/curios/settings-rules.json). The update dry run proposed only a new module receipt. Only the 26.3 build was run. The previous menu failed the new page test at the first arrow. The new package passed the [52-step client check](../tests/client/curios-pages.txt), including both pages and item identity after restart. The [server test](../tests/scenarios/curios-pages.txt) also removes the slot type and retrieves both saved items once.

The [joint test](PORT-IMPORT.md#test-accessory-layouts-across-releases) replaces a single-slot generator that rejected multi-slot layouts. Simple Storage Network 26.1.2-1.13.2 adds two charm slots to the preset. With only its tag and assignment, the second remote stayed in the player's inventory. Importing the missing slot addition let the same test wear three remotes, Create 6.0.10 goggles and a Sophisticated Backpacks 3.26.29.2294 bag together through restart. All 11 distinct items passed across the three add-ons. This checks routing and recovery. Each accessory's effect still needs a separate test.

### Native display checks

The [block state model importer](PORT-IMPORT.md) now supplies three shipping ports. A live check of Refined Storage, Create New Age and Create Crafts & Additions matched 211 release selectors to 227 native states across 52 blocks. Another 288 states are legacy facings outside the release rules. A temporary fixture that swapped the two middle controller models failed both comparisons. With the original block-only rules, replaying Refined Storage 2.0.9 to 3.2.1 kept all 176 model bindings and changed only the release lock.

One [reviewed controller rule](../mods/refinedstorage/models-rules.json) also generates 32 inventory definitions in the shipping port. All 32 were served with local 3.2.1 art. The client checked the [face textures](../tests/client/refinedstorage/controller-inventory.txt) on both sides of each threshold at twice the normal capacity. This exposed a missing dyed item that server inventory checks had missed. A threshold-only fixture updated one definition and the receipt without touching Rust. The same 3.2.1 rule on 2.0.9 stops for review of the changed energy storage class.

Real client checks covered controller charge boundaries, a dyed transmitter across restart, heaters, lighting and cake slices. A second run without the local Refined Storage JAR checked the controller's vanilla indicators.

The [asset reader](PORT-IMPORT.md#stage-and-check-native-display-models) replaced hand-selected files for local checks. It rejected the initial Quark server pack, where a fallback cube replaced the Totem of Holding. The [client scenario](../tests/client/quark-totem-curios.txt) now checks the spinning totem, recovery of the tagged charm into its slot and removal of the display. The [server scenario](../tests/scenarios/quark-totem-curios.txt) also covers a crash after the transfer commits and an occupied slot.

| BUJA release | Files added locally | Display parts checked in the server pack | Evidence |
| --- | ---: | ---: | --- |
| Quark 4.1-490 | 102 | 71 | All 48 client steps passed with Curios. The name, textured totem and particles were visible. |
| Farmer's Delight 1.21.1-1.3.4 | 2 | 1 | All 63 [skillet steps](../tests/client/farmersdelight-skillet-presentation.txt) passed, including both hands and an animated ingredient flip. |
| Sophisticated Backpacks 26.3-3.26.29.2294 | 0 | 8 | Checked the existing worn bag run's pack. |
| Sophisticated Storage 26.3-1.5.140.2274 | 0 | 67 | Checked the existing tank menu run's pack. |

The file count includes parents, textures and animation metadata. The final pack checks cover declared models and their dependencies. Visual review covered only the exercised scenes.

The [registration trial](PORT-IMPORT.md#discover-models-from-installed-packages) checked 2,737 IDs across nine BUJA mods. The first run verified 2,625. With the [sign check](PORT-IMPORT.md#check-dynamic-signs) and the connected Alex's Caves models staged, it verified 2,720, including 601 using only vanilla references. It served 1,892 before staging and 2,721 after adding 2,749 local files. No previously served ID was lost. Six unsupported registrations and eleven delivery gaps still failed the trial. These include custom item renderers, missing release textures and malformed source models.

The focused run verified all 88 placed sign styles across Farmer's Delight, Quark and Alex's Caves. The first client run exposed missing chains and off-centre posts despite successful text edits. The converter reproduced all 33 reference sprites and editor backgrounds for eleven vanilla woods from 1.21.1 to 26.3. After conversion the generated 99-step client scenario saved text on six signs. The capture showed all three hanging signs attached and the standing editor post centred. Each editor type was sampled once per namespace.

A focused trial passed all 739 selected IDs across six ports. It covered the two Sophisticated ports, Refined Storage, Simple Storage Network, 32 Legendary Monsters spawn eggs with package-generated tint definitions, and 16 Quark stools and 34 chests. The [stool client check](../tests/client/quark-stools.txt) passed all 72 steps including a piston push and pull. The chest check traced all three sprites and every state in the client material catalog. It did not exercise the chest animation.

Checking the [target client JAR](PORT-IMPORT.md#discover-models-from-installed-packages) exposed seven invalid sail models in an otherwise green 101-ID Small Ships package. The corrected package passed all 101 checks against Minecraft 26.3. Rechecking the 2,721 delivered IDs in the nine-port sample found no additional missing stock paths. A separate Saint's Dragons run flagged two stock texture references for review.

The [animated display trial](PORT-IMPORT.md#check-animated-displays) resolved 14 Small Ships and 32 Saint's Dragons rig models. Two generated 26.3 client scenarios passed 97 and 49 steps. They checked that the companion extracted animated frames for every listed model. A separate negative control with GeckoLib disabled failed on the first hull. This checks the default frames. Movement, timing and contact with the ground still need gameplay checks.

The [client batch runner](PORT-IMPORT.md#run-a-batch-on-the-real-client) selected 39 fixtures for Create Enchantment Industry and Create New Age with Create installed. A two-case pilot with local release art caught a stale printer model assertion, continued with the other add-on and passed all 445 [New Age Ponder steps](../tests/client/ponder-create-new-age-all.txt). The checks cover the selected interactions. A step count includes setup and says nothing about untested features.

Comparing those builds with an earlier local trial caught ten missing block state rigs despite three more verified registrations. The rebuild lacked the Nucleus and Crucible animation sources and retained static models in their place. Both registrations failed the baseline check. The two missing stock textures also remain open. Keep prior reports when rebuilding packages or changing Minecraft versions.

### Joint startup and gameplay selection

The [scenario selector](PORT-IMPORT.md#run-the-server-checks-linked-to-a-change) found 930 runnable fixtures and 46 blocked ones for a local nine-port selection. These are discovery counts. A separate `--pack-boot` run started 31 existing BUJA packages together, joined twice and retained three tagged emeralds through restart. The local set omitted Epic Knights, Musket Mod and Siege Weapons. It included both compass mods in a single package. This was a compatibility sample using cached builds, not a fresh release build of the entire pack.

With only Small Ships and Create Central Kitchen selected, the preflight identified both missing providers, Create and Farmer's Delight, although both packages were available in the directory. It left the selection blocked without running a server.

An older Central Kitchen archive still produced tree bark with the byproduct disabled. The [workspace build](PORT-IMPORT.md#run-the-server-checks-linked-to-a-change) rebuilt four packages once for three configuration scenarios and all three passed. A second selection built four packages for six checks across New Age, Crafts & Additions and Enchantment Industry. All six passed. The client path built three packages and passed the 61-step Enchantment Industry machine check. The New Age goggles case lost its client during resource loading. These runs measure repeatable verification of existing ports, with gameplay implementation still required for unsupported behavior.

The [retry filter](PORT-IMPORT.md#run-the-server-checks-linked-to-a-change) reduced a local 147-case Create add-on run to the three failed cases. It rebuilt Create, Enchantment Industry and New Age from source. The forger, enchanted apple assembly and mechanical crafting checks passed. The earlier run changed harness versions midway and remains invalidated. A separate client retry selected one of four scenes and passed all 280 steps of the machine model check. These figures measure how much work was repeated during diagnosis. Neither retry certifies its whole batch.

The [client selector](PORT-IMPORT.md#run-a-batch-on-the-real-client) previously missed every scene in a named subdirectory. Selecting `refinedstorage/*` found all 22 in that suite with one package. A two-scene pilot built the workspace mod once and passed 137 grid search steps and 51 interface steps in separate 26.3 clients. Discovery does not establish that the other scenes pass. Exact names keep the suite prefix in retry reports and hook bindings.

The [external fluid scene](../tests/client/refinedstorage/external-fluid-storage.txt) failed at line 12 on a live server with only Refined Storage installed. The setup check now finds that same missing tank before building. Listing the suite reported 21 available scenes and one blocked. Adding `--with-package sophisticated-storage` made all 22 available. This check identifies direct setup references with a unique owner. A live run still has to prove the interaction.

### Transfer recovery checks

Seven old Simple Storage Network scenarios used an obsolete withdrawal gesture or crash commands. One [overflow fixture](../tests/fixtures/storagenetwork-overflow.toml) now generates all seven. The [Refined Storage fixture](../tests/fixtures/refinedstorage-grid-external.toml) uses the same generator for four cases with an inventory destination. All eleven passed on a native server. A marked diamond crossed a chunk boundary into a single ground drop in one setup. Seven marked diamonds moved from a barrel into a player slot in the other. Both setups check rollback before the decision and the committed result on two cold starts. Selecting the action and its expected outcomes still needs review.

For energy and other integer stores, list each block position, NBT path, numeric type and expected balances once. The [stationary](../tests/fixtures/create-new-age-stationary-transfer.toml) and [moving](../tests/fixtures/create-new-age-mounted-transfer.toml) fixtures generate eight cases. The generator rejects a nonconserving example. For an automatic retry it freezes ticks before loading the participants, checks the saved decision, resumes the transfer, then checks the result again after a second restart.

### Native menu checks

The Simple Storage Network 1.13.2 [filter trial](../tests/client/storagenetwork-filter-screens.txt)
recovered 72 sample positions and 16 button rectangles from four screens.
One inherited helper provided all four player inventories. Ten auxiliary
positions and two number fields remain reviewed by hand. The [operation
check](../tests/client/storagenetwork-operation-samples.txt) caught a managed
menu reopening that returned the cursor on the first sample click. Keeping
the view open preserves the marked stack across successive edits. These
checks cover interaction and geometry. They do not establish pixel parity.

[Layout extraction and GUI staging](PORT-IMPORT.md#generate-menu-dimensions-and-stage-gui-art) read the Simple Storage Network 26.1.2-1.13.2 grid enum and confirmed a shared 176×256 size across four constructors. The importer now produces the Rust dimensions, guards layout updates and assembles the expanded background from seven local sprites. Slot coordinates, click policy and transaction bindings needed manual work.

| BUJA release | Declared GUI textures resolved | Scope of verification |
| --- | ---: | --- |
| Simple Storage Network 26.1.2-1.13.2 | 5 | All five in the final server pack. Real-client row scrolling, search, JEI, scaled crafting and restart. |
| Easy Villagers 1.1.49+26.3 | 6 | Local staging. The initial pass rejected the station model's sprite object. |
| Farmer's Delight 1.3.4 | 40 | Local staging including the native GUI manifest. |
| Small Ships 2.0.2 | 3 | Local staging including the rename screen. |

The expanded [stock test](../tests/client/storagenetwork-catalogue.txt) uses a framebuffer assertion because the first scaled screen accepted input while clipping the top rows. The test selects the 55th entry without changing the player slot of the same index. After one craft and a restart it expects 64 logs in inventory, 31 in storage and four planks.

### Repeat the Java release trial

This fixed set of 15 NeoForge 1.21.1 releases exercises different registration styles in food, building and creature mods. The importer has been adapted using these releases. Keep a fresh sample separate when measuring how well a change generalizes.

```sh
python scripts/port_intake.py TuD0Zvi3 9bEpNrvK XrUKaWrw dauEcrnZ qkTeGOXY 3kpPjcTc 9XTU6J5n jVdb0r4W u7BRX44F M9SMxdTX sAaG4pSA ja5Qg1xw hxl0dMZ3 DpW4EgJo j5Nzh8kh --fetch --out cache/java15
python scripts/port_intake.py XTVZDOol --fetch --out cache/java15-art
python scripts/port_pack.py cache/java15/manifest.json --verify --all-stations --catalog --asset-library cache/java15-art/manifest.json --local-server
```

Follow the [native trial prerequisites](PORT-IMPORT.md#generate-and-test-a-batch-of-native-projects). Reuse the verified manifest on both revisions and supply the same server binaries. Farmer's Delight supplies a shared crate texture. No extra native dependencies or creature rules are supplied in this trial. The original JARs have required Java dependencies listed in `intake.lock.json`. These runs exercise the generated Rust subset only. Compare `summary.json` and `work.json` across all 15 inputs, including the releases with no output and every untested recipe. Record which player actions passed, how much source inspection the changes required and the time spent on failed attempts.

For a regression check on loop expansion, compare the Stoneworks release's blockstate paths with its generated IDs. Its 572 blocks span 53,510 states across cubes, pillars, slabs, stairs and walls. Each has a stonecutting recipe. Check both the matcher inputs and the bot's workstation actions. A count alone would miss swapped materials, missing drops or a vanilla replacement registered twice.
