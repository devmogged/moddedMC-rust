"""Reviewed 1.22.9 aerial rigs. Geometry and artwork remain external."""

import math
import re

REVISION = "4733c6f994a3aaa266168045c3dba7d69018d471"
SPECS = {'hummingbird': ('Hummingbird',
                 '3d2e3465f821c1107df86ba045cd7178a8b0d7f3',
                 '87e0198f482f02e367192b285c10e1fa231c9c25',
                 0.15,
                 0.75,
                 10,
                 8,
                 (('0', 'hummingbird_0', '0e3c3f2b4ab57eb6e02e714b5ebc847499fd6673'),
                  ('1', 'hummingbird_1', '62f4f1afa37da242365382494196fc20499f9a99'),
                  ('2', 'hummingbird_2', 'f9c652c06a9ca578d4e8542ca48feff89a9d09ec'))),
 'fly': ('Fly',
         'a6686ffe67d674d3b9347b7fe5ac5d243ae3886f',
         '5a0f8436030dee2b06a80ce31dc0f0b180fc5b8f',
         0.2,
         1.0,
         6,
         5,
         (('base', 'fly', '4f88cdaeaa6dfb7928a1aca09b7e1a8cdb1e38d9'),)),
 'sunbird': ('Sunbird',
             '85d29f4b7d2ba69813adbd3e655c81ead9bd1949',
             '42ccaf93449827e41c26c668d79eb0da007e5e91',
             0.5,
             1.0,
             17,
             18,
             (('base', 'sunbird', 'eaa9d7e9a5300361d4f10e4f3c57ec4dabddaad3'),
              ('@scorch', 'sunbird_glow', '53b31531f6c11d0242114caa7041a9a2c2f9bfd1'))),
 'blue_jay': ('BlueJay',
              'c30afbbeb0e7309aada006ab4ecb457e6536bc7f',
              '68db67e509c3d3e6b9efac5b540fb07a49a4214d',
              0.2,
              0.9,
              9,
              9,
              (('base', 'blue_jay', '976a3cced548509d34d124af93bf2cff585a6376'),
               ('@shiny', 'blue_jay_shiny', '9678b4f86b1ecfd7703f6090e61982f7faf22314'))),
 'seagull': ('Seagull',
             '9d799e41921977d27330cd155caf44d7a6af1b39',
             'e8e540f3cc000a565de419b56deec27bb2e6eae4',
             0.2,
             1.0,
             13,
             10,
             (('base', 'seagull', 'e1704710724f4a77ee17f7315162820138e9be17'),
              ('wingull', 'seagull_wingull', 'e161436acd1e32b1e440ae7cf43b4d225a4360c9'))),
 'bald_eagle': ('BaldEagle',
                'aa3ee20b175564831782de61b4094ba3b6b87744',
                '32fc203e029df09c03b84b5ee178c41493953acc',
                0.3,
                1.0,
                20,
                18,
                (('base', 'bald_eagle', '497c35866e679fee6ba1a38a3ef905c916145caf'),
                 ('@hooded', 'bald_eagle_hood', '3768607686600d16c4f4e0ec0c4c50cc02501394'))),
 'emu': ('Emu',
         '878912ecfbea4a82195bf4f7723c73019b2ca009',
         'd7238385cea92af51fd2f5e0a3be55b98746ad92',
         0.45,
         0.85,
         14,
         13,
         (('0', 'emu', '7a445ed7f5bb25f7484f1678423bbaba185684ac'),
          ('1', 'emu_blue', '3faa7913f36f004b333129b38504874d7f76dee4'),
          ('2', 'emu_blonde', 'a925a850abf3ad3c61abd2f02a98711ace0ebabf'),
          ('baby', 'emu_baby', '54242f87ba5a9904b41756aee0d964324329473a'),
          ('baby_blonde', 'emu_baby_blonde', '0e2499f812a332d59de9e11e73a42dd365d0c65f'))),
 'crimson_mosquito': ('CrimsonMosquito',
                      '3dbd93d92268701e5a4cb9319a25941b084b3c6d',
                      'c6f641d7190461ee41e8e6d4a90157cd2a729132',
                      0.6,
                      1.2,
                      17,
                      14,
                      (('base', 'crimson_mosquito', 'f85feb9f91212f9264cf954aa201e786f05c0133'),
                       ('blue', 'crimson_mosquito_blue', '5c650e5baf4fe355093a7df6faa3baf926c62688'),
                       ('fly', 'crimson_mosquito_fly', '6f1a58e17272de2c215e1ae227f31e7c3fe7949f'),
                       ('fly_blue',
                        'crimson_mosquito_fly_blue',
                        '5c503b6d116539f906d506d3d44dac2fb6d6646e'),
                       ('@blood', 'crimson_mosquito_blood', '16d91d3eb7f8bf7d71089c40a13616012cb7dee2'),
                       ('@blood_blue',
                        'crimson_mosquito_blood_blue',
                        'c64c20ae392c6fff1fb805db4ae5e5f726e13d9e'))),
 'potoo': ('Potoo',
           '7b936a0002a5286a6d4164d19574f937b2d364f4',
           '076f78f79b632ec6b3bc10632823a6e6a0d65638',
           0.35,
           1.0,
           12,
           13,
           (('base', 'potoo', '0b4b98d09fd5ebdef6a14af0186463e6855a55f3'),)),
 'shoebill': ('Shoebill',
              'ab7f7623481155aabaaa55c29e32ab0df1b674b3',
              'ad6ccdd7558f883b443c81ab968202b9cf2f58f3',
              0.3,
              1.0,
              18,
              17,
              (('base', 'shoebill', '0402db528e07354d6f8fb7c09d9cf8f9108a632e'),)),
 'soul_vulture': ('SoulVulture',
                  'e52b01094706a4f22b17515ed8afc29b3ad3b500',
                  'f62eb8618027eaf1c7ebc6db53a2f49507a3fbb3',
                  0.3,
                  1.0,
                  11,
                  15,
                  (('base', 'soul_vulture/soul_vulture', '517c7a194de7b1d735cc4ce63c9a8b187600a1f9'),
                   ('@glow',
                    'soul_vulture/soul_vulture_glow',
                    '3a0472211842f7b2741b54a4b81581f4cd700a1d'),
                   ('@flame0',
                    'soul_vulture/soul_vulture_flames_0',
                    '87fff7bd43c9a04290ed2dd6dbba9aa1e29b4cdc'),
                   ('@flame1',
                    'soul_vulture/soul_vulture_flames_1',
                    '7e7c921808d420207be0360988db3952fe5e0912'),
                   ('@flame2',
                    'soul_vulture/soul_vulture_flames_2',
                    'e1a6d7f3b43d49ee192cdd2d845b04d99ad7f0cf'))),
 'sugar_glider': ('SugarGlider',
                  'ee55d0e1fc84fd78d2b56796bf333e0d55baa979',
                  '58a9f361e0e09985f1bc0cabcd9dd1bc98d5f40e',
                  0.35,
                  1.0,
                  10,
                  10,
                  (('base', 'sugar_glider', 'e6871cb3cff8dfb5245806a360a1b409e157da53'),))}
