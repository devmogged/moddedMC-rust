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

Four recipes target optional Aeronautics, The Factory Must Grow and Wither
Skeleton Tweaks content. The original Fabric load-condition metadata is
preserved. These dependencies are not present in the native BUJA pack;
Create's registered-output/input checks keep their compatibility recipes
unavailable, leaving the three normal fallback recipes. Exact Fabric
mod-presence condition evaluation with those optional dependencies installed
is not established by this port.

Pack as `create-ultimate-factory.mmc` with dependency `create`. See #1210
for validation and evidence.
