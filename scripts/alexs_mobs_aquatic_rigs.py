"""Reviewed aquatic rigs from AlexModGuy/AlexsMobs 4733c6f994a3aaa266168045c3dba7d69018d471."""

import math
import re


def rig(cls, model, renderer, shadow, *textures, **options):
    return dict({"class": cls, "model": model, "renderer": renderer,
                 "shadow": shadow, "textures": textures}, **options)


AQUATIC_RIGS = {
    "cosmic_cod": rig(
        "CosmicCod",
        "6b5cf5866549d45c6f4590a32b098649dbf1b00a",
        "ed044489c0444f8bba6147cdace5e1997d837573", 0.25,
        ("base", "cosmic_cod", "b3225049c5798647d8e43bdc00c89f0e839f90fc"),
        ("eyes", "cosmic_cod_eyes", "d673000718240f6d76817ba996eb5b4b5db5081f"),
        glow="eyes"),
    "triops": rig(
        "Triops",
        "f1078f7ea75e904a4f891156bbaf576efc8cdd95",
        "a33e2890b887eec8e3ba8da7163c14b382f51a4f", 0.2,
        ("base", "triops", "d2845274436128dfaac484b08aff73f74828e14d")),
    "devils_hole_pupfish": rig(
        "DevilsHolePupfish",
        "967892891095a146345b762c2f862ad675926064",
        "3ae289bb8738deab5defbaf1a068e3a086b617e9", 0.2,
        ("base", "devils_hole_pupfish", "5a5203ef62e6aad3df01925a64423df888b41c41")),
    "flying_fish": rig(
        "FlyingFish",
        "42cd1955e29d1f7ce0f7ee71779e707ff32409fb",
        "407c201a005dfb2a94ca28ca40e6011bb9385be6", 0.2,
        ("0", "flying_fish_0", "6348789e55a568056e3704f46993ed4ff2b8322e"),
        ("1", "flying_fish_1", "5074f597299b57605ffa894e5f8522853736c143"),
        ("2", "flying_fish_2", "56264ec415e51107ad372ce39cb647efb5432562"),
        scale=0.8),
    "frilled_shark": rig(
        "FrilledShark",
        "86d5db3ffacae23a1f9084c3221487a29829c5ec",
        "8755243cbf15f4bcb52ccb5a5c4cadd78b48cdf2", 0.4,
        ("base", "frilled_shark", "88d2eccd97f7fd59a69b59c1c22605a7900f352a"),
        ("depressurized", "frilled_shark_depressurized",
         "8d457ec4eb9c043e8cf068c5a73556c14ab75c92"),
        ("kaiju", "frilled_shark_kaiju",
         "49a5787dd19beb6c2d83247c26069b8bbe4fc7af"),
        ("kaiju_depressurized", "frilled_shark_kaiju_depressurized",
         "586d9207db64def101ea72c806d344edaf43385a"),
        ("teeth", "frilled_shark_teeth",
         "3602b082977cbe342ca8f331e5d3689c66559982"),
        scale=0.85, glow="teeth"),
    "skelewag": rig(
        "Skelewag",
        "2ce9663c5bb62531992ad675d315b1a9cb439c83",
        "a6e5bee8b32f6ebceb0c46df29fd4bf00bec01d2", 0.5,
        ("0", "skelewag_0", "42ab6fc794345594c051700ba7e273a734c7853d"),
        ("1", "skelewag_1", "67afe4463ccf1d86d3c9ba91a7df01c0b6331ed0")),
    "sea_bear": rig(
        "SeaBear",
        "68541d512602d2cceb5c616fc82bf1a8b76b28c9",
        "161bd7063e00d3ba95f9228aa9c22384ef95968d", 1.2,
        ("base", "sea_bear", "442d12c54016e715d7693fb2c8ae912288b15ebb")),
    "blobfish": rig(
        "Blobfish",
        "c31decbe20bded50bd368ab95f476750dcb5146b",
        "3b8940fd32ecdefe8fd538b75715993d378c64c3", 0.35,
        ("pressurized", "blobfish", "ac47b5a2eae8f748a89f948c41197652a4d0dc31"),
        ("depressurized", "blobfish_depressurized",
         "43936a00c4c9c145f55856ca8f4a14a806d30c06"),
        primary_role="pressurized",
        additional_models=(
            ("depressurized", "BlobfishDepressurized",
             "758b492c5c80d285680e03c73f322809a9dd81c1"),
        )),
    "catfish": rig(
        "CatfishSmall",
        "b1ec0a685b6e651ee5318ce1650e13b470da01cb",
        "eac3a1508e9891a4648ac5d3dbc336834b282748", 0.5,
        ("small", "catfish_small", "eb17fbfef4458a093c29f0747ea0915b64acfec9"),
        ("medium", "catfish_medium", "33843e0bde897a48f1c72932837292a2943c1b68"),
        ("large", "catfish_large", "7b53821649379176240d70e637acc07aebd5f36e"),
        ("small_spit", "catfish_small_spit",
         "1fbf87814ecad8432a9b6a6065b45d2eada911cc"),
        ("medium_spit", "catfish_medium_spit",
         "5756bd48087374de0fa4d8ee09345ccb3fc6096c"),
        ("large_spit", "catfish_large_spit",
         "5fde2d05c33588f5c5209bf784fc3094cc586134"),
        renderer_class="Catfish", primary_role="small",
        additional_models=(
            ("medium", "CatfishMedium", "70cbe1e13c3eebcd0f81c51dc50f375e5c5c736e"),
            ("large", "CatfishLarge", "ed5783715091128e92836bc0fa329864264f8cd0"),
        )),
}


