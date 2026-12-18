"""Lower legacy item/tag ingredient alternatives to native, live tag unions."""

import hashlib
import json

from port_recipe_probe import alternatives

FIELDS = {
    "minecraft:crafting_shapeless": "ingredients",
    "minecraft:crafting_shaped": "key",
}


def lower(path, value):
    """Return a generated crafting recipe and its private tags, without editing release data."""
    field = FIELDS.get(value["type"])
    if field is None:
        return value, {}
    namespace = path.split("/", 1)[0]
    tags = {}

    def ingredient(source):
        if not isinstance(source, list):
            return source
        choices = sorted(set(alternatives(source).split(",")))
        if not any(choice.startswith("#") for choice in choices):
            return source
        # A single distinct tag needs no synthetic declaration.
        if len(choices) == 1:
            return choices[0]
        # Include the recipe path for unambiguous ownership in multi-mod trials.
        digest = hashlib.sha256("\0".join([path, *choices]).encode()).hexdigest()
        key = f"moddedmc/recipe_union/{digest}"
        members = [dict(id=choice, required=False) if choice.startswith("#") else choice for choice in choices]
        tags[f"{namespace}/tags/item/{key}.json"] = (json.dumps(dict(values=members), indent=2) + "\n").encode()
        # Do not expand a tag to today's members: future pack additions must still work.
        return f"#{namespace}:{key}"

    source = value[field]
    target = ({k: ingredient(v) for k, v in source.items()} if field == "key"
              else [ingredient(v) for v in source])
    return (dict(value, **{field: target}) if target != source else value), tags
