"""Convert the pinned release's literal ModelPart builders at pack time.

Use javap as a disassembler; never execute classes from the Forge jar.
The geometry and textures are only written to the local resource pack.
"""
import copy
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess

PACKAGE = "com.talhanation.siegeweapons.client.models."
# id, original class, original texture, scale, renderer origin offset
MODELS = (
    ("catapult", "CatapultModel", "catapult", 1.3, 1.96),
    ("ballista", "BallistaModel", "ballista", 1, 1.5),
    ("transport_cart", "TransportCartModel", "transportcart", 1.3, 1.96),
    ("small_horse_cart", "SmallHorseCartModel", "cart", 1.3, 1.96),
    ("catapult_projectile", "projectile.CatapultProjectileModel", "cobble_projectile", 1, 0),
    ("catapult_cluster_projectile", "projectile.CatapultCobbleClusterProjectileModel", "cobble_projectile", 1, 0),
    ("catapult_fire_pot_projectile", "projectile.CatapultFirePotProjectileModel", "pot", 1, 0),
    ("catapult_explosion_pot_projectile", "projectile.CatapultExplosionPotProjectileModel", "pot", 1, 0),
    ("ballista_projectile", "projectile.BallistaProjectileModel", "ballista_projectile", 1, 0.95),
    ("cluster_item", "item.CobbleClusterItemModel", "cobble_projectile", 1, 0),
)


def find_javap():
    executable = "javap.exe" if os.name == "nt" else "javap"
    if os.environ.get("JAVA_HOME"):
        candidate = Path(os.environ["JAVA_HOME"]) / "bin" / executable
        if candidate.is_file():
            return str(candidate)
    if found := shutil.which("javap"):
        return found
    for directory in (Path(os.environ.get("ProgramFiles", "")) / "Java",
                      Path(os.environ.get("ProgramFiles", "")) / "Eclipse Adoptium"):
        for candidate in sorted(directory.glob("*/bin/" + executable), reverse=True):
            if candidate.is_file():
                return str(candidate)
    raise ValueError("A JDK with javap is required for release geometry; set JAVA_HOME")


def parse_model(disassembly, identifier):
    """Interpret only the constant, straight-line model construction method."""
    body = disassembly.split(" createBodyLayer();", 1)[1].split("\n\n", 1)[0]
    stack, locals_, bones = [], {}, []
    root = (None, [0., 0., 0.])
    dimensions = None

    def pop(count):
        if not count:
            return []
        args = stack[-count:]
        del stack[-count:]
        return args

    for line in body.splitlines():
        match = re.match(r"\s*\d+:\s+(\w+)(?:\s+(.*))?$", line)
        if not match:
            continue
        opcode, tail = match.groups()
        argument, _, comment = (tail or "").partition("//")
        argument, comment = argument.strip(), comment.strip()
        if opcode == "new":
            stack.append({})
        elif opcode == "dup":
            stack.append(stack[-1])
        elif opcode.startswith(("aload", "astore")):
            slot = int(opcode.split("_")[1] if "_" in opcode else argument)
            if opcode.startswith("aload"):
                stack.append(locals_[slot])
            else:
                locals_[slot] = stack.pop()
        elif opcode.startswith(("iconst_", "fconst_")):
            value = opcode.split("_")[1]
            stack.append(-1 if value == "m1" else int(value))
        elif opcode in ("bipush", "sipush"):
            stack.append(int(argument))
        elif opcode in ("ldc", "ldc_w"):
            kind, value = comment.split(" ", 1)
            if kind == "String":
                stack.append(value)
            elif kind == "float":
                stack.append(float(value.rstrip("f")))
            elif kind == "int":
                stack.append(int(value))
            else:
                raise ValueError(f"Unsupported constant: {line}")
        elif opcode.startswith("invoke"):
            method = comment.split(":", 1)[0].rsplit(".", 1)[-1]
            if method == '"<init>"':
                if "CubeDeformation" in comment:
                    obj, amount = pop(2)
                    obj["inflate"] = amount
                elif "MeshDefinition" in comment:
                    stack.pop()
                else:
                    raise ValueError(f"Unsupported constructor: {line}")
            elif method == "m_171576_":
                stack.pop()
                stack.append(root)
            elif method == "m_171558_":
                stack.append({"cubes": [], "uv": None})
            elif method == "m_171514_":
                builder, u, v = pop(3)
                builder["uv"] = [u, v]
                stack.append(builder)
            elif method == "m_171488_":
                builder, x, y, z, sx, sy, sz, deformation = pop(8)
                if builder["uv"] is None or min(sx, sy, sz) < 0:
                    raise ValueError(f"Invalid cube: {line}")
                cube = {"origin": [x, y, z], "size": [sx, sy, sz],
                        "uv": builder["uv"][:]}
                if deformation["inflate"]:
                    cube["inflate"] = deformation["inflate"]
                builder["cubes"].append(cube)
                stack.append(builder)
            elif method in ("m_171419_", "m_171423_"):
                pose = pop(3 if method == "m_171419_" else 6)
                stack.append(pose)
            elif method == "m_171599_":
                parent, label, builder, pose = pop(4)
                parent_name, parent_pivot = parent
                name = label if not any(b["name"] == label for b in bones) else f"{parent_name}_{label}"
                if any(b["name"] == name for b in bones):
                    raise ValueError(f"Duplicate part {name}")
                pivot = [a + b for a, b in zip(parent_pivot, pose[:3])]
                bone = {"name": name, "pivot": [pivot[0], -pivot[1], pivot[2]],
                        "rotation": [math.degrees(v) for v in pose[3:]] or [0, 0, 0]}
                if parent_name:
                    bone["parent"] = parent_name
                for cube in builder["cubes"]:
                    x, y, z = cube["origin"]
                    _, sy, _ = cube["size"]
                    cube["origin"] = [pivot[0] + x, -pivot[1] - y - sy, pivot[2] + z]
                if builder["cubes"]:
                    bone["cubes"] = builder["cubes"]
                bones.append(bone)
                stack.append((name, pivot))
            elif method == "m_171565_":
                _, width, height = pop(3)
                dimensions = width, height
                stack.append(None)
            else:
                raise ValueError(f"Unsupported builder call: {line}")
        elif opcode == "areturn":
            stack.pop()
            break
        elif opcode == "pop":
            stack.pop()
        else:
            raise ValueError(f"Unsupported model opcode: {line}")
    if stack or dimensions is None or not bones:
        raise ValueError(f"Incomplete geometry: {identifier}")
    return {"format_version": "1.12.0", "minecraft:geometry": [{
        "description": {"identifier": f"geometry.{identifier}",
                        "texture_width": dimensions[0], "texture_height": dimensions[1],
                        "visible_bounds_width": 16, "visible_bounds_height": 16,
                        "visible_bounds_offset": [0, 2, 0]},
        "bones": bones,
    }]}


