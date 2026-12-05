# Create: Ultimate Factory 2.2.4

Native recipe port of the pinned Fabric 26.2 release, Modrinth version
`pNPvDSxA`, `create_ultimate_factory-2.2.4-fabric-26.2.jar`. Its SHA-512 is
`393af438b47af480a4e586a06a2d1fb209946a9c95716c79a2f106ee36b44de2f81138f036ec5a6ec1256a63e84e919d5e27cc9e88d433585f736edb7ea80a5a`.

The 37 processing recipes and two coral item tags retain the released IDs,
ingredients, result counts, chances, durations and heat requirements. The
separate Fabric fluid ingredients are combined with the item ingredients;
fluid amounts are converted exactly from 81,000 droplets per bucket to
1,000 mB per bucket. Create supplies the processing machinery. No original
code or assets are distributed.

The archive's generated event/mixin scaffolding has no registered gameplay
listeners in this release; the initializer schedules only queued work and
the client initializer is empty. The recipe files are the gameplay payload.

Four recipes target optional Aeronautics, The Factory Must Grow and Wither
Skeleton Tweaks content. The original Fabric load-condition metadata is
preserved. These dependencies are not present in the native BUJA pack;
Create's registered-output/input checks keep their compatibility recipes
unavailable, leaving the three normal fallback recipes. Exact Fabric
mod-presence condition evaluation with those optional dependencies installed
is not established by this port.

The brown and red mushroom block crushing inputs also occur in Recycle
Everything. The native Create recipe service selects the first registered
matching recipe in resource ID order; the standalone scenarios exercise the
Ultimate Factory recipes independently. The combined-pack diagnostic
`tests/scenarios/create-ultimate-factory-recycle-overlap.txt` verifies that
Recycle's fixed two-mushroom output wins for both colors and persists on
restart. This is native behavior, not a Java parity claim: the pinned
originals target Forge 1.20.1 and Fabric 26.2 respectively and cannot be
loaded together on a single reference server.

Pack as `create-ultimate-factory.mmc` with dependency `create`. See #1210
for validation and evidence.

`tests/client/create-ultimate-factory-processing.txt` checks real client
insertion, processing and collection for all five machine types. Its strict
Create motor/display and render diagnostics require the shared rendering fix
#1173. The core Create crushing wheel placeholder (#1394) and invisible basin
contents (#1405) remain separately tracked presentation defects; this recipe
add-on does not define its own machine models or renderers.
