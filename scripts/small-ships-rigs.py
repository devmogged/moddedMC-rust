"""Convert locally authorized Java model builders to companion GeckoLib rigs.

Only the generated pack contains upstream geometry. The converter understands
the literal builder subset used by the seven Small Ships 2.0.2 hull/sail models.
"""
import json
import math
import re
import subprocess


RELEASE_COMMIT = "628cb82ee0273a902409b80054d02392529272b1"
RELEASE_PACKAGE = "common/src/main/java/com/talhanation/smallships"
NUMBER = r"-?(?:\d+(?:\.\d*)?|\.\d+)[fF]?"
PART = re.compile(
    r'PartDefinition\s+(\w+)\s*=\s*(\w+)\.addOrReplaceChild\("([^"]+)",'
    r'\s*CubeListBuilder\.create\(\)(.*?)\s*,\s*PartPose\.(offset(?:AndRotation)?)'
    r'\(([^()]*)\)\s*\)\s*;', re.S)
CALL = re.compile(r"\.(texOffs|mirror|addBox)\((.*?)\)(?=\s*(?:\.|$))", re.S)


def numbers(value, count):
    fields = [field.strip() for field in value.split(",")]
    if len(fields) != count or any(not re.fullmatch(NUMBER, field) for field in fields):
        raise ValueError(f"Unsupported numeric expression: {value}")
    return [float(field.rstrip("fF")) for field in fields]


def cubes(builder, pivot):
    uv, mirror = None, False
    cursor = 0
    result = []
    for call in CALL.finditer(builder):
        if builder[cursor:call.start()].strip():
            raise ValueError("Unsupported cube builder call")
        cursor = call.end()
        kind, args = call.groups()
        if kind == "texOffs":
            uv = numbers(args, 2)
        elif kind == "mirror":
            if args.strip() not in ("", "true", "false"):
                raise ValueError("Unsupported mirror expression")
            mirror = args.strip() != "false"
        else:
            args, deform = args.split(", new CubeDeformation(", 1) if ", new CubeDeformation(" in args else (None, None)
            if args is None or not deform.endswith(")"):
                raise ValueError("Unsupported cube deformation")
            inflate, = numbers(deform[:-1], 1)
            x, y, z, sx, sy, sz = numbers(args, 6)
            if uv is None or min(sx, sy, sz) < 0:
                raise ValueError("Invalid cube size or texture offset")
            # Java Y points downward. GeckoLib's baked coordinate conversion
            # negates X; this produces the release renderer's (-X,-Y,+Z).
            result.append({
                "origin": [pivot[0] + x, -pivot[1] - y - sy, pivot[2] + z],
                "size": [sx, sy, sz], "uv": uv[:], "mirror": mirror,
                **({"inflate": inflate} if inflate else {}),
            })
    if builder[cursor:].strip():
        raise ValueError("Unsupported cube builder suffix")
    return result


def parse_model(source, identifier):
    start = source.index("public static LayerDefinition createBodyLayer()")
    end = re.search(r"return LayerDefinition\.create\(\w+,\s*(\d+),\s*(\d+)\);", source[start:])
    if not end:
        raise ValueError("Missing texture dimensions")
    body = source[start:start + end.start()]
    roots = re.findall(r"PartDefinition\s+(\w+)\s*=\s*\w+\.getRoot\(\);", body)
    if len(roots) != 1:
        raise ValueError("Expected one model root")
    nodes = {roots[0]: (None, [0., 0., 0.])}
    bones = []
    # Unique names derive from Java variable identifiers, rather than display
    # names (which can repeat under different parent parts).
    for match in PART.finditer(body):
        var, parent, _, builder, pose, values = match.groups()
        if var in nodes or parent not in nodes:
            raise ValueError(f"Invalid part hierarchy: {var} -> {parent}")
        local = numbers(values, 3 if pose == "offset" else 6)
        parent_name, parent_pivot = nodes[parent]
        pivot = [a + b for a, b in zip(parent_pivot, local[:3])]
        node = {
            "name": var, "pivot": [pivot[0], -pivot[1], pivot[2]],
            "rotation": [math.degrees(v) for v in local[3:]] if len(local) == 6 else [0, 0, 0],
        }
        if parent_name is not None:
            node["parent"] = parent_name
        parts = cubes(builder, pivot)
        if parts:
            node["cubes"] = parts
        nodes[var] = (var, pivot)
        bones.append(node)
    if len(bones) != body.count(".addOrReplaceChild(") or sum(len(b.get("cubes", ())) for b in bones) != body.count(".addBox("):
        raise ValueError(f"Incomplete conversion of {identifier}")
    return {"format_version": "1.12.0", "minecraft:geometry": [{
        "description": {"identifier": f"geometry.{identifier}", "texture_width": int(end[1]),
                        "texture_height": int(end[2]), "visible_bounds_width": 16,
                        "visible_bounds_height": 16, "visible_bounds_offset": [0, 3, 0]},
        "bones": bones,
    }]}


