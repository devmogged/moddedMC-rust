"""Alex's Mobs 1.22.9 cave rigs, generated locally from reviewed release inputs."""

RELEASE = '4733c6f994a3aaa266168045c3dba7d69018d471'
JAVA_PINS = {'model/ModelCaveCentipede.java': '114263c571778c2f1517f92f415dd0b89bc355eb',
 'model/ModelMurmurBody.java': '773fc670cc99b10ba58619e2573049ae1f849be0',
 'model/ModelMurmurHead.java': 'b49cb6a99758dd3a4f52bfc18b716babb92f3b8c',
 'model/ModelMurmurNeck.java': 'cfab987c6977d3d13b6412b53a4bf74d423043b7',
 'model/ModelSkreecher.java': 'a7ac11b80e5cac343d9702cf56170deaf6b7c8ba',
 'model/ModelUnderminerDwarf.java': 'be4bb534a71a9fc65599c431f558ef4c3e50d4dc',
 'model/layered/AMModelLayers.java': '453b13b271de8440cbed94e68fe3a54436fcedff',
 'render/RenderCentipedeBody.java': '13b089d21746f14333f22aa78be814d02c4d23a2',
 'render/RenderCentipedeHead.java': 'ca863d7fb5aa960de023c063eb4c20060e70740b',
 'render/RenderCentipedeTail.java': 'e89d9547b7431011bc0e5a6650262beb28da259a',
 'render/RenderMurmurBody.java': '549b98ae7b18133ccca5d2c65f8d829e0b1474ff',
 'render/RenderMurmurHead.java': '32e68442e7500074bbdfb1b8f979da96f1be72ea',
 'render/RenderSkreecher.java': '28cb1629a168287cdedb95e97ec7f519d2e21478',
 'render/RenderUnderminer.java': 'cb681902fd0de45219bc0f719040b30499072edc',
 'render/layer/LayerCentipedeHeadEyes.java': '2469b1871112ba4d61d8eae4cea7ff80fdccf742'}
TEXTURE_PINS = {'cave_centipede': '9dad4adaafe2ccd15100177c3f08a78191fe5d5e',
 'cave_centipede_eyes': 'f455c57ff5549659215a63b6757c142a8ef52296',
 'murmur': '1c43b09080637f51a184c43818e978d8dab2a5d5',
 'murmur_angry': '7fbc929f13af705af6c13717b016b6f72078bab1',
 'skreecher': '08734d4b5fa7b0e9642a60ce94e325fa9c8feb8c',
 'skreecher_glow': 'af131f81d9441c2d45c6e8e91b85d657a2468b4f',
 'underminer_0': '820d0fa1c80b211a1748eee352f14e084e4b4dab',
 'underminer_1': 'd6963f7b077be85ddf3768239527a587be125256',
 'underminer_dwarf': '116841b2ce5a6fa972135cde0d40582b12252649'}

from copy import deepcopy
import json
import math
import os
from pathlib import Path
import re
import tempfile
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile


PREFIX = "assets/alexsmobs/"
JAVA_ROOT = Path("src/main/java/com/github/alexthe666/alexsmobs/client")
TEXTURE_ROOT = Path("src/main/resources")
MAX_TEXTURE = 8 << 20

CENTIPEDE = (
    "model/ModelCaveCentipede.java",
    "render/RenderCentipedeHead.java",
    "render/RenderCentipedeBody.java",
    "render/RenderCentipedeTail.java",
    "render/layer/LayerCentipedeHeadEyes.java",
)
MURMUR = (
    "model/ModelMurmurBody.java",
    "model/ModelMurmurHead.java",
    "model/ModelMurmurNeck.java",
    "render/RenderMurmurBody.java",
    "render/RenderMurmurHead.java",
)
CAVE_RIGS = {
    "centipede_head": (CENTIPEDE, ("cave_centipede", "cave_centipede_eyes")),
    "centipede_body": (
        ("model/ModelCaveCentipede.java", "render/RenderCentipedeBody.java"),
        ("cave_centipede",),
    ),
    "centipede_tail": (
        ("model/ModelCaveCentipede.java", "render/RenderCentipedeTail.java"),
        ("cave_centipede",),
    ),
    "skreecher": (
        ("model/ModelSkreecher.java", "render/RenderSkreecher.java"),
        ("skreecher", "skreecher_glow"),
    ),
    "underminer": (
        ("model/ModelUnderminerDwarf.java", "model/layered/AMModelLayers.java",
         "render/RenderUnderminer.java"),
        ("underminer_dwarf", "underminer_0", "underminer_1"),
    ),
    "murmur": (MURMUR, ("murmur", "murmur_angry")),
    "murmur_head": (
        ("model/ModelMurmurHead.java", "model/ModelMurmurNeck.java",
         "render/RenderMurmurBody.java", "render/RenderMurmurHead.java"),
        ("murmur", "murmur_angry"),
    ),
}


