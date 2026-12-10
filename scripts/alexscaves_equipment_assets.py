"""Map the pinned Alex's Caves armor layers into Java equipment assets."""

import json

ROOT = "assets/alexscaves"
LAYERS = {
    "primordial": ("primordial_armor_0", "primordial_armor_1"),
    "hazmat_suit": ("hazmat_suit_0", "hazmat_suit_1"),
    "diving_suit": ("diving_suit_0", "diving_suit_1"),
    "darkness": ("darkness_armor",),
    "gingerbread": ("gingerbread_armor_0", "gingerbread_armor_1"),
    "rainbounce": ("rainbounce_boots",),
}


def write_equipment(original, pack):
    for asset, textures in LAYERS.items():
        layers = {}
        for layer, texture in zip(("humanoid", "humanoid_leggings"), textures):
            layers[layer] = [{"texture": f"alexscaves:{asset}"}]
            pack.writestr(
                f"{ROOT}/textures/entity/equipment/{layer}/{asset}.png",
                original.read(f"{ROOT}/textures/armor/{texture}.png"),
            )
        pack.writestr(f"{ROOT}/equipment/{asset}.json", json.dumps({"layers": layers}))
