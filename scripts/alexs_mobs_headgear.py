"""Worn headgear and boots from Alex's Mobs 1.22.9, source 4733c6f9."""
import hashlib
import json
import math
from pathlib import Path
import re
import struct
from zipfile import ZipFile

PREFIX = "assets/alexsmobs/"
JAVA = Path("src/main/java/com/github/alexthe666/alexsmobs")
LAYERED = JAVA / "client/model/layered"
ARCHIVE = "16bc5bcc19db9029c24f951346ec71098e6f5b0afef96e61894a2e9407aad37c"
LAYERS = "453b13b271de8440cbed94e68fe3a54436fcedff"

# Class suffix, source Git blob, texture Git blob.
PINS = {
    "roadrunner_boots": (
        "RoadrunnerBoots",
        "4cb36e67ce16047a631e2d24c4734714a50d6bcb",
        "15b1b3851e33ad8209c21e3a2b7c156424d918df",
    ),
    "fedora": (
        "Fedora",
        "0e473a75c7104cef1bce6a06ade124a186b6fc72",
        "e372c0bc5eaa73b9357f4289b2ca29202d78851d",
    ),
    "sombrero": (
        "Sombrero",
        "2fb7a0916c30998583b0af98cd190069f8bd2800",
        "8f673b49b3a900dcbf97e59f1116b49b62dda3b9",
    ),
    "spiked_turtle_shell": (
        "SpikedTurtleShell",
        "f3bcb9442d62575ab68a0607cee4e22e4edec8cc",
        "6e89bb7660b55a1a06cdc0c3d5feabac72b6de43",
    ),
    "froststalker_helmet": (
        "FroststalkerHelmet",
        "b8272ae9de23f3a548c0201bbec0e9ffba6fb169",
        "a8be1fdfde16956c18d5a6f4048175714cd8286b",
    ),
    "moose_headgear": (
        "MooseHeadgear",
        "b79f3004d69720069b3e7def0657510808fd05cc",
        "3ffadf76fda7a55aa7dadbe903090bdea5865a02",
    ),
}

NUMBER = r"-?\d+(?:\.\d+)?[Ff]?"
CHILD = re.compile(
    r'(head|leftleg|rightleg)\.addOrReplaceChild\("(\w+)",'
    r'CubeListBuilder\.create\(\)\.texOffs\((\d+),(\d+)\)'
    r'(\.mirror\(\))?\.addBox\('
    rf'((?:{NUMBER},){{6}})'
    rf'(deformation|newCubeDeformation\(({NUMBER})\))\),'
    r'PartPose\.(offsetAndRotation|offset)\(([^()]*)\)\);'
)


def blob(data):
    header = b"blob " + str(len(data)).encode() + b"\0"
    return hashlib.sha1(header + data, usedforsecurity=False).hexdigest()


def checked_java(root, relative, expected):
    path = (root / relative).resolve(strict=True)
    if (not path.is_relative_to(root) or not path.is_file()
            or path.stat().st_size > 1024 * 1024):
        raise ValueError(f"invalid headgear source: {relative}")
    data = path.read_bytes().replace(b"\r\n", b"\n")
    if blob(data) != expected:
        raise ValueError(f"wrong headgear source: {relative}")
    return data.decode("utf-8")


def verify_archive(source):
    names = set()
    for entry in source.infolist():
        if entry.orig_filename != entry.filename or entry.filename in names:
            raise ValueError("ambiguous release archive member")
        names.add(entry.filename)
    stream = source.fp
    position = stream.tell()
    try:
        stream.seek(0)
        if hashlib.file_digest(stream, "sha256").hexdigest() != ARCHIVE:
            raise ValueError("wrong Alex's Mobs release archive")
    finally:
        stream.seek(position)


def numbers(raw, count):
    fields = raw.split(",")
    if len(fields) != count or any(
            not re.fullmatch(NUMBER, part) for part in fields):
        raise ValueError("unexpected headgear number list")
    values = [float(part.rstrip("Ff")) for part in fields]
    if not all(math.isfinite(x) and abs(x) <= 256 for x in values):
        raise ValueError("invalid headgear coordinates")
    return values


def deformation(layers, item, cls):
    program = re.sub(r"\s+", "", layers)
    pattern = (
        rf"event\.registerLayerDefinition\({item.upper()},"
        rf"\(\)->Model{cls}\.createArmorLayer\("
        rf"newCubeDeformation\(({NUMBER})\)\)\);"
    )
    found = re.findall(pattern, program)
    if len(found) != 1:
        raise ValueError(f"unexpected layer registration: {item}")
    return numbers(found[0], 1)[0]


def head_cube(u, grow):
    return {
        "origin": [-4, -8, -4], "size": [8, 8, 8],
        "uv": [u, 0], "grow": [grow] * 3,
    }


def leg(grow, left):
    # The wearer provides the live leg pose, including the stance offset.
    return {
        "cubes": [{
            "origin": [-2, 0, -2], "size": [4, 12, 4], "uv": [0, 16],
            "grow": [grow] * 3, "mirror": left,
        }],
        "children": {},
    }