def _input(root, relative, limit):
    path = (root / relative).resolve(strict=True)
    if not path.is_relative_to(root) or not path.is_file() or path.stat().st_size > limit:
        raise ValueError(f"invalid cave rig input: {relative}")
    return path


def _cycle(part, axis, clock, frequency, amplitude, phase=0, bias=0, inverted=False):
    return {
        "part": part, "axis": axis, "clock": clock, "frequency": frequency,
        "amplitude": amplitude, "phase": phase, "bias": bias, "inverted": inverted,
    }


def _rotation(part, x=0, y=0, z=0):
    return {"operation": "rotate", "part": part, "value": [x, y, z]}


def _part(name, pivot, parent=None):
    part = {"name": name, "pivot": list(pivot), "rotation": [0, 0, 0], "cubes": []}
    if parent is not None:
        part["parent"] = parent
    return part


def _prefix(data, prefix):
    parts = deepcopy(data["parts"])
    for part in parts:
        part["name"] = prefix + part["name"]
        if "parent" in part:
            part["parent"] = prefix + part["parent"]
    return parts


def _bone(data, name):
    return next(part for part in data["parts"] if part["name"] == name)


def _material(data, name, texture, parts):
    data.setdefault("materials", {})[name] = {
        "texture": texture, "mode": "emissive", "parts": parts,
    }


def _centipede_model(text, branch, textures, model_data):
    # This release uses a switch constructor and padded Citadel labels.
    # Extract only the requested, already hash-checked constructor branch.
    constructor = text.split("public ModelCaveCentipede(int type) {", 1)[1]
    common, cases = constructor.split("switch (type) {", 1)
    common = common.replace("this.type = type;", "")
    selected = cases.split(f"case {branch}:", 1)[1].split("break;", 1)[0]
    selected = re.sub(r"//[^\n]*", "", selected)
    selected = re.sub(r'new AdvancedModelBox\(this, "\s*(\w+)"\)',
                      r'new AdvancedModelBox(this, "\1")', selected)
    normalized = "public ModelCaveCentipede() {" + common + selected + "}"
    data = model_data(normalized, "CaveCentipede", textures)
    if branch == 0:
        _bone(data, "fangs")["pivot"][2] = -6.2
    return data


def _leg_cycles(prefix, tail, index, lower=True):
    suffix = "Tail" if tail else "Body"
    offset = index * math.pi / 2
    rows = []
    for side, invert in (("left", True), ("right", False)):
        for end, delay in (("F", 0), ("B", 0.5)):
            upper = side + "Leg" + suffix + end
            if tail:
                distal = side + "Leg2TailF" if end == "F" else side + "LegTailB2"
            else:
                distal = "leftLeg2Body" + end if invert else "rightLegBody" + end + "2"
            rows.append(_cycle(prefix + upper, "yaw", "stride", 1.5, 0.85,
                               offset + delay, 0, invert))
            if lower:
                rows.append(_cycle(prefix + distal, "roll", "stride", 1.5, 0.425,
                                   offset + delay, 0.1, invert))
    if tail:
        for side, invert in (("left", True), ("right", False)):
            rows.extend((
                _cycle(prefix + side + "Tail", "yaw", "stride", 1.5, 0.17,
                       offset + 1, 0, invert),
                _cycle(prefix + side + "Tail", "pitch", "entity", 0.25, 0.35,
                       offset + 1.5, -0.5 if invert else 0.5, invert),
            ))
    return rows


