"""Audited release inputs for checking existing recipes, never for replacing their finishers."""

from port_crafting import item
from port_jar import CONDITIONS

# These wrappers delegate grid matching to a vanilla recipe. Empty containers are
# valid samples. Double chests need extra components and do not have that property.
SHAPED = {
    "sophisticatedcore:upgrade_next_tier",
    "sophisticatedbackpacks:basic_backpack",
    "sophisticatedbackpacks:backpack_upgrade",
    "sophisticatedbackpacks:sleeping_upgrade",
    "sophisticatedstorage:storage_tier_upgrade",
    "sophisticatedstorage:shulker_box_from_chest",
}
SHAPELESS = {"sophisticatedstorage:storage_tier_upgrade_shapeless"}
SMITHING = {"sophisticatedbackpacks:smithing_backpack_upgrade"}
RECOLOR = "refinedstorage:recoloring"
STORAGE = "refinedstorage:storage_container_upgrade"
WRAPPED = SHAPED | SHAPELESS | SMITHING | {RECOLOR, STORAGE}
DYES = {"white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray",
        "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black"}


def sample(value):
    """Return the input layout and base output for the release serializer."""
    kind = value["type"]
    fields = value.keys() - CONDITIONS - {"type", "result"}
    if kind in SHAPED and fields == {"key", "pattern"}:
        return dict(value, type="minecraft:crafting_shaped")
    if kind in SHAPELESS and fields == {"ingredients"}:
        return dict(value, type="minecraft:crafting_shapeless")
    if kind in SMITHING and fields == {"template", "base", "addition"}:
        return dict(value, type="minecraft:smithing_transform")
    if kind == RECOLOR and fields == {"color", "ingredient"}:
        color = value["color"]
        if not isinstance(color, str) or color not in DYES:
            raise ValueError("invalid recoloring dye")
        # Use the actual dye so an empty or incomplete live dye tag cannot hide a gap.
        inputs = [value["ingredient"], f"minecraft:{color}_dye"]
    elif kind == STORAGE and fields == {"sources", "part"}:
        sources = value["sources"]
        if not isinstance(sources, list) or not 1 <= len(sources) <= 256:
            raise ValueError("expected 1 to 256 storage sources")
        inputs = [[item(source) for source in sources], item(value["part"])]
    else:
        raise ValueError(f"review fields of {kind!r}")
    return dict(type="minecraft:crafting_shapeless", ingredients=inputs,
                result={"id": item(value.get("result"))})
