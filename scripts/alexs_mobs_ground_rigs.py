"""Reviewed 1.22.9 Model*.setupAnim ground channels, commit 4733c6f9.

Geometry always comes from the verified constructor in the staging importer.
Only selected constant-factor Citadel calls are interpreted here.
"""
import math
import re


GROUND_RIGS = {'straddler': {'class': 'Straddler',
               'model': 'bed9fa7fa96767cce1903cbd0ce7a878cf66d35f',
               'renderer': 'ed09582973024b0fc3c7079ddcd5b25c2b1cb02f',
               'shadow': 0.6,
               'scale': 1.2,
               'textures': (('base', 'straddler', '42db908d326609ba444171914977a3fb3d31c6b9'),)},
 'stradpole': {'class': 'Stradpole',
               'model': '41c3585aa47a0380a953b1a90fd052d5e398c7e7',
               'renderer': 'ea16b19fbcde54bc996345be672416fe157a3a23',
               'shadow': 0.25,
               'scale': 1.0,
               'textures': (('base', 'stradpole', 'a4a7efc64386aab82479b700a6bdeecd25b3e4c1'),)},
 'cockroach': {'class': 'Cockroach',
               'model': '069bf5e5ba455844f7f606064e6555a9dcf46d55',
               'renderer': '021010cc7b23e9ce9bdb05e1cbf3a1d6e93cc86c',
               'shadow': 0.3,
               'scale': 0.85,
               'textures': (('base', 'cockroach', '8824853e99155ada9d9703831d7af2f3c84589b2'),)},
 'crow': {'class': 'Crow',
          'model': 'e86616f0252ecc304eb495bb3c64e7c8713e1214',
          'renderer': '6235c0407edf27ceed553787d1296f92fb1b03bd',
          'shadow': 0.2,
          'scale': 1.0,
          'textures': (('base', 'crow', 'b55849e76a7185effb967ce7d042b5f5929321c9'),)},
 'toucan': {'class': 'Toucan',
            'model': '2a824e8aef90ac3a313d17bedcbc89d5c38c9e3e',
            'renderer': '02967d2979f355bd9200c7dac4fb0431a31ea294',
            'shadow': 0.2,
            'scale': 0.9,
            'textures': (('0', 'toucan/toucan_0', '8071f46a01c865ceeaf21a37194da03004250d82'),
                         ('1', 'toucan/toucan_1', '4ff5e05e14692fc7c7db319c2c01cff6beee5108'),
                         ('2', 'toucan/toucan_2', 'cc480e8dc4be031894871cacd110ccd73c1b2188'),
                         ('3', 'toucan/toucan_3', 'cbebf97614dca146ceba1371a4c061651d5dc474'),
                         ('gold', 'toucan/toucan_gold', '768033cc766b4a65f820b37520969801ddc386b0'),
                         ('sam', 'toucan/toucan_sam', 'dfca938f6050032f1e7ae41de363f068133ee374'))},
 'rocky_roller': {'class': 'RockyRoller',
                  'model': '17a59dc20465cbf88643ae94c2d858d158fee7aa',
                  'renderer': '02b9824bf5e3b3faef11b97e884a02d153c2d7ab',
                  'shadow': 0.7,
                  'scale': 1.0,
                  'textures': (('base', 'rocky_roller', '2d9616b88538ce2223cd8330e5971af3f7ae8802'),
                               ('angry',
                                'rocky_roller_angry',
                                'a25c189f30b7a87b8821c2cef9a380d101aaa12b'),
                               ('rolling',
                                'rocky_roller_rolling',
                                '24372c18e9c30ae7bbcb415da16b92e5da7f2f82'))},
 'maned_wolf': {'class': 'ManedWolf',
                'model': 'ea1fbb0cda6c35c9d3552dbb48756e9f942ae695',
                'renderer': '3eae0616a16850363e97b0a68241accede240429',
                'shadow': 0.45,
                'scale': 0.85,
                'textures': (('base', 'maned_wolf', '04b541dfc894f69793aad74002e1ad642bc84619'),
                             ('ender',
                              'maned_wolf_ender',
                              '4f84edfda143eea0f981d2a32e55cfb28ccdcc62'))},
 'skunk': {'class': 'Skunk',
           'model': 'c32e140c6967ccb80d5be595cfa22e248a8ba1f9',
           'renderer': 'd43a14a0b61aaa0025e79c3879cbb1003a8d6ac5',
           'shadow': 0.45,
           'scale': 1.0,
           'textures': (('base', 'skunk', 'fea178ec5f7d4b0d585fb759509f812f2e11d2c7'),)}}


# Expected entity/stride counts after folding additive pitch biases.
COUNTS = {
    "straddler": (5, 7),
    "stradpole": (2, 3),
    "cockroach": (5, 7),
    "crow": (2, 6),
    "toucan": (2, 6),
    "rocky_roller": (5, 6),
    "maned_wolf": (3, 7),
    "skunk": (1, 15),
}


def _literal(value):
    value = value.strip()
    if not re.fullmatch(r"-?(?:\d+(?:\.\d*)?|\.\d+)[Ff]?", value):
        raise ValueError(f"unsupported cycle literal {value!r}")
    result = float(value.rstrip("Ff"))
    if not math.isfinite(result):
        raise ValueError("nonfinite cycle literal")
    return result


def _product(text, constants):
    result = 1.
    for token in text.split("*"):
        token = token.strip()
        result *= constants[token] if token in constants else _literal(token)
    return result