def _centipede(kind, src, textures, model_data):
    text = src["model/ModelCaveCentipede.java"]
    branch = {"centipede_head": 0, "centipede_body": 1, "centipede_tail": 2}[kind]
    data = _centipede_model(text, branch, textures, model_data)
    data["shadow_radius"] = 0.5
    if branch:
        data["cycles"] = _leg_cycles("", branch == 2, 1)
        return data
    data["cycles"] = [
        _cycle("antenna_left", "yaw", "entity", 0.25, 0.35, 1, -0.1, True),
        _cycle("antenna_right", "yaw", "entity", 0.25, 0.35, 1, -0.1),
        _cycle("fangs", "yaw", "entity", 0.25, 0.035),
    ]
    _material(data, "eyes", data["textures"][1],
              [p["name"] for p in data["parts"] if p["cubes"]])
    body = _centipede_model(text, 1, textures, model_data)
    tail = _centipede_model(text, 2, textures, model_data)
    # The port represents the linked pieces as hit regions on one carrier.
    # Match their existing 0.9-block intervals and saved segment count.
    for index in range(1, 8):
        prefix = f"segment{index}_"
        pieces = _prefix(body, prefix)
        pieces[0]["pivot"][2] += index * 14.4
        data["parts"].extend(pieces)
        # shortcut: the companion accepts 64 cycles. Distal joints on segments
        # six and seven inherit the proximal movement until more channels exist.
        data["cycles"].extend(_leg_cycles(prefix, False, index, lower=index <= 5))
    data["parts"].extend(_prefix(tail, "tail_"))
    data["cycles"].extend(_leg_cycles("tail_", True, 5))
    data["variant_hidden"] = {
        f"segments_{count}": [f"segment{i}_root" for i in range(count, 8)]
        for count in range(5, 9)
    }
    return data


def _skreecher(src, textures, model_data):
    data = model_data(src["model/ModelSkreecher.java"], "Skreecher", textures)
    data["shadow_radius"] = 0.35
    _material(data, "glow", data["textures"][1],
              [p["name"] for p in data["parts"] if p["cubes"]])
    data["cycles"] = [
        _cycle("body", "pitch", "entity", 0.1, 0.1),
        _cycle("body", "pitch", "stride", 1, 0.6, 0, 0.3),
        _cycle("head", "pitch", "stride", 1, 0.3, 0.3, 0.3, True),
    ]
    for side in ("left", "right"):
        data["cycles"].extend((
            _cycle(side + "Leg", "pitch", "entity", 0.1, 0.1, -1),
            _cycle(side + "Leg", "pitch", "stride", 1, 0.6, 1, 0.3),
            _cycle(side + "ArmPivot", "pitch", "entity", 0.1, 0.1, 0, 0, True),
        ))
        sign = -1 if side == "left" else 1
        # Combine both same-frequency ground swings into one cosine.
        a = 0.6 * (sign + math.cos(-2))
        b = 0.6 * math.sin(-2)
        data["cycles"].append(_cycle(side + "Arm", "yaw", "stride", 1,
                                     math.hypot(a, b), math.atan2(b, a), 0.2 * sign))
    frames = []
    for tick in range(1, 9):
        wave = math.cos(tick * 0.8)
        transforms = [_rotation("head", y=math.cos(tick * 10) * 0.05)]
        for side, sign in (("left", 1), ("right", -1)):
            transforms.append(_rotation(
                side + "Leg", math.radians(-10),
                sign * (math.radians(25) + wave * 0.35 - 0.15),
                sign * (wave * 0.5 - 0.45)))
        frames.append({"ticks": 1, "transforms": transforms})
    data["keyframes"]["clap"] = frames
    data["loop_poses"] = ["clap"]
    return data


def _humanoid(layer):
    # AMModelLayers registers the normal vanilla humanoid mesh at 64x64.
    # Double its authored dimensions and UV coordinates for the dwarf's
    # 128x128 atlas. The native miner_root sample restores half scale.
    match = re.search(
        r"UNDERMINER,\s*\(\)\s*->\s*LayerDefinition\.create\("
        r"HumanoidModel\.createMesh\(CubeDeformation\.NONE,\s*([\d.]+)F\),"
        r"\s*64,\s*64\)", layer)
    if not match:
        raise ValueError("unsupported Underminer humanoid layer")
    lift = float(match[1])
    parts = [_part("miner_root", [0, 0, 0])]
    # HumanoidModel.createMesh standard joints, including the outer hat.
    boxes = (
        ("head", (0, lift, 0), (0, 0), (-4, -8, -4), (8, 8, 8), False, 0),
        ("hat", (0, lift, 0), (32, 0), (-4, -8, -4), (8, 8, 8), False, 0.5),
        ("body", (0, lift, 0), (16, 16), (-4, 0, -2), (8, 12, 4), False, 0),
        ("rightArm", (-5, 2 + lift, 0), (40, 16), (-3, -2, -2), (4, 12, 4), False, 0),
        ("leftArm", (5, 2 + lift, 0), (40, 16), (-1, -2, -2), (4, 12, 4), True, 0),
        ("rightLeg", (-1.9, 12 + lift, 0), (0, 16), (-2, 0, -2), (4, 12, 4), False, 0),
        ("leftLeg", (1.9, 12 + lift, 0), (0, 16), (-2, 0, -2), (4, 12, 4), True, 0),
    )
    for name, pivot, uv, origin, size, mirror, inflate in boxes:
        part = _part("miner_" + name, [v * 2 for v in pivot], "miner_root")
        part["cubes"].append({
            "uv": [v * 2 for v in uv], "origin": [v * 2 for v in origin],
            "size": [v * 2 for v in size], "inflate": inflate * 2, "mirror": mirror,
        })
        parts.append(part)
    return parts


