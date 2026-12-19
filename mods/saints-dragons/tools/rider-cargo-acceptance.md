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
