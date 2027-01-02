"""Static item-model selection, with no assumptions about animated use or lighting."""

import re

HAND_CONTEXTS = (
    "firstperson_lefthand", "firstperson_righthand",
    "thirdperson_lefthand", "thirdperson_righthand",
)


def hand_or_sprite(namespace, held, sprite):
    """Build the vanilla display-context selector; all non-hand contexts use the sprite."""
    if not re.fullmatch(r"[a-z0-9_.-]+", namespace):
        raise ValueError("invalid model namespace")
    if held == sprite or not all(re.fullmatch(r"[a-z0-9_]+", x) for x in (held, sprite)):
        raise ValueError("expected two distinct simple model names")

    def model(name):
        return {"type": "minecraft:model", "model": f"{namespace}:item/{name}"}

    return {"model": {
        "type": "minecraft:select", "property": "minecraft:display_context",
        "cases": [{"when": list(HAND_CONTEXTS), "model": model(held)}],
        "fallback": model(sprite),
    }}