LAYERS = {'crimson_mosquito': ('LayerCrimsonMosquitoBlood', '5f24157105b0e2edbc7ba4b3e59fd701afa4424d'),
 'soul_vulture': ('LayerSoulVultureGlow', '4278c657aed383f4c796c9d764ee0cad3c5468dd')}

AERIAL_RIGS = {
    kind: {
        "class": cls,
        "model": model,
        "renderer": renderer,
        "shadow": shadow,
        "scale": scale,
        "shape": (parts, cubes),
        "textures": textures,
    }
    for kind, (cls, model, renderer, shadow, scale, parts, cubes, textures)
    in SPECS.items()
}


def register(source, variants, legacy):
    overlap = set(AERIAL_RIGS) & (set(source) | set(variants) | set(legacy))
    if overlap:
        raise ValueError(f"Conflicting aerial rig registration: {sorted(overlap)}")
    source.update(AERIAL_RIGS)
    variants.update(AERIAL_RIGS)


def verify_layer(kind, renderer, checked_java):
    if kind in LAYERS:
        name, digest = LAYERS[kind]
        checked_java(renderer.parent / "layer" / f"{name}.java", digest)


def normalize(kind, text):
    # Only invoked after the stager verifies the exact original Java blob.
    if kind == "blue_jay":
        if text.count("setRotateAngle(") < 5:
            raise ValueError("Unexpected Blue Jay angle helper")
        text = text.replace("setRotateAngle(", "setRotationAngle(")
    if kind == "shoebill":
        text, count = re.subn(
            r'\b(\w+) = new AdvancedModelBox\(this\);',
            r'\1 = new AdvancedModelBox(this, "\1");',
            text,
        )
        if count != 18 or text.count("animator = new ModelAnimator();") != 1:
            raise ValueError("Unexpected Shoebill constructor")
        text = text.replace(
            "animator = new ModelAnimator();",
            "animator = ModelAnimator.create();",
        )
    if kind == "soul_vulture":
        # The Java field owns the left leg. Its debug label repeats leftWing.
        old = 'leftLeg = new AdvancedModelBox(this, "leftWing");'
        if text.count(old) != 1:
            raise ValueError("Unexpected Soul Vulture joint identity")
        text = text.replace(old, 'leftLeg = new AdvancedModelBox(this, "leftLeg");')
    if kind == "bald_eagle":
        scale = "hood.setScale(1.1F, 1.1F, 1.1F);"
        uv = "hood_tie.setTextureOffset(40, -4)"
        if text.count(scale) != 1 or text.count(uv) != 1:
            raise ValueError("Unexpected eagle hood construction")
        # Restore the signed UV after common extraction. The hood scale is
        # supplied by a constant scale transform on the hooded pose/sample.
        text = text.replace(scale, "").replace(
            uv, "hood_tie.setTextureOffset(40, 0)"
        )
    if kind in {"emu", "shoebill"}:
        # Citadel's static frame holds the previous transform. Empty reset
        # frames would interpolate back toward the bind pose.
        pat = re.compile(
            r"animator\.startKeyframe\((\d+)\);"
            r"((?:(?!animator\.endKeyframe\(\);).)*)"
            r"animator\.endKeyframe\(\);"
            r"\s*animator\.setStaticKeyframe\((\d+)\);",
            re.S,
        )

        def hold(m):
            body = m[2]
            return (
                f"animator.startKeyframe({m[1]});{body}animator.endKeyframe();\n"
                f"animator.startKeyframe({m[3]});{body}animator.endKeyframe();"
            )

        text, count = pat.subn(hold, text)
        expected = 5 if kind == "emu" else 1
        if count != expected or "animator.setStaticKeyframe(" in text:
            raise ValueError(f"Unexpected held frames for {kind}")
    return text