def aquatic_source(kind, source):
    """Normalize only the already hash-checked release constructors and static holds."""
    if kind == "triops":
        source, count = re.subn(
            r'\b(\w+) = new AdvancedModelBox\(this\);',
            r'\1 = new AdvancedModelBox(this, "\1");', source)
        if count != 10:
            raise ValueError("unexpected Triops constructor")
        source = source.replace("setRotateAngle(", "setRotationAngle(")
    holds = {"skelewag": 1, "sea_bear": 2}.get(kind)
    if holds:
        # A static keyframe repeats the preceding transform target for its duration.
        pattern = (
            r'(animator\.startKeyframe\(\d+\);'
            r'((?:\s*animator\.(?:move|rotate)\([^;]+;)+\s*)'
            r'animator\.endKeyframe\(\);)'
            r'\s*animator\.setStaticKeyframe\((\d+)\);'
        )

        def expand(match):
            return (match[1] + "\nanimator.startKeyframe(" + match[3] + ");"
                    + match[2] + "animator.endKeyframe();")

        source, count = re.subn(pattern, expand, source)
        if count != holds or "animator.setStaticKeyframe(" in source:
            raise ValueError(f"unexpected static keyframes for {kind}")
    return source


def direct_cycles(source, parts):
    """Read literal, unweighted walk/swing/flap calls from the reviewed setupAnim."""
    setup = source.split("public void setupAnim(", 1)
    if len(setup) != 2:
        raise ValueError("missing setupAnim")
    body = setup[1].split("\n    public void setRotationAngle", 1)[0]
    constants = {
        name: float(value)
        for name, value in re.findall(
            r'\bfloat\s+(\w+)\s*=\s*(-?\d+(?:\.\d+)?)[Ff]?\s*;', body)
    }

    def numeric(expression):
        result = 1.0
        for factor in expression.split("*"):
            factor = factor.strip()
            sign = -1 if factor.startswith("-") else 1
            factor = factor.removeprefix("-")
            if factor in constants:
                value = constants[factor]
            elif re.fullmatch(r'\d+(?:\.\d+)?[Ff]?', factor):
                value = float(factor.rstrip("Ff"))
            else:
                raise ValueError(f"unsupported cycle factor {factor!r}")
            result *= sign * value
        if not math.isfinite(result):
            raise ValueError("nonfinite cycle")
        return result

    names = {part["name"] for part in parts}
    rows = []
    seen = set()
    for method, raw in re.findall(r'this\.(walk|swing|flap)\(([^();]+)\);', body):
        args = [field.strip() for field in raw.split(",")]
        if len(args) != 8:
            raise ValueError("unexpected model cycle")
        bone, speed, degree, invert, phase, bias, time, amount = args
        bone = bone.removeprefix("this.")
        if (time, amount) == ("limbSwing", "limbSwingAmount"):
            clock = "stride"
        elif time == "ageInTicks" and amount in ("1", "1F", "1.0F"):
            clock = "entity"
        else:
            # Land, glide and display blend weights need additional live inputs.
            continue
        if bone not in names or invert not in ("true", "false"):
            raise ValueError(f"unknown cycle bone or inversion: {bone}")
        axis = {"walk": "pitch", "swing": "yaw", "flap": "roll"}[method]
        key = bone, axis, clock
        if key in seen:
            raise ValueError(f"duplicate cycle channel {key}")
        seen.add(key)
        frequency = numeric(speed)
        amplitude = numeric(degree)
        weight = numeric(bias)
        offset = numeric(phase)
        inverted = invert == "true"
        if amplitude < 0:
            amplitude = -amplitude
            inverted = not inverted
            weight = -weight
        if not (0 <= frequency <= 32 and amplitude <= 16
                and abs(offset) <= 32 and abs(weight) <= 16):
            raise ValueError("cycle exceeds Companion limits")
        rows.append(dict(part=bone, axis=axis, clock=clock,
                         frequency=frequency, amplitude=amplitude, phase=offset,
                         bias=weight, inverted=inverted))
    return rows


def endpoint(data, source, parameter, pose, count, vector):
    """Read the additive five-tick progress targets. Blending follows Companion easing."""
    transforms = []
    names = {part["name"] for part in data["parts"]}
    pattern = (r'progress(Rotation|Position)Prev\((\w+),\s*'
               + re.escape(parameter) + r',\s*([^;]+?),\s*5F\);')
    for operation, part, values in re.findall(pattern, source):
        if part not in names:
            raise ValueError(f"missing pose bone {part}")
        transforms.append(dict(operation="rotate" if operation == "Rotation" else "move",
                               part=part, value=vector(values)))
    if len(transforms) != count or pose in data["keyframes"]:
        raise ValueError(f"unexpected {pose} target count")
    data["keyframes"][pose] = [{"ticks": 5, "transforms": transforms}]
    data.setdefault("hold_final_poses", []).append(pose)


