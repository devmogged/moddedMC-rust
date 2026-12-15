"""Observe the public appearance of installed native signs in an isolated world."""

import json
import struct

from port_jar import decode
from port_model_report import valid_id
from port_screen_art import texture

PREFIX = "moddedmc: sign appearance "


def placements(keys):
    if len(keys) > 512 or not all(map(valid_id, keys)):
        raise ValueError("select up to 512 registered signs per trial")
    return {key: [1 + 2 * (i % 7), 146 + 2 * (i // 49), 1 + 2 * (i // 7 % 7)]
            for i, key in enumerate(sorted(keys))}


def scenario(positions):
    if not positions:
        return ""
    # Every cell has all six supports, including the sides of wall hanging signs.
    top = max(pos[1] for pos in positions.values()) + 1
    commands = ["cmd forceload add 0 0", "await-cmd 30 ^Test passed$ && execute if loaded 0 146 0",
                f"cmd fill 0 145 0 15 {top} 15 minecraft:stone"]
    commands += [f"cmd setblock {x} {y} {z} {name}" for name, (x, y, z) in positions.items()]
    commands += ["cmd data modify storage moddedmc:art placed set value 1",
                 "await-cmd 15 ^Test passed$ && execute if data storage moddedmc:art placed",
                 "wait 1"]
    return "\n".join(commands) + "\n"


def observe(log, positions):
    seen = {}
    with log.open(encoding="utf-8-sig", errors="replace") as lines:
        for line in lines:
            if PREFIX not in line:
                continue
            doc = decode(line.partition(PREFIX)[2].strip().encode(), log)[0]
            if not isinstance(doc, dict) or not valid_id(doc.get("id")):
                raise ValueError("invalid sign observation")
            key = doc["id"]
            if key not in positions or doc.get("pos") != positions[key]:
                continue
            if seen.setdefault(key, doc) != doc:
                raise ValueError(f"conflicting sign observations at {key}")
    return seen


def legacy_sources(catalog):
    woods = catalog.get("legacy_signs", [])
    if not isinstance(woods, list) or len(woods) > 64 or not all(isinstance(w, str) for w in woods):
        raise ValueError("invalid legacy sign list")
    sources = {}
    for wood in woods:
        standing = f"textures/entity/signs/{wood}.png"
        sources[f"textures/block/sign/standing/{wood}.png"] = standing
        sources[f"textures/gui/signs/{wood}.png"] = standing
        sources[f"textures/block/sign/hanging/{wood}.png"] = f"textures/entity/signs/hanging/{wood}.png"
    return sources


def images(key, kind, appearances, read, served):
    row = appearances.get(key)
    if not row:
        raise ValueError("no sign appearance observed after placement")
    sprite, editor, brightness = (row.get(k) for k in ("sprite", "editor", "text_brightness"))
    if (not valid_id(sprite) or not valid_id(editor) or type(brightness) not in {int, float}
            or not 0 <= brightness <= 1):
        raise ValueError(f"invalid sign appearance for {key}")
    ns, path = sprite.split(":")
    result = []
    editor_size = (16, 16) if kind == "hanging_sign" else (24, 26)
    for (owner, target), size in [((ns, f"textures/{path}.png"), (32, 32)), (editor.split(":"), editor_size)]:
        name = texture(owner, target)
        if not served:
            descriptor = f"assets/{owner}/moddedmc/local_client_assets.json"
            raw = read(descriptor, optional=True, definition=True)
            if raw is not None:
                catalog = decode(raw, descriptor)[0]
                aliases = catalog.get("texture_aliases", {}) if isinstance(catalog, dict) else None
                if not isinstance(aliases, dict):
                    raise ValueError(f"invalid texture aliases in {descriptor}")
                legacy = legacy_sources(catalog)
                if target in legacy:
                    name, size = texture(owner, legacy[target]), (64, 32)
                else:
                    name = texture(owner, aliases.get(target, target))
        # 26.3 maps the standing editor and block to different regions. A 2:1
        # entity sheet at the right path renders without chains or a centred post.
        data = read(name, stage=False)
        if len(data) < 24 or data[12:16] != b"IHDR":
            raise ValueError(f"invalid sign PNG {name}")
        width, height = struct.unpack_from(">II", data, 16)
        scale = width // size[0]
        if not scale or (width, height) != (size[0] * scale, size[1] * scale) or (size == (64, 32) and scale > 8):
            raise ValueError(f"wrong sign layout {width}x{height} for {name}, expected {size[0]}x{size[1]} or a multiple")
        result.append(name)
    return result


def clients(root, kinds, verified):
    """Sample one placeable item per namespace and editor type, up to eight per scene."""
    samples = {}
    for key in sorted(verified):
        if not valid_id(key) or kinds[key] not in {"sign", "hanging_sign"}:
            raise ValueError("invalid sign sample")
        samples.setdefault((key.split(":")[0], kinds[key]), key)
    selected = list(samples.values())
    cases = {}
    for start in range(0, len(selected), 8):
        keys = selected[start:start + 8]
        path = root / f"client-signs-{len(cases) + 1}.txt"
        lines = ["# Inspect editor and world captures before accepting the appearance.",
                 "seed 12345", "area -10 145 -12 10 160 8", "properties gamemode=survival",
                 "gamerules deterministic", "start", "cmd time set noon",
                 "cmd fill -10 150 -12 10 158 8 minecraft:air",
                 "cmd fill -10 149 -12 10 149 8 minecraft:smooth_stone",
                 "client join", 'client wait_resource_pack {"required":true,"timeout_ms":60000}']
        for i, key in enumerate(keys):
            x = 1 - len(keys) + 2 * i
            hanging = kinds[key] == "hanging_sign"
            editor = ("HangingSign" if hanging else "Sign") + "EditScreen"
            y, aim = (152, 153.01) if hanging else (150, 149.9)
            label = f"Sample {i + 1}"
            lines.append(f"# {label} uses {key}")
            if hanging:
                lines.append(f"cmd setblock {x} 153 0 minecraft:smooth_stone")
            lines += [f"cmd item replace entity TestClient hotbar.0 with {key}",
                      'client camera ' + json.dumps(dict(pos=[x + 0.5, 150, -2.5], yaw=0, pitch=0)),
                      'client wait_chunks {"timeout_ms":60000}',
                      'client look_at ' + json.dumps(dict(pos=[x + 0.5, aim, 0.5])),
                      'client-step 10 use {"ticks":1}',
                      'client read_screen ' + json.dumps(dict(
                          expected_class="net.minecraft.client.gui.screens.inventory." + editor)),
                      'client type_text ' + json.dumps(dict(text=label)),
                      'client screenshot ' + json.dumps(dict(name=f"editor-{i + 1}")),
                      "client close_screen", 'client-step 8 wait_ticks {"ticks":8}',
                      f"cmd execute if block {x} {y} 0 {key}", "expect ^Test passed",
                      f"cmd data get block {x} {y} 0 front_text.messages[0]", f"expect {label}"]
        lines += ['client camera {"pos":[0.5,150,-9.5],"yaw":0,"pitch":1}',
                  'client wait_chunks {"timeout_ms":60000}', 'client-step 12 wait_ticks {"ticks":12}',
                  'client screenshot {"name":"placed-signs","hide_hud":true}',
                  'client assert_no_render_errors', "stop"]
        path.write_text("\n".join(lines) + "\n", encoding="utf-8")
        cases[path.name] = keys
    return cases