def transform(part, op, x=0, y=0, z=0):
    values = [float(x), float(y), float(z)]
    if not all(math.isfinite(x) for x in values):
        raise ValueError("Nonfinite aerial transform")
    return {"part": part, "operation": op, "value": values}


def rotate(part, x=0, y=0, z=0):
    return transform(part, "rotate", *(math.radians(v) for v in (x, y, z)))


def move(part, x=0, y=0, z=0):
    return transform(part, "move", x, y, z)


def scale(part, x, y=None, z=None):
    return transform(part, "scale", x, x if y is None else y, x if z is None else z)


def frame(ticks, transforms):
    return {"ticks": ticks, "transforms": transforms}


def hold(data, pose, values, ticks=5):
    if pose in data["keyframes"]:
        raise ValueError(f"Duplicate pose {pose}")
    data["keyframes"][pose] = [frame(ticks, values)]
    data.setdefault("hold_final_poses", []).append(pose)


def loop(data, pose, ticks, sample):
    if pose in data["keyframes"]:
        raise ValueError(f"Duplicate loop {pose}")
    # The companion starts a loop from its final sample. Emit t=1..N.
    data["keyframes"][pose] = [
        frame(1, sample(t)) for t in range(1, ticks + 1)
    ]
    data.setdefault("loop_poses", []).append(pose)


def cycle(part, axis, clock, speed, amplitude, phase=0, bias=0, invert=False):
    return {
        "part": part, "axis": axis, "clock": clock,
        "frequency": speed, "amplitude": amplitude,
        "phase": phase, "bias": bias, "inverted": invert,
    }


def entity(part, axis, speed, amplitude, phase=0, bias=0, invert=False):
    return cycle(part, axis, "entity", speed, amplitude, phase, bias, invert)


def stride(part, axis, speed, amplitude, phase=0, bias=0, invert=False):
    return cycle(part, axis, "stride", speed, amplitude, phase, bias, invert)