def _underminer(src, textures, model_data):
    data = model_data(src["model/ModelUnderminerDwarf.java"], "UnderminerDwarf", textures)
    data["parts"].extend(_humanoid(src["model/layered/AMModelLayers.java"]))
    data["scale"] = 0.925
    # RenderUnderminer replaces the constructor's 0.4 radius with 0.9 * alpha.
    # The descriptor supports a fixed radius, so use the fully visible 0.6 alpha.
    data["shadow_radius"] = 0.54
    data["variant_textures"] = dict(zip(
        ("dwarf", "miner", "herobrine"), data["textures"], strict=True))
    data["variant_hidden"] = {
        "dwarf": ["miner_root"], "miner": ["body"], "herobrine": ["body"],
    }
    data["cycles"] = []
    for prefix in ("", "miner_"):
        for side, right in (("right", True), ("left", False)):
            arm, leg = prefix + side + "Arm", prefix + side + "Leg"
            data["cycles"].extend((
                _cycle(arm, "pitch", "stride", 0.6662, 1, math.pi if right else 0),
                _cycle(leg, "pitch", "stride", 0.6662, 1.4, 0 if right else math.pi),
                _cycle(arm, "roll", "entity", 0.09, 0.05, 0, 0.05, not right),
                _cycle(arm, "pitch", "entity", 0.067, 0.05, -math.pi / 2, 0, not right),
            ))
    return data


def _hair(prefix=""):
    return [
        _cycle(prefix + "backHair", "pitch", "entity", 0.05, 0.05, 0, -0.05),
        _cycle(prefix + "rightHair", "roll", "entity", 0.05, 0.05, 1, 0.05),
        _cycle(prefix + "leftHair", "roll", "entity", 0.05, 0.05, 1, 0.05, True),
    ]


def _murmur(kind, src, textures, model_data):
    head = model_data(src["model/ModelMurmurHead.java"], "MurmurHead", textures)
    neck = model_data(src["model/ModelMurmurNeck.java"], "MurmurNeck", textures)
    if kind == "murmur_head":
        data = head
        data["shadow_radius"] = 0.3
        data["cycles"] = _hair()
        # The linked neck starts at the head's feet in downward model Y.
        # Its sampled rotation and length follow the authoritative body.
        link = _prefix(neck, "link_")
        link[0]["pivot"] = [0, 24, 0]
        data["parts"].extend(link)
        data["hidden"] = ["link_neck"]
    else:
        text = src["model/ModelMurmurBody.java"].replace(
            "arms.rotateAngleX = 0.4363F;",
            "setRotationAngle(arms, 0.4363F, 0F, 0F);")
        data = model_data(text, "MurmurBody", textures)
        data["shadow_radius"] = 0.5
        data["cycles"] = [
            _cycle("body", "bounce_y", "stride", 0.9, 4),
            _cycle("arms", "pitch", "stride", 1.8, 0.18, -1, 0.15),
            _cycle("arms", "yaw", "stride", 0.9, 0.18, -3),
            _cycle("arms", "pitch", "entity", 0.1, 0.1, -1, 0.15),
        ]
        # RenderMurmurBody's temporary head is needed for an unlinked body,
        # including a NoAI carrier which does not spawn a second entity.
        fake = _prefix(head, "fake_")
        fake[0]["pivot"][1] -= 1.6 * 16 / 0.85
        data["parts"].extend(fake)
        data["cycles"].extend(_hair("fake_"))
        short = _prefix(neck, "short_")
        short[0]["pivot"] = [0, 24 - 1.6 * 16 / 0.85, 0]
        for cube in short[-1]["cubes"]:
            cube["size"][1] *= 0.55 / 0.85
        data["parts"].extend(short)
        data["variant_hidden"] = {
            label: ["fake_root", "short_root"] for label in ("linked", "angry")
        }
    data["scale"] = 0.85
    data["variant_textures"] = {
        "angry": data["textures"][1], "solo_angry": data["textures"][1],
    }
    return data