def combine_shapes(data, shapes, poses):
    """Bake multiple extracted models into one texture coordinate system.

    Every reviewed shape has a geometry-free root at the same model origin.
    Scaling local pixels and UVs together preserves cube UV layout. A constant
    inverse scale on the root preserves the original dimensions from frame zero.
    """
    atlas = max(shape["texture_size"][0] for _, shape in shapes)
    parts, cycles, corrections = [], [], []
    roots = {}
    for role, shape in shapes:
        width, height = shape["texture_size"]
        if width != height or atlas % width or shape["keyframes"]:
            raise ValueError(f"unsupported source atlas or animation for {role}")
        factor = atlas // width
        prefix = role + "_"
        top = [p for p in shape["parts"] if "parent" not in p]
        if len(top) != 1 or top[0]["name"] != "root" or top[0]["cubes"]:
            raise ValueError(f"unsupported source root for {role}")
        roots[role] = prefix + "root"
        if factor != 1:
            corrections.append(dict(operation="scale", part=roots[role],
                                    value=[1 / factor] * 3))
        for part in shape["parts"]:
            part["name"] = prefix + part["name"]
            if "parent" in part:
                part["parent"] = prefix + part["parent"]
                part["pivot"] = [v * factor for v in part["pivot"]]
            for cube in part["cubes"]:
                for key in ("uv", "origin", "size"):
                    cube[key] = [v * factor for v in cube[key]]
                cube["inflate"] *= factor
            parts.append(part)
        for row in shape["cycles"]:
            cycles.append({**row, "part": prefix + row["part"]})
    if len(cycles) > 64 or len(roots) != len(shapes):
        raise ValueError("invalid combined aquatic rig")
    hidden = {}
    for label in data["variant_textures"]:
        selected = label.removesuffix("_spit")
        if selected not in roots:
            raise ValueError(f"unknown geometry variant {label}")
        hidden[label] = [root for role, root in roots.items() if role != selected]
    data.update(parts=parts, cycles=cycles, texture_size=[atlas, atlas],
                variant_hidden=hidden)
    if corrections:
        # Looping a single identical target applies its full value even at age zero.
        data["keyframes"] = {
            pose: [{"ticks": 1, "transforms": corrections}] for pose in poses
        }
        data["loop_poses"] = list(poses)


def bind_aquatic_rig(kind, data, source, extra_paths, checked_java, model_data, vector):
    spec = AQUATIC_RIGS[kind]
    if "scale" in spec:
        data["scale"] = spec["scale"]
    if "glow" in spec:
        glow = spec["glow"]
        texture = data["variant_textures"].pop(glow)
        data["materials"] = {
            glow: {"texture": texture, "mode": "emissive",
                   "parts": [p["name"] for p in data["parts"] if p["cubes"]]}
        }
    if kind == "frilled_shark":
        # Only the swimming branch is representable with unweighted stride channels.
        before, boundary, rest = source.partition("if(landProgress >= 5F){")
        land, alternate, swimming = rest.partition("}else{")
        if not boundary or not alternate or "chainWave" not in land:
            raise ValueError("unexpected Frilled Shark movement branches")
        cycle_source = before + swimming
    else:
        cycle_source = source
    data["cycles"] = direct_cycles(cycle_source, data["parts"])
    expected = {
        "cosmic_cod": 7, "triops": 11, "devils_hole_pupfish": 6,
        "flying_fish": 4, "frilled_shark": 5, "skelewag": 5,
        "sea_bear": 15, "blobfish": 4, "catfish": 7,
    }
    if len(data["cycles"]) != expected[kind]:
        raise ValueError(f"unexpected direct channel count for {kind}")
    if kind == "flying_fish":
        endpoint(data, source, "flyProgress", "glide", 6, vector)
        endpoint(data, source, "landProgress", "land", 1, vector)
    elif kind in ("triops", "devils_hole_pupfish", "frilled_shark", "skelewag"):
        count = {"triops": 1, "devils_hole_pupfish": 1,
                 "frilled_shark": 3, "skelewag": 2}[kind]
        endpoint(data, source, "landProgress", "land", count, vector)
    if "additional_models" in spec:
        shapes = [(spec["primary_role"], data)]
        for path, (role, cls, digest) in zip(
                extra_paths, spec["additional_models"], strict=True):
            text = checked_java(path, digest)
            shape = model_data(text, cls, ())
            shape["cycles"] = direct_cycles(text, shape["parts"])
            if len(shape["cycles"]) != (4 if kind == "blobfish" else 9):
                raise ValueError(f"unexpected channel count for {cls}")
            shapes.append((role, shape))
        combine_shapes(data, shapes, ("swim", "spit") if kind == "catfish" else ("swim",))