def idle_geometry(geometry, identifier):
    # The original renderer hides ammunition when an unloaded vehicle is shown.
    hidden = {"catapult": {"cobbleProjectile", "cobbleBundleProjectile",
                           "firePotProjectile", "explosionPotProjectile"},
              "ballista": {"arrow", "loaded"}}.get(identifier, set())
    bones = geometry["minecraft:geometry"][0]["bones"]
    for bone in bones:
        if bone.get("parent") in hidden:
            hidden.add(bone["name"])
    geometry["minecraft:geometry"][0]["bones"] = [b for b in bones if b["name"] not in hidden]
    return geometry


def stage_rigs(jar_path, files, prefix):
    javap = find_javap()
    for identifier, model, texture, scale, y_offset in MODELS:
        listing = subprocess.run([javap, "-c", "-p", "-classpath", str(jar_path),
                                  PACKAGE + model], capture_output=True, text=True, check=True).stdout
        geometry = parse_model(listing, identifier)
        # The Forge vehicle renderer translates half a block along model Z
        # after scaling; preserve that offset in both pivots and cube origins.
        if identifier in {"catapult", "transport_cart", "small_horse_cart"}:
            for bone in geometry["minecraft:geometry"][0]["bones"]:
                bone["pivot"][2] -= 8
                for cube in bone.get("cubes", []):
                    cube["origin"][2] -= 8
        preview = idle_geometry(copy.deepcopy(geometry), identifier)
        name = "rig_" + identifier
        clip = "animation.siegeweapons.idle"
        animation = {"format_version": "1.8.0", "animations": {
            clip: {"loop": True, "animation_length": 1, "bones": {}}}}
        texture_path = f"textures/entity/{texture}.png"
        if prefix + texture_path not in files:
            raise ValueError(f"Missing release texture: {texture_path}")
        descriptor = {"geometry": "siegeweapons:" + name, "animations": "siegeweapons:" + name,
                      "texture": "siegeweapons:" + texture_path, "clip": clip,
                      "scale": scale, "y_offset": y_offset, "transition_ticks": 0,
                      "preview_geometry": "siegeweapons:" + name + "_preview"}
        if identifier in {"catapult", "transport_cart", "small_horse_cart", "ballista"}:
            descriptor["yaw_offset"] = 180
        preview["minecraft:geometry"][0]["description"]["identifier"] += "_preview"
        for path, value in ((f"geckolib/models/{name}.geo.json", geometry),
                            (f"geckolib/models/{name}_preview.geo.json", preview),
                            (f"geckolib/animations/{name}.animation.json", animation),
                            (f"moddedmc/rigs/{name}.json", descriptor)):
            files[prefix + path] = json.dumps(value, separators=(",", ":")).encode("utf-8")

    # These six release items delegate to entity renderers rather than baked
    # cuboid models. Preserve their original per-context display transforms.
    for item, rig, yaw in (
        ("catapult_item", "catapult", 90),
        ("ballista_item", "ballista", 90),
        ("ballista_projectile_item", "ballista_projectile", 0),
        ("cobble_cluster_item", "cluster_item", 0),
        ("fire_pot_item", "catapult_fire_pot_projectile", 0),
        ("explosion_pot_item", "catapult_explosion_pot_projectile", 0),
    ):
        source = json.loads(files[prefix + f"models/item/{item}.json"])
        descriptor = json.loads(files[prefix + f"moddedmc/rigs/rig_{rig}.json"])
        descriptor["item_display"] = source["display"]
        descriptor["item_yaw"] = yaw
        files[prefix + f"moddedmc/rigs/{item}.json"] = json.dumps(
            descriptor, separators=(",", ":")).encode("utf-8")