def cave_data(kind, src, model_data):
    textures = CAVE_RIGS[kind][1]
    if kind.startswith("centipede_"):
        data = _centipede(kind, src, textures, model_data)
    elif kind == "skreecher":
        data = _skreecher(src, textures, model_data)
    elif kind == "underminer":
        data = _underminer(src, textures, model_data)
    else:
        data = _murmur(kind, src, textures, model_data)
    names = {p["name"] for p in data["parts"]}
    if len(names) != len(data["parts"]) or len(names) > 256:
        raise ValueError(f"invalid cave rig hierarchy: {kind}")
    if any(p.get("parent") is not None and p["parent"] not in names for p in data["parts"]):
        raise ValueError(f"unknown cave rig parent: {kind}")
    channels = set()
    for row in data["cycles"]:
        key = row["part"], row["axis"], row["clock"]
        if key in channels or key[0] not in names:
            raise ValueError(f"invalid cave rig channel: {key}")
        channels.add(key)
    if len(channels) > 64:
        raise ValueError(f"excess cave rig channels: {kind}")
    return data


def _path(stem):
    return PREFIX + f"textures/entity/{stem}.png"


def _emit(kind, root, output, model_data, checked_java, git_blob_id,
          load_texture, all_assets, emitted):
    java, stems = CAVE_RIGS[kind]
    sources = {
        role: checked_java(_input(root, JAVA_ROOT / role, 1 << 20), JAVA_PINS[role])
        for role in java
    }
    data = cave_data(kind, sources, model_data)
    target = PREFIX + f"moddedmc/mob_models/{kind}.json"
    if target in output.NameToInfo:
        raise ValueError(f"duplicate cave model: {target}")
    for stem in stems:
        path = _path(stem)
        raw = load_texture(path)
        if len(raw) > MAX_TEXTURE or git_blob_id(raw) != TEXTURE_PINS[stem]:
            raise ValueError(f"wrong release texture: {path}")
        if path in emitted:
            continue
        if all_assets:
            output.getinfo(path)
        else:
            if path in output.NameToInfo:
                raise ValueError(f"duplicate cave texture: {path}")
            output.writestr(path, raw, compress_type=ZIP_STORED)
        emitted.add(path)
    output.writestr(target, json.dumps(data, separators=(",", ":"), allow_nan=False))


def stage_cave_rigs(source, output, names, source_root, all_assets,
                    model_data, checked_java, git_blob_id, read_asset):
    root = source_root.resolve(strict=True)
    emitted = set()
    for kind, (java, stems) in CAVE_RIGS.items():
        if not any(_path(stem) in names for stem in stems) and not any(
                (root / JAVA_ROOT / role).exists() for role in java):
            continue
        _emit(kind, root, output, model_data, checked_java, git_blob_id,
              lambda path: read_asset(source, path), all_assets, emitted)


def stage_cave_only(source_root, destination, kind, model_data, checked_java, git_blob_id):
    root = source_root.resolve(strict=True)
    java, stems = CAVE_RIGS[kind]
    sources = [_input(root, JAVA_ROOT / role, 1 << 20) for role in java]
    textures = {
        _path(stem): _input(root, TEXTURE_ROOT / _path(stem), MAX_TEXTURE)
        for stem in stems
    }
    if destination.resolve() in (*sources, *textures.values()):
        raise ValueError("output would overwrite a cave rig input")

    def read(path):
        with textures[path].open("rb") as stream:
            return stream.read(MAX_TEXTURE + 1)

    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as tmp:
        staged = Path(tmp.name)
    try:
        with ZipFile(staged, "w", compression=ZIP_DEFLATED) as output:
            _emit(kind, root, output, model_data, checked_java, git_blob_id,
                  read, False, set())
        os.replace(staged, destination)
    finally:
        staged.unlink(missing_ok=True)