def osc(part, axis, t, speed, amplitude, phase=0, bias=0, invert=False):
    angle = amplitude * math.cos(t * speed + phase) + bias
    values = [0., 0., 0.]
    values[axis] = -angle if invert else angle
    return transform(part, "rotate", *values)


def bob(part, t, speed, amplitude, bounce):
    s = math.sin(t * speed) * amplitude
    return move(part, 0, -abs(s) if bounce else s - amplitude, 0)


def progress(text, keys):
    # Extract only explicitly reviewed full-progress local offsets. No Java
    # is executed, and no expression evaluator is accepted.
    out = []
    seen = set()
    pattern = re.compile(
        r"progress(Rotation|Position)Prev\((\w+),\s*"
        r"([A-Za-z0-9_]+),\s*([^;]+)\);"
    )
    for mode, part, key, args in pattern.findall(text):
        if key not in keys:
            continue
        seen.add(key)
        fields = [v.strip() for v in args.split(",")]
        if len(fields) != 4:
            raise ValueError(f"Unsupported progress arguments for {part}")

        def numeric(raw):
            rad = re.fullmatch(r"(-?)Maths\.rad\((-?[\d.]+[Ff]?)\)", raw)
            if rad:
                value = math.radians(float(rad[2].rstrip("Ff")))
                return -value if rad[1] else value
            if not re.fullmatch(r"-?[\d.]+[Ff]?", raw):
                raise ValueError(f"Unsupported progress value {raw}")
            return float(raw.rstrip("Ff"))

        values = [numeric(v) for v in fields[:3]]
        if numeric(fields[3]) <= 0:
            raise ValueError("Invalid progress divisor")
        out.append(transform(part, "rotate" if mode == "Rotation" else "move", *values))
    if seen != set(keys):
        raise ValueError(f"Missing progress channels: {set(keys) - seen}")
    return out


def hummingbird(d, text):
    flight = progress(text, {"flyProgress"})
    zoom = progress(text, {"zoomProgress"})
    sip = progress(text, {"sipProgress"})
    hold(d, "hover", flight)
    hold(d, "zoom", flight + zoom)
    hold(d, "sip", flight + sip)
    hold(d, "zoom_sip", flight + zoom + sip)
    d["cycles"] = [
        entity("wingL", "roll", 2.3, 1.84),
        entity("wingR", "roll", 2.3, 1.84, invert=True),
        entity("wingL", "pitch", 2.3, .8, 0, -.4),
        entity("wingR", "pitch", 2.3, .8, 0, -.4),
        entity("body", "pitch", .3, .04, 0, .1),
        entity("tail", "pitch", .3, .08, 1, .1),
        entity("head", "pitch", .3, .04, 2, .1, True),
        entity("body", "bounce_y", .3, .24),
    ]


def fly(d, text):
    d["cycles"] = [
        entity("mouth", "pitch", .28, .08, -1, .2),
        entity("mouth", "roll", .28, .04, -2),
    ]
    hold(d, "rest", [
        rotate("left_wing", z=-35), rotate("right_wing", z=35),
    ], 1)

    def airborne(t):
        return [
            osc("left_wing", 2, t, 1.82, .8, 0, .2, True),
            osc("right_wing", 2, t, 1.82, .8, 0, .2),
            osc("legs", 0, t, .28, .16, 1, .2),
        ]

    # 13 wing periods and two leg periods.
    loop(d, "fly", 45, airborne)


def sunbird(d, text):
    d["cycles"] = [
        entity("right_wing", "roll", .2, .6),
        entity("left_wing", "roll", .2, .6, invert=True),
        entity("right_wing2", "roll", .2, .6, -1.2),
        entity("left_wing2", "roll", .2, .6, -1.2, 0, True),
        entity("tail1", "yaw", .2, .06, 1),
        stride("tail1", "pitch", .2, .12, 1),
        stride("left_leg", "pitch", .2, .12, 3),
        stride("right_leg", "pitch", .2, .12, 3),
    ]


