# Rider cargo: default rendering and transfer evidence

This is a narrow acceptance record for Saint's Dragons 0.9.88. It does not mark
the port ready, waive a failing custody check, or authorize upstream art.

## Exact observations

| Variant | Result | Report SHA-256 |
| --- | --- | --- |
| Default 75fcbb6d preview, original rider fixture | 22 pass, 1 fail; no screen | `cfff88e9f0817849badafaf47fcea4482caac88579f9a2bfadbd1335998e2209` |
| Same preview, explicit passenger and saved attachment checks | 29 pass, 1 fail; client closed the received menu because its required texture was missing | `0035d1d605d2cd858130ed5695b7cc18ad41f148440d52ce7c535139b8900d53` |
| Same native binary, only the neutral texture added to the archive; QuickMove | 39 pass, 1 fail; menu and both stacks rendered, chest remained attached and player slots unchanged | `e3d659a5e7129d7525d8da93d8d4e3425b13140faf1003944f0710c99dfd1940` |
| Same neutral-texture archive; ordinary Pickup | 43 pass, 1 fail; inventory and cursor empty before/after, saddle and chest state bytes unchanged | `05c9d778b7fe4280743f9de78609eb00be8fe3dcb395deb5f4e6620c647089b8` |

The [Windows baseline](https://github.com/devmogged/moddedMC-rust/actions/runs/50438192206/artifacts/17290570929)
used Pumpkin a2c0b0ae. Texture-only archive SHA-256
`b73a4de9eae41b120f276d3745dbecc80012df804a002588cc78dac5a1ab1651`.
The neutral atlas shipped by 4eef8b31 is project-authored, with no copied UI art.
Its synthetic packaging checks verify default inclusion and exact optional
replacement without duplicate entries or implicit overwrite. The original
missing-texture failures and the later click failures are independent.

## Custody boundary and next discriminator

Pinned upstream jar SHA-256
`1093be9e314248646162bf8362e30cee63f6c6ed57d1f6590ce784cc69aee532`.
Its `DragonInventoryMenu` dispatches slot 1 QuickMove through an explicit
player insertion followed by attachment removal only on success. Its ordinary
chest-slot removal callback also removes the attachment. Neither observed
failure is evidence that upstream forbids the action.

The native path is client container input, then
`ManagedScreen::on_slot_click` (live validity and view/access projection),
a Pickup or QuickMove trial, then `persist_managed` (durability preparation
and stack encoding), and only then `cargo::changed` through the 18-byte
context in `crucible.rs`. Cargo validates owner, exact view revision, stack
shape and capacity before `commit_external`; it writes the backing attachment
state before publishing a re-open. An unchanged authoritative attachment
and player inventory fit refusal at several of those boundaries. The passing
client click directive does not prove that the callback was reached.

If diagnosing further, instrument a private, read-only cargo callback witness
for the same exact fixture and a negative control. Separately observe validity
and a proposed chest-slot change before persistence, then commit acceptance.
No witness means inspect packet/view and managed transaction preparation, not
relax the cargo guard. A positive callback witness must identify the exact
refusal before changing mod behavior. Retain the existing reds; do not simply
repeat either unchanged click. No shared engine or SDK change is proposed here.

## Durable-save discriminator on the exact d2bd3464 Windows inputs

The stock Windows host is artifact [17296045870](https://github.com/devmogged/moddedMC-rust/actions/runs/50451654663/artifacts/17296045870), engine a2c0b0ae. For diagnostics only, the stock archive was given a privately rebuilt, logging-only native DLL (no engine or SDK change; all other archive members match stock). Diagnostic archive SHA-256 `4574fd943f8f752f0b014a36bae93b563ee212ce37f41d6e22ade7296bf51e83`.

- With fixture defaults, the direct deposit reached `cargo::changed` and proposed the single shard but never entered persistence (48 pass, 1 fail, 5 not run, report `cc805dfca22c77118659f53dc91a8821740a29cae1205a3620457d1cd7ef2801`). Real players require a menu checkpoint; `prepare_menu_save` returns no save when player storage is disabled, and the external transaction then rejects before the saved-data callback. This explains why the missing save is a test precondition, not a work-around required in game code.
- With `properties save-player-data=true` verified in effective config, the corresponding real Java direct deposit passed **54/54**: the callback and backing save accepted, cargo slot 2 held exactly one amethyst shard, and player inventory/cursor were empty. Report `99efe217fa02d1ee9187b0af2a0856bc8bccbf22dd47c19fc8c83a64edabf352`.
- On the separate saves-enabled ordinary Pickup run, chest removal and backing save both accepted. Container 1's click response reported one chest on the cursor. On reopening as container 2 the chest attachment slot and cursor were both empty, the saddle remained, mount chest flag was cleared, and the inventory contained precisely one chest (slot 45 in the menu, slot 0 in authoritative player data). A read-only decode of the synthetic player's saved NBT independently found one chest in slot 0, and no cursor tag. The mod deliberately reopens after the attachment transaction; `ManagedScreen::on_closed` settles the old cursor through the pinned engine's `native_menu::settle_cursor`. This run still records **44 pass, 1 fail, 9 not run**, because it wrongly expected the old cursor after reopening; report `981e4d736ab400f3ea4f2f7f7abfde2f060d4b26acc55e66dfd8bc20cecbf081`. This is an observed conservation result despite the assertion failure, not an all-green fixture, claim of identical upstream reopen UX, or restart proof.

Next: uninstrumented stock checks with durable synthetic saves, separate ordinary Pickup and QuickMove, exact single-stack custody across reopen, no loose item and a clean restart/player reload. Full/occupied inventory and residual cursor behavior are separate controls. The original red receipts remain unchanged.

## Uninstrumented stock transfer (first boot only)

Both cases use the unmodified d2bd3464 Windows preview host `4c5e24a2593e342ecac61c5ba0cb8566a4eb11a6a6374a130258c8c07aed54aa` and mod `970cb6176496cf12557b45c7ca9898d5543b82a362bc805b8a62ca4c59874b8f`. Only the synthetic test command/config changes; no observer code, user world, or upstream artwork is involved. In each case: empty authority inventory and cursor before click, real mounted Cindervane, exact owner/saddle/chest state, one chest and no loose item after click, reopened slot 1 empty and saddle still present, no render failure, normal save/stop.

| Actual stock case | First result | Report SHA-256 |
| --- | --- | --- |
| Ordinary Pickup | 57/57 and clean stop. Click returned one chest on the old cursor; reopened container 2 settled it into player slot 0 exactly once. | `4fc552f87a5259450ecdca98886ba66b1e7e67c4175511066ba929d521bce061` |
| QuickMove | 54 pass through click/reopen/disconnect and normal save/stop; chest went directly to player slot 8, cursor empty. Restart itself failed the disposable config guard, 12 reload steps not run. | `9f25d8bfbe8173c74c05e64dfc4b4142f09be993a05e772f5e4cd9b646ee1f82` |

Decoded stopped synthetic player files independently contain exactly the one matching chest at the expected slot and no cursor tag in both cases. Preserve the earlier path/port refusals and the first stock Pickup assertion miss (it read the screenshot directive instead of the preceding screen snapshot and never sent the click). The corrected Pickup/QuickMove one-boot fixtures guard the cursor before the screenshot and independently check the authoritative mount/player/cursor after reopening. QuickMove's retained report captures a later `restart` action; the tracked single-boot fixture stops at that boundary to avoid conflating an isolation fixture failure with verified first-boot behavior.

The restart guard rejects the already normalized config at the second boot before the engine starts. A fresh isolated restart needs a separately supported idempotent guard or isolated reload from the stopped synthetic world; neither has been exercised here. Exact evidence is historical once the current main engine pin changes and does not imply full port, no-space/rejected transfer, stock restart, identical Java upstream UX, or licensed-art parity.

## Separate exact QuickMove restart-only witness

The first-boot QuickMove report remains red at its original in-process restart guard. A different, restart-only run copied the complete stopped synthetic world into a fresh guarded X workspace, independently checked all 31 file digests (manifest SHA-256 `4b7d81e14653ee84df629ef35187bbea5688946c8789c6da9b20225075933f32`), and left the source unchanged. The original approved config, guard, stock host, stock mod and package pins were retained. The isolated copy launcher was not part of the mod: its first pipe-forwarding setup did not reach a client join, was stopped as an owned process, and remained separate. The corrected launcher relayed the existing guard's stdio and contained descendants in a kill-on-close job. Its dry run checked exact copying plus rejection of any preexisting destination. No synthetic world or wrapper binary is published.

On the unmodified frozen d2bd3464 Windows artifact (Pumpkin a2c0b0ae), the corrected restart-only probe **passed 16/16** after a real Java login. Inventory held exactly one chest in hotbar slot 8; the original tagged Cindervane was present with saddle retained (saddle byte 1), chest detached (chest byte 0), and no loose item within the arena. Applied resource pack, clean render check, disconnect and normal second stop completed. No chest/saddle was created or transferred by the reload fixture. Report SHA-256 `83ae874a6177b6d6539162cff4f84939db9d6f2748ec1cb7a1e2cab34b8b287`; console SHA-256 `474c977b30f44b9887a2cee3ce3d87587c8700ae15d6b943b085fdfd352f125f`.

Reproduce from the tracked QuickMove first-boot fixture with ordinary synthetic player saves enabled. Stop cleanly, stage a manifest-verified copy of its generated world under another already isolated run, then start **without** running any spawn, tame, saddle, chest or transfer directives. Join the same synthetic offline player; verify authoritative full inventory, original mount identity and state, no nearby item, and stop. Scope: QuickMove normal save/reload on this frozen host; not a full-inventory rejection, crash-point durability, or runtime proof of the later #3783 main sync with engine 37cfa7e9. That sync changes only the owned static-block registration call plus inherited main inputs, and leaves these cargo scenario and module sources unchanged.

## Exact normal package, full-player rejection and one-free-slot control

At [29c7a266 Windows preview](https://github.com/devmogged/moddedMC-rust/actions/runs/50465257803/artifacts/17301159533) (archive SHA-256 `192dc1609b43b7a95904c4dc8dc162307560ac80fe3091bc141551acf1266a1e`, Pumpkin 37cfa7e9), the real Java 26.3 client passed **111/111**. With every normal player storage cell full (2,304 stone, no chest), the attempted chest QuickMove left attachment, screen, cursor and inventory unchanged. Freeing exactly one stack slot allowed one chest into that slot, left exactly 2,240 stone, cleared the mount chest flag, retained the saddle and spawned no item in the arena. Clean render check and stop. Receipt `bdfe46924b3300acde367eb41f4c791a7d2c9b5b2ac2a61cad603c9b7f2a18a3`. The initial run observed all 2,304 stone but stopped before the click because its log oracle expected “matching items” rather than the exact “matching item(s)” output; retained separately (`17324522f341a74d9bdae0497bd9374b0351d493f87b7b2463867cbd93c362fb`). Only the count-message assertions changed. This is current-to-that-draft QuickMove acceptance, not a result on newer main, original asset parity, or a crash/reload check.
