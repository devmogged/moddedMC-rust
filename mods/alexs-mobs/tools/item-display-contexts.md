# Which item views still need a renderer?

The [1.22.9 item renderer](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/client/render/AMItemstackRenderer.java#L155-L322) handles twelve item or block-item IDs directly. This is the scope of that one renderer, **not** an inventory of every visual difference in the mod.

| Item or group | What the original does | Scope of this change |
| --- | --- | --- |
| Falconry Glove | Uses its held model for both hands in first and third person; otherwise uses the inventory sprite. Ground and inventory lighting differ. | Selects the two original model references by display context. This does not reproduce or test special lighting, apparent scale, foil or hand transforms. |
| Skelewag Sword | Also selects a held model or sprite, but the authored root has a separate blocking predicate. | Unchanged. A plain context selector would drop the blocking model. |
| Vine Lasso; Stink Ray | The lasso changes position and rotates while in use. The ray distinguishes empty and usable stacks in each display context. | Unchanged; keep the gameplay-state branches. |
| Shield of the Deep; Mysterious Worm | The shield renders custom geometry and foil. The worm animates the item model. | Unchanged. |
| Transmutation Table; Shattered Dimensional Carver | Layered translucent/emissive passes on the table; moving fragments and hand offsets on the carver. | Unchanged. |
| End Pirate Anchor, Anchor Winch, Ship Wheel | Dedicated block-item geometry and placement transforms; the anchor and winch animate. | Unchanged. |
| Creative Tab Icon | Displays a changing entity preview and accepts supplied display settings. | Unchanged. |

Use the optional `-ReviewedItemContexts` switch on `scripts/pack-alexs-mobs.ps1` only with an already supplied, matching release/source pair. It verifies the opened archive and original renderer, then checks the three glove model receipts and follows their concrete non-vanilla parent and texture dependencies before writing a descriptor. No installer or hosting change is needed. The model references point at the already-staged assets; there is no public copy of the author's art here.

The isolated server test used stock stick/feather references as stand-ins to make the two choices unambiguous. A Survival client fetched the offered ZIP and received a real Falconry Glove. Without the selector its client pack offered the leather item model. With the synthetic selector the host offered the held model in four contexts and the inventory model otherwise; both model files arrived byte-for-byte. This proves delivery of the selector and its two dependencies, not that a graphical Minecraft client displayed the original glove correctly. Issue #2709 remains open.