def blue_jay(d, text):
    d["cycles"] = [
        entity("tail", "pitch", .1, .1, 1),
        entity("crest", "pitch", .1, .1, 2),
        entity("head", "bounce_y", .1, .15),
        stride("body", "bounce_y", .95, .78),
        stride("rightLeg", "pitch", .95, 1.11, 0, .2),
        stride("leftLeg", "pitch", .95, 1.11, 0, .2, True),
        stride("head", "pitch", .95, .12, 2, -.01),
        stride("tail", "pitch", .95, .3, 1),
    ]
    base = progress(text, {"flyProgress", "flapAmount"})
    base += [scale("leftWing", 1.5), scale("rightWing", 1.5)]

    def flying(t):
        return base + [
            osc("leftWing", 2, t, .6, 1., -1, 0, True),
            osc("rightWing", 2, t, .6, 1., -1),
            osc("leftWing", 1, t, .6, .4),
            osc("rightWing", 1, t, .6, .4),
            osc("leftWing", 0, t, .6, .4, 1),
            osc("rightWing", 0, t, .6, .4, 1),
            osc("tail", 0, t, .6, .06, -3, -.1),
            bob("body", t, .6, 2., False),
            bob("head", t, .6, -1.2, False),
        ]

    loop(d, "fly", 21, flying)
    bite = progress(text, {"biteProgress"})
    d["keyframes"]["attack"] = [frame(3, bite), frame(3, [])]

    def singing(t):
        return [
            osc("head", 2, t, .4, .4, 1),
            osc("crest", 0, t, .4, .3, 1, .1),
            osc("head", 1, t, .4, .4, 2),
            move("head", 0, 0, math.sin(-.4*t - 1)),
        ]

    loop(d, "sing", 47, singing)


def seagull(d, text):
    d["cycles"] = [
        entity("tail", "yaw", .1, .1, 1),
        entity("head", "bounce_y", .05, .15),
        stride("body", "bounce_y", .8, .78),
        stride("right_leg", "pitch", .8, 1.11, 0, .2),
        stride("left_leg", "pitch", .8, 1.11, 0, .2, True),
        stride("head", "pitch", .8, .24, 2, -.01),
        stride("tail", "roll", .8, .3, 1),
    ]
    base = progress(text, {"flyProgress"})

    def flying(t):
        return base + [
            osc("left_wing", 2, t, .6, 1., 0, 0, True),
            osc("right_wing", 2, t, .6, 1.),
            bob("body", t, .3, 2., True),
            osc("head", 0, t, .6, .08, 2, -.1, True),
            osc("tail", 0, t, .6, .12, 3, .1, True),
            osc("right_leg", 0, t, .6, .1, 0, -.2),
            osc("left_leg", 0, t, .6, .1, 0, .2, True),
        ]

    loop(d, "fly", 21, flying)
    bite = progress(text, {"biteProgress"})
    d["keyframes"]["attack"] = [frame(3, bite), frame(3, [])]


def bald_eagle(d, text):
    d["cycles"] = [
        entity("head", "pitch", .07, .1, -1, .05),
        entity("tail", "pitch", .07, .1, 1, .05),
        stride("body", "bounce_y", .5, .65),
        stride("legL", "pitch", .5, .925, 0, .2),
        stride("legR", "pitch", .5, .925, 0, .2, True),
        stride("footL", "pitch", .5, .2, 2, .2, True),
        stride("footR", "pitch", .5, .2, 2, .2),
        stride("head", "pitch", .5, .15, 1, -.2),
        stride("tail", "roll", .5, .1, 1),
        stride("body", "roll", .5, .1),
    ]
    by_name = {p["name"]: p for p in d["parts"]}
    tie = by_name["hood_tie"]["cubes"]
    if len(tie) != 1 or tie[0]["uv"] != [40, 0]:
        raise ValueError("Unexpected eagle tie UV")
    tie[0]["uv"] = [40, -4]
    base = progress(text, {"flyProgress"})
    feet = progress(text, {"flyFeetProgress"})
    tackle = progress(text, {"tackleProgress"})
    hold(d, "perch", progress(text, {"perchProgress"}))

    def flight(t, legs):
        return base + legs + [
            bob("body", t, .2, 1.6, True),
            osc("wingL", 1, t, .4, .6, 0, 0, True),
            osc("wingR", 1, t, .4, .6),
        ]

    loop(d, "flying", 47, lambda t: flight(t, feet))
    loop(d, "tackle", 47, lambda t: flight(t, tackle))
    d["keyframes"]["attack"] = [
        frame(5, [rotate("head", 140)]), frame(5, []),
    ]


