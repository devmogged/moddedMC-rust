"""Trace trusted display rigs and exercise the companion's animated renderer."""

import json
from collections import defaultdict

from port_jar import decode
from port_model_report import valid_id


def descriptors(names):
    """Group item and per-state block descriptors by the original registration."""
    owners = defaultdict(list)
    for name in sorted(names):
        parts = name.split("/", 4)
        if (len(parts) != 5 or parts[0] != "assets" or parts[2:4] != ["moddedmc", "rigs"]
                or not parts[4].endswith(".json")):
            continue
        path = parts[4][:-5]
        model = f"{parts[1]}:{path}"
        if not valid_id(model):
            raise ValueError(f"invalid rig descriptor {name}")
        if path.startswith("moddedmc/display/"):
            block, _, state = path.removeprefix("moddedmc/display/").rpartition("/")
            if not block or not state.isdecimal():
                raise ValueError(f"invalid block rig descriptor {name}")
            path = block
        owners[f"{parts[1]}:{path}"].append((model, name))
    return owners


def check(name, read, visit, served, files, client):
    raw = read(name, definition=True)
    if served and read(name) != raw:
        raise ValueError(f"server substituted rig in {name}")
    rig = decode(raw, name)[0]
    # An empty clip ID is legal when the animation map contains that exact key.
    if not isinstance(rig, dict) or not isinstance(rig.get("clip"), str):
        raise ValueError(f"missing default clip in {name}")

    def resource(field, directory, legacy, suffix):
        key = rig.get(field)
        if not valid_id(key):
            raise ValueError(f"invalid {field} in {name}")
        ns, path = key.split(":")
        target = f"assets/{ns}/geckolib/{directory}/{path}{suffix}"
        data = read(target, optional=not served)
        if data is None:
            # Pre-5 GeckoLib stored the same resources outside the geckolib directory.
            old = f"assets/{ns}/{legacy}/{path}{suffix}"
            data = read(old, stage=False)
            files[target] = data
        document = decode(data, target)[0]
        if not isinstance(document, dict):
            raise ValueError(f"invalid rig resource {target}")
        return document

    for field in ("geometry", "preview_geometry"):
        if field == "preview_geometry" and field not in rig:
            continue
        geometry = resource(field, "models", "geo", ".geo.json").get("minecraft:geometry")
        if (not isinstance(geometry, list) or len(geometry) != 1 or not isinstance(geometry[0], dict)
                or not isinstance(geometry[0].get("bones"), list) or not geometry[0]["bones"]):
            raise ValueError(f"expected one model with bones for {field} in {name}")
    clips = resource("animations", "animations", "animations", ".animation.json").get("animations")
    if not isinstance(clips, dict) or not isinstance(clips.get(rig["clip"]), dict):
        raise ValueError(f"missing default clip {rig['clip']!r} in {name}")
    textures = rig.get("textures", {})
    if not isinstance(textures, dict):
        raise ValueError(f"invalid rig textures in {name}")
    equipment = rig.get("equipment_layers", [])
    if not isinstance(equipment, list):
        raise ValueError(f"invalid rig equipment in {name}")
    # The Companion treats unqualified equipment IDs as vanilla assets; the
    # base texture and variant map retain their existing qualified-ID contract.
    layers = [f"minecraft:{entry}" if isinstance(entry, str) and ":" not in entry else entry
              for entry in equipment]
    for texture in [rig.get("texture"), *textures.values(), *layers]:
        if not valid_id(texture):
            raise ValueError(f"invalid rig texture in {name}")
        ns, path = texture.split(":")
        if not path.startswith("textures/") or not path.endswith(".png"):
            raise ValueError(f"invalid rig texture {texture}")
        image = f"assets/{ns}/{path}"
        if ns == "minecraft":
            if client and image not in client.names:
                raise ValueError(f"missing stock texture {image}")
        else:
            visit(image, name)


def clients(root, models):
    """Check every default rig frame in groups small enough for visual inspection."""
    models = sorted(set(models))
    if not all(map(valid_id, models)):
        raise ValueError("invalid rig model")
    cases = {}
    for start in range(0, len(models), 32):
        batch = models[start:start + 32]
        path = root / f"client-rigs-{len(cases) + 1}.txt"
        lines = ["# Set MODDEDMC_TESTKIT_RIGS=1 and check the captured default poses.",
                 "seed 12345", "area -10 148 -13 10 158 5", "properties gamemode=creative",
                 "gamerules deterministic", "start", "cmd time set noon",
                 "cmd fill -10 149 -13 10 149 5 minecraft:smooth_stone",
                 "cmd fill -10 150 -13 10 158 5 minecraft:air", "client join",
                 'client wait_resource_pack {"required":true,"timeout_ms":60000}',
                 'client camera {"pos":[0.5,150,-10.5],"yaw":0,"pitch":0}']
        for i in range(0, len(batch), 4):
            checks = []
            for j, model in enumerate(batch[i:i + 4]):
                x = 4 * j - 6
                lines.append(f'cmd summon minecraft:item_display {x + 0.5} 151.5 0.5 '
                             '{Tags:["rig_sample"],transformation:{scale:[0.25f,0.25f,0.25f],'
                             'translation:[0f,0f,0f],left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f]},'
                             'item:{id:"minecraft:paper",count:1,components:{"minecraft:item_model":"' + model + '"}}}')
                checks.append("client assert_item_displays " + json.dumps(
                    dict(pos=[x, 151, 0], model=model, count=1, rig=True)))
            lines += ['client-step 10 wait_ticks {"ticks":10}', *checks,
                      "client screenshot " + json.dumps(dict(name=f"rigs-{start+i+1}", hide_hud=True)),
                      "cmd kill @e[type=minecraft:item_display,tag=rig_sample]"]
        lines += ["client assert_no_render_errors", "stop"]
        with path.open("x", encoding="utf-8") as output:
            output.write("\n".join(lines) + "\n")
        cases[path.name] = batch
    return cases