def field_bones(source, geometry):
    # The constructor assigns fields from ModelPart.getChild. Resolve names via
    # the literal declared part labels, checking ambiguity rather than guessing.
    labels = {}
    for match in PART.finditer(source):
        var, _, label, *_ = match.groups()
        labels.setdefault(label, []).append(var)
    fields = {}
    for field, label in re.findall(r'this\.(\w+)\s*=\s*[^;]*?\.getChild\("([^"]+)"\);', source):
        candidates = labels.get(label, [])
        if len(candidates) == 1:
            fields[field] = candidates[0]
    bone_names = {b["name"] for b in geometry["minecraft:geometry"][0]["bones"]}
    return {field: name for field, name in fields.items() if name in bone_names}


def clips(source, geometry, sail):
    fields = field_bones(source, geometry)
    conditions = {}
    if sail:
        for args in re.findall(r"showSail\(state,\s*([^;]+)\);", source):
            names = [arg.strip().removeprefix("this.") for arg in args.split(",")]
            if len(names) != 8:
                raise ValueError("Unexpected sail strip layout")
            for name, visible in zip(names, [{0}, {1, 2, 3, 4}, {2, 3, 4}, {3, 4}, {4}, {1}, {2}, {3}]):
                conditions[fields[name]] = visible
        for field, op, value in re.findall(r"this\.(\w+)\.visible\s*=\s*state\s*(==|!=)\s*(\d+)\s*;", source):
            conditions[fields[field]] = {i for i in range(5) if (i == int(value)) == (op == "==")}
        stages = range(5)
    else:
        for field, threshold in re.findall(r"this\.(\w+)\.visible\s*=\s*\w+\.getInvFillState\(\)\s*>=\s*(\d+)\s*;", source):
            conditions[fields[field]] = {i for i, fill in enumerate([0, 15, 30, 60, 90]) if fill >= int(threshold)}
        stages = range(5)
    if not conditions:
        raise ValueError("Missing release visibility conditions")
    return {"format_version": "1.8.0", "animations": {
        f"animation.smallships.stage_{stage}": {
            "loop": True, "animation_length": 1,
            "bones": {name: {"scale": [1, 1, 1] if stage in visible else [0, 0, 0]}
                      for name, visible in conditions.items()},
        } for stage in stages
    }}



def cloth_model(source, identifier, height, sail):
    """Read section poses and UV bounds from a release banner model builder."""
    geometry = parse_model(source, identifier)["minecraft:geometry"][0]
    labels = {match[1]: match[3] for match in PART.finditer(source)}
    branches = {}
    parts = []
    groups = {}
    for index, bone in enumerate(geometry["bones"]):
        name = bone["name"]
        parent = branches.get(bone.get("parent"))
        pivot = bone["pivot"]
        relative = [a - b for a, b in zip(pivot, parent[1])] if parent else pivot
        group = parent[2] if parent else name
        branches[name] = (index, pivot, group)
        part = {
            "parent": parent[0] if parent else -1,
            "offset": [relative[0], -relative[1], relative[2]],
            "rotation": [math.radians(value) for value in bone["rotation"]],
        }
        parts.append(part)
        boxes = bone.get("cubes", [])
        label = re.fullmatch(r"segment_(\d+)", labels[name])
        if not label:
            if boxes:
                raise ValueError(f"Unexpected banner cube in {identifier}: {name}")
            continue
        if len(boxes) != 1:
            raise ValueError(f"Expected one strip cube in {identifier}: {name}")
        box = boxes[0]
        sx, sy, sz = box["size"]
        flat_x = sx <= sz
        x, y, z = [a - b for a, b in zip(box["origin"], pivot)]
        width = sz if flat_x else sx
        part["strip"] = {
            "x_plane": flat_x,
            "plane": x + sx / 2 if flat_x else z + sz / 2,
            "left": z if flat_x else x,
            "top": -y - sy,
            "width": width,
            "height": sy,
        }
        groups.setdefault(group, []).append((int(label[1]), index))

    reefed_counts = {}
    if sail:
        for stages, expression in re.findall(r"case\s+([\d, ]+)\s*->\s*\{\s*return\s+([^;]+);", source):
            visible = re.findall(r"segment\s*==\s*(\d+)", expression)
            if expression != "false" and not re.fullmatch(r"segment\s*==\s*\d+(?:\s*\|\|\s*segment\s*==\s*\d+)*", expression):
                raise ValueError(f"Unsupported banner stage in {identifier}: {expression}")
            if [int(i) for i in visible] != list(range(len(visible))):
                raise ValueError(f"Noncontiguous banner stage in {identifier}")
            for stage in stages.split(","):
                reefed_counts[int(stage)] = len(visible)
        if set(reefed_counts) != {0, 1, 2, 3}:
            raise ValueError(f"Incomplete banner visibility in {identifier}")

    for group, strips in groups.items():
        if not sail:
            parts[branches[group][0]]["wind_pivot"] = True
        u, v, row_height = 0, 0, 0
        for rank, (_, index) in enumerate(sorted(strips)):
            strip = parts[index]["strip"]
            width, strip_height = strip["width"], strip["height"]
            if u and u + width > 20.01:
                u, v, row_height = 0, v + row_height, 0
            strip["u"] = u / 20
            strip["v"] = v / 40
            strip["first_stage"] = next((stage for stage, count in sorted(reefed_counts.items())
                                          if rank < count), 4) if sail else 0
            if not sail:
                parts[index]["bend_weight"] = 1 / len(strips)
            u += width
            row_height = max(row_height, strip_height)
        if abs(v + row_height - 40) > 0.01 or u > 20.01:
            raise ValueError(f"Invalid banner UV bounds in {identifier}: {group}")
    if not groups:
        raise ValueError(f"No banner strips in {identifier}")
    return {"version": 1, "y_offset": height, "parts": parts}