def emu(d, text):
    expected = {
        "dodge_right": 10, "dodge_left": 10, "puzzled": 29,
        "peck_ground": 25, "scratch": 20,
    }
    actual = {
        name: sum(f["ticks"] for f in frames)
        for name, frames in d["keyframes"].items()
    }
    if actual != expected:
        raise ValueError(f"Unexpected Emu timelines: {actual}")
    d["cycles"] = [
        entity("neck1", "pitch", .05, .1, 0, -.1),
        entity("neck2", "pitch", .05, .1, 1, .15, True),
        entity("head", "pitch", .05, .1, 1, .25),
        entity("tail", "pitch", .05, .1, 2, -.05),
        stride("leg_right", "pitch", .4, .8),
        stride("leg_left", "pitch", .4, .8, invert=True),
        stride("foot_right", "pitch", .4, .6, 2, .2),
        stride("foot_left", "pitch", .4, .6, 2, .2, True),
        stride("neck1", "pitch", .4, .4, 1, math.radians(120)),
        stride("neck2", "pitch", .4, .32, 1.3, math.radians(60), True),
        stride("head", "pitch", .4, .1, 1.3, 0, True),
        stride("headPivot", "pitch", .4, 0, 0, math.radians(-50)),
        stride("tail", "pitch", .4, .16, 1.3, -.4, True),
        stride("body", "bounce_y", .4, 5.6),
        stride("body", "roll", .4, .28, 0, 0, True),
        stride("leg_left", "roll", .4, .28),
        stride("leg_right", "roll", .4, .28),
        stride("neck1", "roll", .4, .32, 3, 0, True),
        stride("neck2", "roll", .4, .16, 3.2, 0, True),
        stride("tail", "yaw", .4, .32, 1),
    ]


def crimson_mosquito(d, text):
    d["cycles"] = [
        entity("antennaL", "pitch", .5, .075, 0, .1),
        entity("antennaR", "pitch", .5, .075, 0, .1),
    ]
    folded = [rotate("wingR", 30, 70), rotate("wingL", 30, -70)]
    hold(d, "rest", folded, 1)
    base = progress(text, {"flyProgress"})

    def flight(t):
        out = base + [
            osc("wingL", 2, t, 1.65, .5, 0, .2, True),
            osc("wingR", 2, t, 1.65, .5, 0, .2),
            bob("body", t, .25, 2.5, False),
            osc("tail", 0, t, .5, .075, 0, -.1),
        ]
        for index, phase in ((1, 1), (2, 2), (3, 2)):
            out.append(osc(f"legL{index}", 2, t, .5, .25, phase, .1, True))
            out.append(osc(f"legR{index}", 2, t, .5, .25, phase, .1))
        return out

    loop(d, "fly", 126, flight)

    def feeding(t):
        out = folded + [
            rotate("body", -90, 180),
            rotate("head", 40),
            rotate("mouth", 10),
            scale("mouth", 1, .85 + math.sin(t)*.15, 1),
        ]
        for index in (1, 2, 3):
            out += [
                rotate(f"legR{index}", z=-50),
                rotate(f"legL{index}", z=50),
            ]
        return out

    loop(d, "feeding", 44, feeding)


def potoo(d, text):
    d["cycles"] = [stride("body", "roll", 1.6, .16, 0, 0, True)]
    # The constructor tail is the perched pose.
    hold(d, "ground", [rotate("tail", 85)])
    hold(d, "perch", [rotate("tail", 0)])
    hold(d, "sleep", [rotate("tail", 0)])
    base = progress(text, {"flyProgress"}) + [rotate("tail", 85)]

    def flight(t):
        return base + [
            bob("body", t, .4, .8, True),
            osc("right_wing", 1, t, .8, 1., 0, 0, True),
            osc("left_wing", 1, t, .8, 1.),
        ]

    loop(d, "fly", 55, flight)


