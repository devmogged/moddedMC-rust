# Testing the four Moose coats without an upstream JAR

When you have permission to use the matching assets, run the narrow importer on a supplied Alex’s Mobs **1.22.9** source directory:

```sh
python scripts/stage-alexs-mobs-assets.py --rig-only moose --source /path/to/source --out moose-coats.zip
```

This path checks the exact [model](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/client/model/ModelMoose.java), [renderer and snow layer](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/client/render/RenderMoose.java) and four named image blobs before replacing any output. It writes one source-derived model descriptor plus the normal, antlered, snowy and snowy-antlered textures. Plain or antlered is the base; snow is a separate cutout layer. No audio, other species or JAR is read. Supply the result to the ordinary packer using `-AssetPack`. Preserve the applicable asset notices with the package; this staging option does not grant permission or change the native mod’s license.

A private Linux run used exactly one packaged Alex’s Mobs mod and no external overlay. The compiled mod summoned a registered Moose. A joining bot fetched the actual offered ZIP. The pack and served ZIP each had all four source-exact PNGs plus the same 12-joint, 13-box descriptor with shadow radius 0.8. The package’s root notice also matched the served notice byte-for-byte. Private package SHA-256: `c03300c27e6a7822abcf04998b3a7d1e2cd060a9a038ed68255bb5de0a9019bb`; offered ZIP SHA-1: `769e6b467f52df7a8e85aa939e8fc44ed3e673b0`.

The 1.22.9 snow layer requests cutout rendering rather than blended transparency. New Moose descriptors explicitly select `overlay_mode: cutout`; older model descriptors keep their blended overlays. In a second private run the freshly packaged and served descriptor both selected cutout, with the same four original PNGs and unmodified credit (package SHA-256 `c629c7c5ab42a514b12eb612278b613c4f7c92841f06b74ccf741f7a898ed0a5`; offered ZIP SHA-1 `b17b22087a87fcf18f1ea65e4c2b62f441b2ab51`). The graphical scenario checks the actual submitted cutout passes and rejects any blended snow pass.

That is delivery evidence, not proof of on-screen selection, young geometry or animated parity. The [real-client scenario](../../../tests/client/alexs-mobs-moose-coat.txt) separately checks the adult coat, applying snow, reconnecting and removing snow with a shovel.

The verified model source also lengthens each of the four calf limbs locally by 1.45 on Y and enlarges the head (and its children) by 1.35 on all axes. Only a matching model hash opts into these five bone scales. Companion starts from the baked pose for every submission; calf scales do not carry over to an adult or accumulate on a second layer, and unprofiled rigs are unchanged. The [calf/adult fixture](../../../tests/client/alexs-mobs-moose-calf-proportions.txt) checks reported joint scales on two actual Moose; it still needs a graphical client. The original whole-calf shrink and translation are not implemented by this change. The entity’s attributes, hitbox and network messages do not change.

A separate offline native server served the five expected bone transforms and the four original images to a joining bot from one private `.mmc` (SHA-256 `a3abd3166b397b1a6f158147e1050d05e3939685d34577349ace5b3c4058f20d`; served ZIP SHA-1 `4489f1989ee5fb4801e62cc1bea66b8f3bb70b99`). This verifies packaging and download, not rendered proportions.