def release_source(checkout, path):
    result = subprocess.run(
        ["git", "-C", str(checkout), "show", f"{RELEASE_COMMIT}:{path}"],
        capture_output=True, check=False,
    )
    if result.returncode:
        raise ValueError(f"Missing {path} in the pinned Small Ships source commit {RELEASE_COMMIT}")
    return result.stdout.decode("utf-8")


def stage_rigs(source_root, jar, files, read, prefix, hulls, woods):
    properties = release_source(source_root, "gradle.properties")
    if not re.search(r"(?m)^mod_version\s*=\s*2\.0\.2\s*$", properties):
        raise ValueError("Expected Small Ships 2.0.2 model sources")
    colors = "white orange magenta light_blue yellow lime pink gray light_gray cyan purple blue brown green red black".split()
    for hull in hulls:
        for sail in (False, True):
            part = "sail" if sail else "hull"
            identifier = f"rig_{hull}_{part}"
            directory = f"{RELEASE_PACKAGE}/client/model" + ("/sail" if sail else "")
            model = hull.capitalize() + ("Sail" if sail else "") + "Model.java"
            source = release_source(source_root, f"{directory}/{model}")
            geometry = parse_model(source, identifier)
            animations = clips(source, geometry, sail)
            textures = ({color: f"textures/entity/sail/{color}_sail.png" for color in colors}
                        if sail else {wood: f"textures/entity/ship/{wood}.png" for wood in woods})
            if sail:
                textures.update({f"{color}_damaged": f"textures/entity/sail/{color}_sail_damaged.png" for color in colors})
            for texture in textures.values():
                asset = prefix + texture
                if asset not in files:
                    data = read(jar, asset)
                    if not data.startswith(b"\x89PNG\r\n\x1a\n"):
                        raise ValueError(f"Invalid texture: {asset}")
                    files[asset] = data
            entity_source = release_source(source_root, f"{RELEASE_PACKAGE}/world/entity/ship/{hull.capitalize()}Entity.java")
            height = re.search(r"float getRenderPoseHeight\(\)\s*\{\s*return\s+(" + NUMBER + r")\s*;", entity_source)
            if not height:
                raise ValueError(f"Missing release render height: {hull}")
            render_height = float(height[1].rstrip("fF"))
            banner_part = "sail" if sail else "mast"
            banner_source = release_source(
                source_root, f"{RELEASE_PACKAGE}/client/model/sail/banner/{hull.capitalize()}{banner_part.capitalize()}BannerModel.java"
            )
            cloth = cloth_model(banner_source, identifier, render_height, sail)
            cloth["id"] = f"{hull}_{banner_part}"
            descriptor = {
                "geometry": "smallships:" + identifier, "animations": "smallships:" + identifier,
                "texture": "smallships:" + textures["white" if sail else "oak"],
                "textures": {name: "smallships:" + texture for name, texture in textures.items()},
                "clip": "animation.smallships.stage_0", "scale": 1.3, "yaw_offset": -90,
                "y_offset": render_height,
                "transition_ticks": 0, "mounted_inventory": not sail, "cloth": cloth,
            }
            for filename, data in [
                (f"geckolib/models/{identifier}.geo.json", geometry),
                (f"geckolib/animations/{identifier}.animation.json", animations),
                (f"moddedmc/rigs/{identifier}.json", descriptor),
            ]:
                files[prefix + filename] = json.dumps(data, separators=(",", ":")).encode("utf-8")
    files[prefix + "moddedmc/small_ships_rigs.json"] = json.dumps({
        "release": "2.0.2", "artifact": "EVC4lV4p", "source": RELEASE_COMMIT, "hulls": hulls,
        "cloth": 1,
    }).encode("utf-8")