def shoebill(d, text):
    actual = {
        pose: sum(x["ticks"] for x in frames)
        for pose, frames in d["keyframes"].items()
    }
    if actual != {"fish": 28, "beakshake": 20, "attack": 15}:
        raise ValueError(f"Unexpected Shoebill timelines: {actual}")
    d["cycles"] = [
        # cos(-.05*t + 2) == cos(.05*t - 2)
        entity("head", "pitch", .05, .04, -2),
        entity("tail", "roll", .1, .1, 0, 0, True),
        stride("rightLeg", "pitch", .7, .74),
        stride("leftLeg", "pitch", .7, .74, 0, 0, True),
        stride("rightFoot", "pitch", .7, .74, 0, 0, True),
        stride("leftFoot", "pitch", .7, .74),
        stride("head", "pitch", .7, .34, 2, 0, True),
        stride("tail", "pitch", .35, .06, -2, .2, True),
    ]
    base = progress(text, {"flyProgress"})

    def flying(t):
        return base + [
            osc("rightWing", 2, t, .4, 1., 0, 0, True),
            osc("leftWing", 2, t, .4, 1.),
            osc("head", 0, t, .4, .17, 0, 0, True),
            bob("body", t, .12, .8, True),
        ]

    loop(d, "flying", 157, flying)


def soul_vulture(d, text):
    d["cycles"] = [
        entity("heart", "pitch", .1, .1, 2),
        entity("neck", "pitch", .1, .1),
        entity("head", "pitch", .1, .1, -1, .2),
        stride("body", "pitch", .7, .2, 2),
        stride("neck", "pitch", .7, .16, 1, 0, True),
        stride("rightWing", "yaw", .7, .16, 1, .2, True),
        stride("leftWing", "yaw", .7, .16, 1, .2),
        stride("rightLeg", "pitch", .7, .74),
        stride("leftLeg", "pitch", .7, .74, 0, 0, True),
    ]
    base = progress(text, {"flyProgress"})
    tackle = progress(text, {"tackleProgress"})

    def flying(t, attack):
        return base + attack + [
            bob("body", t, .2, 1.6, True),
            osc("neck", 0, t, .4, .1),
            osc("head", 0, t, .4, .2, 0, -.1, True),
            osc("rightWing", 2, t, .4, 1., 0, 0, True),
            osc("leftWing", 2, t, .4, 1.),
        ]

    loop(d, "flying", 47, lambda t: flying(t, []))
    loop(d, "tackling", 47, lambda t: flying(t, tackle))


def sugar_glider(d, text):
    d["cycles"] = [
        entity("rightEar", "roll", .1, .25, 0, -.05),
        entity("leftEar", "roll", .1, .25, 0, -.05, True),
        stride("leftArm", "yaw", .9, .5, 1.5, -.2),
        stride("rightArm", "yaw", .9, .5, 1.5, -.2),
        stride("leftLeg", "yaw", .9, .5, 1.5, -.2, True),
        stride("rightLeg", "yaw", .9, .5, 1.5, -.2, True),
        stride("tail", "yaw", .9, .5, 0, 0, True),
        stride("head", "bounce_y", .45, .5),
    ]
    base = progress(text, {"glideProgress"})
    forage = progress(text, {"forageProgress"})
    hold(d, "sitting", progress(text, {"sitProgress"}))

    def glide(t):
        return base + [
            osc("leftArm", 2, t, 1.3, .06, 0, -.05, True),
            osc("leftLeg", 2, t, 1.3, .06, 0, -.05, True),
            osc("rightArm", 2, t, 1.3, .06, 0, .05),
            osc("rightLeg", 2, t, 1.3, .06, 0, .05),
            osc("head", 1, t, .26, .24),
            osc("body", 1, t, .26, .24, 1, 0, True),
            osc("tail", 1, t, .26, .6, -1, 0, True),
        ]

    loop(d, "glide", 97, glide)
    loop(d, "forage", 88, lambda t: forage + [
        bob("head", t, 1., .6, False),
        osc("head", 1, t, .5, .6, -1, 0, True),
    ])


BINDERS = {
    "hummingbird": hummingbird,
    "fly": fly,
    "sunbird": sunbird,
    "blue_jay": blue_jay,
    "seagull": seagull,
    "bald_eagle": bald_eagle,
    "emu": emu,
    "crimson_mosquito": crimson_mosquito,
    "potoo": potoo,
    "shoebill": shoebill,
    "soul_vulture": soul_vulture,
    "sugar_glider": sugar_glider,
}