def mesh(java, grow, *, boots=False):
    program = re.sub(r"/\*.*?\*/|//[^\n]*", "", java, flags=re.S)
    program = re.sub(r"\s+", "", program)
    methods = re.findall(
        r"publicstaticLayerDefinitioncreateArmorLayer"
        r"\(CubeDeformationdeformation\)\{([^{}]*)\}", program,
    )
    if len(methods) != 1:
        raise ValueError("missing or ambiguous static armor layer")
    body = methods[0]
    prelude = (
        "MeshDefinitionmeshdefinition=HumanoidModel.createMesh(deformation,0.0F);"
        "PartDefinitionpartdefinition=meshdefinition.getRoot();"
        'PartDefinitionhead=partdefinition.getChild("head");'
    )
    if boots:
        prelude = (
            "MeshDefinitionmeshdefinition=HumanoidModel.createMesh(deformation,1.0F);"
            "PartDefinitionpartdefinition=meshdefinition.getRoot();"
            'PartDefinitionleftleg=partdefinition.getChild("left_leg");'
            'PartDefinitionrightleg=partdefinition.getChild("right_leg");'
        )
    if not body.startswith(prelude):
        raise ValueError("unexpected humanoid mesh")
    body = body[len(prelude):]
    end = re.search(
        r"returnLayerDefinition\.create\(meshdefinition,(\d+),(\d+)\);$",
        body,
    )
    if not end:
        raise ValueError("unexpected layer dimensions")
    size = [int(v) for v in end.groups()]
    if any(not 1 <= v <= 1024 for v in size):
        raise ValueError("invalid layer dimensions")

    # Legacy HumanoidModel.createMesh head and outer hat, expressed
    # in the companion's current nested humanoid structure.
    children = {"hat": {"cubes": [head_cube(32, grow + 0.5)]}}
    parts = {name: {} for name in (
        "body", "right_arm", "left_arm", "right_leg", "left_leg",
    )}
    if boots:
        parts["head"] = {"children": {"hat": {}}}
        parts["left_leg"] = leg(grow, True)
        parts["right_leg"] = leg(grow, False)
        targets = {
            "leftleg": parts["left_leg"]["children"],
            "rightleg": parts["right_leg"]["children"],
        }
    else:
        parts["head"] = {"cubes": [head_cube(0, grow)], "children": children}
        targets = {"head": children}
    rest = body[:end.start()]
    while rest:
        match = CHILD.match(rest)
        if match is None:
            raise ValueError("unsupported headgear builder expression")
        parent, name, u, v, mirror, box, _, override, pose_kind, raw = match.groups()
        if parent not in targets:
            raise ValueError("unexpected armor parent")
        children = targets[parent]
        if name in children:
            raise ValueError(f"duplicate headgear part: {name}")
        dims = numbers(box[:-1], 6)
        if boots:
            if dims[3] <= 0 or dims[4] <= 0 or dims[5] != 0 or override is None:
                raise ValueError("expected a flat boot feather")
        elif any(v <= 0 for v in dims[3:]):
            raise ValueError("invalid headgear cube")
        inflate = grow if override is None else numbers(override, 1)[0]
        if not 0 <= inflate <= 64 or (boots and inflate != 0):
            raise ValueError("invalid cube deformation")
        pose = numbers(raw, 6 if pose_kind == "offsetAndRotation" else 3)
        if len(pose) == 3:
            pose.extend([0, 0, 0])
        cube = {
            "uv": [int(u), int(v)],
            "origin": dims[:3], "size": dims[3:],
            "grow": [inflate] * 3,
        }
        if mirror:
            cube["mirror"] = True
        children[name] = {"pose": pose + [1, 1, 1], "cubes": [cube]}
        rest = rest[match.end():]
    if boots:
        if (set(targets["leftleg"]) != {"featherl"}
                or set(targets["rightleg"]) != {"featherr"}):
            raise ValueError("expected one feather per boot")
    elif len(children) != 3:
        raise ValueError("expected two released headgear children")
    return {"size": size, "root": {"children": parts}}


def texture(source, item, expected, size):
    path = PREFIX + f"textures/armor/{item}.png"
    entry = source.getinfo(path)
    if entry.is_dir() or not 24 <= entry.file_size <= 8 * 1024 * 1024:
        raise ValueError(f"invalid armor image: {path}")
    data = source.read(entry)
    if blob(data) != expected:
        raise ValueError(f"wrong release armor image: {path}")
    if (data[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"
            or list(struct.unpack(">II", data[16:24])) != size):
        raise ValueError(f"wrong armor image dimensions: {path}")
    return data


def encoded(value):
    return json.dumps(
        value, separators=(",", ":"), allow_nan=False,
    ).encode("utf-8")


def stage_worn_meshes(source: ZipFile, output: ZipFile, source_root: Path):
    """Write pinned meshes and return their paths for the shared manifest."""
    verify_archive(source)
    root = Path(source_root).resolve(strict=True)
    layers = checked_java(root, LAYERED / "AMModelLayers.java", LAYERS)
    meshes = {}
    armor = {}
    pending = {}
    for item, (cls, java_id, png_id) in PINS.items():
        java = checked_java(root, LAYERED / f"Model{cls}.java", java_id)
        model = mesh(
            java, deformation(layers, item, cls), boots=item == "roadrunner_boots",
        )
        image = texture(source, item, png_id, model["size"])
        identifier = f"alexsmobs:{item}"
        armor[identifier] = item
        meshes[item] = model
        pending[PREFIX + f"equipment/{item}.json"] = encoded({
            "layers": {"humanoid": [{"texture": identifier}]},
        })
        pending[PREFIX + f"textures/entity/equipment/humanoid/{item}.png"] = image

    catalog = encoded({
        "decoration_key": "alexsmobs:armor_decoration",
        "decorations": {},
        "meshes": meshes,
        "armor": armor,
    })
    if len(catalog) > 256 * 1024:
        raise ValueError("headgear catalog exceeds host limit")
    pending[PREFIX + "moddedmc/equipment_overlays.json"] = catalog

    conflicts = pending.keys() & (set(source.namelist()) | set(output.namelist()))
    if conflicts:
        raise ValueError(f"duplicate headgear resources: {sorted(conflicts)}")
    for path, data in pending.items():
        output.writestr(path, data)
    return set(PINS)
