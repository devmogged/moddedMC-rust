"""Import Steam 'n' Rails compatibility tracks from the pinned 1.7.3 release."""
import argparse
import hashlib
import json
from pathlib import Path
from zipfile import ZipFile

SHA512 = "c46bd5e48e64914433157e8cb92f5679d3407fc6e3e3b40a1a41b043efa6f32a2eb9c486313358e92f9e4cf169710ab161bbfa86a2763afcadff3b6e92021175"
PREFIX = "railways:block/track/compat/"
TRACK_STATES = "assets/railways/blockstates/"
ASSEMBLY = "data/railways/recipes/sequenced_assembly/"
DROPS = "data/railways/loot_tables/blocks/"
GAUGES = {"narrow": "Narrow", "wide": "Wide"}


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")


def read_json(jar, entry):
    return json.loads(jar.read(entry).decode("utf-8-sig"))


def result_stack(stack):
    stack = dict(stack)
    if "item" in stack:
        stack["id"] = stack.pop("item")
    return stack


def convert_recipe(recipe):
    # The Create port resolves only registered ingredients. Preserve the
    # upstream item IDs and never substitute for absent compatibility mods.
    for config_key in ("conditions", "fabric:load_conditions"):
        recipe.pop(config_key, None)
    recipe["transitional_item"] = result_stack(recipe.pop("transitionalItem"))
    recipe["results"] = [result_stack(stack) for stack in recipe["results"]]
    for stage in recipe["sequence"]:
        stage["results"] = [result_stack(stack) for stack in stage["results"]]
    return recipe


def tracks(jar):
    language = read_json(jar, "assets/railways/lang/en_us.json")
    for entry in sorted(jar.namelist()):
        if not entry.startswith(TRACK_STATES + "track_") or not entry.endswith(".json"):
            continue
        state = read_json(jar, entry)
        model = next((variant.get("model", "") for variant in state.get("variants", {}).values()
                      if isinstance(variant, dict) and variant.get("model", "").startswith(PREFIX)), None)
        if model is None:
            continue
        item = Path(entry).stem
        intermediate = item.replace("track_", "track_incomplete_", 1)
        assert "assets/railways/models/item/" + item + ".json" in jar.namelist(), item
        assert "assets/railways/models/item/" + intermediate + ".json" in jar.namelist(), intermediate
        gauge = GAUGES.get(item.rsplit("_", 1)[-1], "Standard")
        yield item, intermediate, language["block.railways." + item], language["item.railways." + intermediate], model.rsplit("/", 1)[0] + "/", gauge


def generate(jar, output, standard):
    rows = list(tracks(jar))
    assert len(rows) == 285, f"expected 285 compatibility track variants, found {len(rows)}"
    rows = [row for row in rows if (row[-1] == "Standard") == standard]
    assert len(rows) == (95 if standard else 190)
    resources = output / "resources"
    source = "compat_track_definitions.rs" if standard else "compat_gauge_definitions.rs"
    tag_prefix = "compat" if standard else "compat_gauged"
    out = output / "src" / source
    out.parent.mkdir(parents=True, exist_ok=True)
    lines = ["// Generated from the pinned Steam 'n' Rails JAR by generate-compat-tracks.py.",
             "use super::CompatTrack;", "",
             "pub(super) const TRACKS: &[CompatTrack] = &["]
    ids = set()
    for item, intermediate, name, intermediate_name, model, _ in rows:
        ids.add("railways:" + item)
        lines += ["    CompatTrack {"]
        for field, value in (("id", "railways:" + item), ("intermediate", "railways:" + intermediate),
                             ("name", name), ("intermediate_name", intermediate_name), ("model_prefix", model)):
            lines.append(f"        {field}: {json.dumps(value, ensure_ascii=False)},")
        lines.append("    },")
        write_json(resources / "data/railways/recipe/sequenced_assembly" / (item + ".json"),
                   convert_recipe(read_json(jar, ASSEMBLY + item + ".json")))
        write_json(resources / "data/railways/loot_table/blocks" / (item + ".json"),
                   read_json(jar, DROPS + item + ".json"))
    out.write_text("\n".join(lines + ["];",""]), encoding="utf-8")
    for kind, name in (("block", "tracks"), ("block", "girdable_tracks")):
        source = read_json(jar, f"data/create/tags/{kind}s/{name}.json")
        entries = []
        for value in source["values"]:
            item_id = value if isinstance(value, str) else value["id"]
            if item_id in ids:
                entries.append(item_id)
        write_json(resources / f"data/railways/tags/{kind}/{tag_prefix}_{name}.json",
                   {"replace": False, "values": sorted(set(entries))})
    print(f"Imported {len(rows)} track variants and {len(rows)} assembly intermediates")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--gauge", choices=("standard", "extra"), default="standard")
    arguments = parser.parse_args()
    with arguments.jar.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha512").hexdigest()
    if digest != SHA512:
        parser.error("expected the Steam 'n' Rails 1.7.3 Forge 1.20.1 release (7Uk6lWkU)")
    with ZipFile(arguments.jar) as archive:
        generate(archive, arguments.output, arguments.gauge == "standard")