def validate(kind, d):
    spec = AERIAL_RIGS[kind]
    parts = d["parts"]
    names = {p["name"] for p in parts}
    if len(names) != len(parts):
        raise ValueError("Duplicate aerial joint")
    if (len(parts), sum(len(p["cubes"]) for p in parts)) != spec["shape"]:
        raise ValueError(f"Wrong shape for {kind}")
    if [p["name"] for p in parts if "parent" not in p] != ["root"]:
        raise ValueError(f"Wrong root for {kind}")
    if any(p.get("parent", "root") not in names for p in parts):
        raise ValueError("Missing parent")
    if len(d["textures"]) != len(spec["textures"]):
        raise ValueError("Incomplete textures")
    for key in ("variant_textures", "overlay_textures"):
        if not set(d.get(key, {}).values()) <= set(d["textures"]):
            raise ValueError("Unlisted texture")
    seen = set()
    cycles = d.get("cycles", [])
    if not cycles or len(cycles) > 64:
        raise ValueError("Invalid cycle count")
    for row in cycles:
        key = row["part"], row["axis"], row["clock"]
        if key in seen or key[0] not in names:
            raise ValueError(f"Unknown or duplicate channel {key}")
        seen.add(key)
        if key[1] not in {"pitch", "yaw", "roll", "bounce_y"}:
            raise ValueError("Invalid cycle axis")
        if key[2] not in {"entity", "stride"}:
            raise ValueError("Invalid cycle clock")
        if not 0 <= row["frequency"] <= 32 or not 0 <= row["amplitude"] <= 16:
            raise ValueError("Cycle out of range")
        if not -32 <= row["phase"] <= 32 or not -16 <= row["bias"] <= 16:
            raise ValueError("Cycle bias or phase out of range")
        if key[1] == "bounce_y" and (
            row["inverted"] or row["phase"] or row["bias"]
        ):
            raise ValueError("Invalid bounce")
    held = set(d.get("hold_final_poses", []))
    loops = set(d.get("loop_poses", []))
    if held & loops or not (held | loops) <= d["keyframes"].keys():
        raise ValueError("Invalid pose ownership")
    for pose, frames in d["keyframes"].items():
        if not frames or sum(f["ticks"] for f in frames) > 12000:
            raise ValueError(f"Invalid timeline {pose}")
        for f in frames:
            if not 1 <= f["ticks"] <= 1200 or len(f["transforms"]) > 1024:
                raise ValueError(f"Invalid frame {pose}")
            scaled = set()
            for tr in f["transforms"]:
                if tr["part"] not in names:
                    raise ValueError(f"Missing animation bone {tr['part']}")
                if tr["operation"] not in {"move", "rotate", "scale"}:
                    raise ValueError("Unknown transform")
                if len(tr["value"]) != 3 or not all(
                    math.isfinite(v) for v in tr["value"]
                ):
                    raise ValueError("Bad transform vector")
                if tr["operation"] == "scale":
                    if tr["part"] in scaled or not all(
                        0 <= v <= 16 for v in tr["value"]
                    ):
                        raise ValueError("Bad scale")
                    scaled.add(tr["part"])
    return d


def apply(kind, d, text):
    spec = AERIAL_RIGS[kind]
    d["shadow_radius"] = spec["shadow"]
    d["scale"] = spec["scale"]
    roles = {
        key: texture for (key, _, _), texture
        in zip(spec["textures"], d["textures"], strict=True)
    }
    d.pop("variant_textures", None)
    variants = {
        key: value for key, value in roles.items()
        if not key.startswith("@") and key != "base"
    }
    if variants:
        d["variant_textures"] = variants
    overlays = {
        key[1:]: value for key, value in roles.items()
        if key.startswith("@") and key != "@glow"
    }
    if overlays:
        d["overlay_textures"] = overlays
        d["overlay_mode"] = "translucent"
    if kind == "soul_vulture":
        d["materials"] = {
            "glow": {
                "texture": roles["@glow"],
                "mode": "emissive",
                "parts": [p["name"] for p in d["parts"]],
            }
        }
    baby_heads = {
        "hummingbird": 1.75, "blue_jay": 1.35, "seagull": 1.45,
        "bald_eagle": 1.35, "emu": 1.5, "sugar_glider": 1.35,
    }
    if kind in baby_heads:
        d["baby_bone_scales"] = {"head": [baby_heads[kind]] * 3}
    if kind == "potoo":
        d["baby_bone_scales"] = {
            "left_eye": [1.25] * 3, "right_eye": [1.25] * 3,
        }
    BINDERS[kind](d, text)
    return validate(kind, d)