def _cycles(kind, model, parts):
    body = model.split("public void setupAnim(", 1)[1]
    constants = {
        key: _literal(value)
        for key, value in re.findall(
            r"float\s+((?:idle|walk)(?:Speed|Degree))\s*=\s*([^;]+);",
            body,
        )
    }
    if len(constants) != 4:
        raise ValueError(f"{kind}: missing reviewed motion constants")
    names = {part["name"] for part in parts}
    channels = {}

    def insert(part, axis, clock, frequency, amplitude, phase, bias, inverted):
        key = part, axis, clock
        if part not in names or key in channels:
            raise ValueError(f"{kind}: invalid or duplicate motion channel {key}")
        if amplitude < 0:
            amplitude, bias, inverted = -amplitude, -bias, not inverted
        if not (0 <= frequency <= 32 and 0 <= amplitude <= 16
                and abs(phase) <= 32 and abs(bias) <= 16):
            raise ValueError(f"{kind}: out-of-range motion channel {key}")
        channels[key] = dict(part=part, axis=axis, clock=clock,
                             frequency=frequency, amplitude=amplitude,
                             phase=phase, bias=bias, inverted=inverted)

    for operation, args in re.findall(
            r"this\.(walk|swing|flap|bob)\(([^();]+)\);", body):
        fields = [item.strip() for item in args.split(",")]
        part, speed, degree, flag = fields[:4]
        # Exclude flight, dance, spray, shake and progress-dependent calls.
        # The reviewed ordinary branches use only these named speed factors.
        if not re.match(r"^(?:idle|walk)Speed(?:\s*\*|$)", speed):
            continue
        clock_arg, amount = fields[-2:]
        if clock_arg == "ageInTicks" and amount in ("1", "1F"):
            clock = "entity"
        elif clock_arg == "limbSwing" and amount == "limbSwingAmount":
            clock = "stride"
        elif (kind == "rocky_roller" and part == "body" and operation == "bob"
              and clock_arg == "limbSwing"
              and amount == "limbSwingAmount * walkProgress * 0.2F"):
            # Ordinary walking has walkProgress=5.
            clock = "stride"
        else:
            continue
        if flag not in ("true", "false"):
            raise ValueError(f"{kind}: unsupported inversion")
        frequency = _product(speed, constants)
        amplitude = _product(degree, constants)
        if operation == "bob":
            # RigCycle supports only the negative absolute-sine bounce.
            if flag == "false":
                continue
            if len(fields) != 6:
                raise ValueError(f"{kind}: unexpected bounce arguments")
            insert(part, "bounce_y", clock, frequency, amplitude, 0, 0, False)
        else:
            if len(fields) != 8:
                raise ValueError(f"{kind}: unexpected rotation arguments")
            axis = {"walk": "pitch", "swing": "yaw", "flap": "roll"}[operation]
            insert(part, axis, clock, frequency, amplitude,
                   _literal(fields[4]), _literal(fields[5]), flag == "true")

    # At zero fly/roll progress these pitch offsets are linear in stride amount.
    if kind in ("crow", "toucan", "rocky_roller"):
        progress = ("walkProgress * limbSwingAmount"
                    if kind == "rocky_roller" else "runProgress")
        pattern = (r"progressRotationPrev\((\w+),\s*" + re.escape(progress)
                   + r",\s*Maths\.rad\((-?\d+)\),\s*0,\s*0,\s*5[Ff]\);")
        offsets = re.findall(pattern, body)
        if len(offsets) != (3 if kind == "rocky_roller" else 4):
            raise ValueError(f"{kind}: changed ground pitch offsets")
        for part, degrees in offsets:
            offset = math.radians(int(degrees))
            key = part, "pitch", "stride"
            if key in channels:
                row = channels[key]
                row["bias"] += -offset if row["inverted"] else offset
            else:
                insert(*key, 0, 0, 0, offset, False)

    result = list(channels.values())
    counts = tuple(sum(row["clock"] == clock for row in result)
                   for clock in ("entity", "stride"))
    if counts != COUNTS[kind]:
        raise ValueError(f"{kind}: reviewed motion changed: {counts}")
    return result


def bind_ground_rig(kind, data, model):
    rig = GROUND_RIGS[kind]
    data["scale"] = rig["scale"]
    data["cycles"] = _cycles(kind, model, data["parts"])
    if kind == "straddler":
        launch = data["keyframes"].get("launch", [])
        if ([frame["ticks"] for frame in launch] != [5, 5, 10, 5, 5]
                or launch[0]["transforms"] != launch[1]["transforms"]
                or launch[-1]["transforms"]):
            raise ValueError("changed Straddler launch timeline")
        data["loop_poses"] = ["launch"]
    if kind == "cockroach":
        data["variant_hidden"] = {
            "headless": ["head", "left_antenna", "right_antenna"],
            "baby": ["left_wing", "right_wing"],
            "baby_headless": ["left_wing", "right_wing", "head",
                              "left_antenna", "right_antenna"],
        }
    heads = {"cockroach": 1.5, "crow": 1.45, "toucan": 1.24,
             "maned_wolf": 1.35, "skunk": 1.5}
    if kind in heads:
        data["baby_bone_scales"] = {"head": [heads[kind]] * 3}
    if kind == "maned_wolf":
        for limb in ("left_arm", "right_arm", "left_leg", "right_leg"):
            data["baby_bone_scales"][limb] = [1, .8, 1]
