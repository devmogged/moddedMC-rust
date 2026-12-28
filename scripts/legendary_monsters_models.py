"""Extract 2.2.4's literal Minecraft layer builders without loading the mod."""

from collections import deque
import hashlib
import math
import re

from port_classfile import read_classes
from port_jar import MAX_MEMBER

GEOM = "net/minecraft/client/model/geom/"
ANIM = "net/minecraft/client/animation/"
MOB = "net/miauczel/legendary_monsters/entity/"
IDENTIFIER = re.compile("[A-Za-z0-9_.-]{1,64}")


class Code:
    """Only consume the straight-line builder expressions used by the release."""

    def __init__(self, ops):
        self.ops = deque(op.replace(GEOM + "builders/", "").replace(GEOM, "").replace(ANIM, "")
                         for op in ops)

    def accept(self, op):
        if self.ops and self.ops[0] == op:
            self.ops.popleft()
            return True
        return False

    def need(self, op):
        if not self.accept(op):
            raise ValueError(f"expected {op}, got {self.ops[0] if self.ops else 'end'}")

    def operand(self, op):
        if not self.ops or not self.ops[0].startswith(op + " "):
            raise ValueError(f"expected {op}, got {self.ops[0] if self.ops else 'end'}")
        return self.ops.popleft()[len(op) + 1:]

    def number(self, kind="FLOAT"):
        value = float(self.operand(kind))
        if not math.isfinite(value):
            raise ValueError("nonfinite model value")
        return value

    def name(self):
        name = self.operand("STRING")
        if not IDENTIFIER.fullmatch(name):
            raise ValueError(f"invalid part name {name}")
        return name

    def integers(self, count):
        return [int(self.operand("INT")) for _ in range(count)]

    def vector(self, kind="FLOAT"):
        return [self.number(kind) for _ in range(3)]

    def finish(self, op):
        self.need(op)
        if self.ops:
            raise ValueError("trailing model instructions")


def cubes(code):
    code.need("INVOKESTATIC CubeListBuilder create ()LCubeListBuilder;")
    mirror, uv = False, [0, 0]
    boxes = []
    call = "INVOKEVIRTUAL CubeListBuilder "
    while code.ops:
        if code.accept(call + "mirror ()LCubeListBuilder;"):
            mirror = True
        elif code.ops[0].startswith("INT "):
            value = int(code.operand("INT"))
            if code.accept(call + "mirror (Z)LCubeListBuilder;"):
                if value not in (0, 1):
                    raise ValueError("bad mirror flag")
                mirror = bool(value)
            else:
                uv = [value, int(code.operand("INT"))]
                code.need(call + "texOffs (II)LCubeListBuilder;")
        elif len(code.ops) > 6 and code.ops[6] in {
                "NEW CubeDeformation", call + "addBox (FFFFFF)LCubeListBuilder;"}:
            origin, size = code.vector(), code.vector()
            inflate = 0.0
            if code.accept("NEW CubeDeformation"):
                code.need("DUP")
                inflate = code.number()
                code.need("INVOKESPECIAL CubeDeformation <init> (F)V")
                code.need(call + "addBox (FFFFFFLCubeDeformation;)LCubeListBuilder;")
            else:
                code.need(call + "addBox (FFFFFF)LCubeListBuilder;")
            boxes.append(dict(origin=origin, size=size, inflate=inflate, mirror=mirror, uv=uv))
        else:
            return boxes
    raise ValueError("incomplete cube builder")


def layer(ops, aliases=()):
    aliases = deque(aliases)
    code = Code(ops)
    code.need("STATIC")
    code.need("NEW MeshDefinition")
    code.need("DUP")
    code.need("INVOKESPECIAL MeshDefinition <init> ()V")
    mesh = code.operand("STORE")
    code.need("LOAD " + mesh)
    code.need("INVOKEVIRTUAL MeshDefinition getRoot ()LPartDefinition;")
    names = {code.operand("STORE"): None}
    parts = {}
    while not code.accept("LOAD " + mesh):
        parent = names[code.operand("LOAD")]
        if code.accept("TEXT"):
            if not aliases:
                raise ValueError("unnamed model part")
            name = aliases.popleft()
        else:
            name = code.name()
        boxes = cubes(code)
        pivot, rotation = [0, 0, 0], [0, 0, 0]
        if not code.accept("GETSTATIC PartPose ZERO LPartPose;"):
            pivot = code.vector()
            if not code.accept("INVOKESTATIC PartPose offset (FFF)LPartPose;"):
                rotation = code.vector()
                code.need("INVOKESTATIC PartPose offsetAndRotation (FFFFFF)LPartPose;")
        code.need("INVOKEVIRTUAL PartDefinition addOrReplaceChild "
                  "(Ljava/lang/String;LCubeListBuilder;LPartPose;)LPartDefinition;")
        if name in parts:
            raise ValueError(f"ambiguous part name {name}")
        parts[name] = dict(name=name, pivot=pivot, rotation=rotation, cubes=boxes)
        if parent is not None:
            parts[name]["parent"] = parent
        if not code.accept("POP"):
            names[code.operand("STORE")] = name
    if aliases:
        raise ValueError("unused model aliases")
    size = code.integers(2)
    code.need("INVOKESTATIC LayerDefinition create (LMeshDefinition;II)LLayerDefinition;")
    code.finish("ARETURN")
    return dict(version=1, coordinates="citadel_model_pixels_radians", parts=list(parts.values()),
                texture_size=size, keyframes={})


def channel(code):
    bone = code.name()
    code.need("NEW AnimationChannel")
    code.need("DUP")
    target = code.operand("GETSTATIC AnimationChannel$Targets")
    operations = {"ROTATION": "degreeVec (FFF)", "POSITION": "posVec (FFF)", "SCALE": "scaleVec (DDD)"}
    kind = target.partition(" ")[0]
    if kind not in operations or target != kind + " LAnimationChannel$Target;":
        raise ValueError(f"unsupported animation target {target}")
    count = int(code.operand("INT"))
    if not 1 <= count <= 1024:
        raise ValueError("invalid animation array length")
    code.need("ARRAY Keyframe")
    frames = []
    for i in range(count):
        code.need("DUP")
        code.need(f"INT {i}")
        code.need("NEW Keyframe")
        code.need("DUP")
        at = code.number()
        vector = code.vector("DOUBLE" if kind == "SCALE" else "FLOAT")
        if kind == "POSITION" and code.accept("INVOKESTATIC KeyframeAnimations degreeVec (FFF)Lorg/joml/Vector3f;"):
            # Frostbitten Golem uses degreeVec for one position channel. Convert
            # to posVec inputs, including its inversion of the vertical axis.
            x, y, z = map(math.radians, vector)
            vector = [x, -y, z]
        else:
            code.need(f"INVOKESTATIC KeyframeAnimations {operations[kind]}Lorg/joml/Vector3f;")
        interpolation = code.operand("GETSTATIC AnimationChannel$Interpolations")
        mode = interpolation.partition(" ")[0]
        if mode not in ("LINEAR", "CATMULLROM") or interpolation != mode + " LAnimationChannel$Interpolation;":
            raise ValueError("invalid interpolation")
        code.need("INVOKESPECIAL Keyframe <init> (FLorg/joml/Vector3f;LAnimationChannel$Interpolation;)V")
        code.need("AASTORE")
        frames.append([at, *vector, mode])
    code.need("INVOKESPECIAL AnimationChannel <init> (LAnimationChannel$Target;[LKeyframe;)V")
    code.need("INVOKEVIRTUAL AnimationDefinition$Builder addAnimation "
              "(Ljava/lang/String;LAnimationChannel;)LAnimationDefinition$Builder;")
    return dict(bone=bone, target=kind, frames=frames)


def animations(owner, ops):
    code = Code(ops)
    code.need("STATIC")
    result = {}
    while code.ops and code.ops[0] != "RETURN":
        length = code.number()
        code.need("INVOKESTATIC AnimationDefinition$Builder withLength (F)LAnimationDefinition$Builder;")
        loop = code.accept("INVOKEVIRTUAL AnimationDefinition$Builder looping ()LAnimationDefinition$Builder;")
        channels = []
        while not code.accept("INVOKEVIRTUAL AnimationDefinition$Builder build ()LAnimationDefinition;"):
            channels.append(channel(code))
        field, _, desc = code.operand("PUTSTATIC " + owner).partition(" ")
        if not IDENTIFIER.fullmatch(field) or desc != "LAnimationDefinition;" or field in result:
            raise ValueError("unexpected animation field")
        # Eight static poses in 2.2.4 use a zero-duration loop. Bake the
        # sole keys directly so vanilla never evaluates a zero modulus.
        if loop and length == 0:
            if any(len(c["frames"]) != 1 or c["frames"][0][0] != 0 for c in channels):
                raise ValueError("non-constant zero-duration loop")
            loop = False
        result[field] = dict(length=length, loop=loop, channels=channels)
    code.finish("RETURN")
    return result


# Registry ID, model, primary entity texture and shadow radius from the 2.2.4 renderers.
RENDERERS = {
    "ambusher": ("AmbusherModel", "ambusher_new", 1.0),
    "ancient_guardian": ("Ancient_GuardianModel", "ancient_guardian/ancient_guardian", 1.5),
    "annihilation_pursuer": ("AnnihilationPursuerModel", "flameborn/annihilation_pursuer/annihilation_pursuer", 1.5),
    "beheaded_knight": ("BeheadedKnightModel", "beheaded_knight/beheaded_knight", 1.5),
    "bomber": ("BomberModel", "bomber_dune", 1.0),
    "chorusling": ("ChoruslingModel", "chorusling", 1.0),
    "cloud_golem": ("Cloud_GolemModel", "cloud_golem/cloud_golem", 1.5),
    "dune_sentinel": ("DuneSentinelModel", "dune_sentinel/dune_sentinel", 1.0),
    "endersent": ("EndersentModel", "endersent6", 1.0),
    "flame_drifter": ("FlameDrifterModel", "flame_drifter/flame_drifter", 1.0),
    "flameborn_guard": ("FlamebornGuardModel", "flameborn/flameborn_guard/flameborn_guard", 0.5),
    "flameborn_warrior": ("FlamebornWarriorModel", "flameborn/flameborn_warrior/flameborn_warrior", 0.5),
    "fractured": ("FracturedModel", "fractured/fractured", 0.6),
    "fractured_apostle": ("FracturedApostleModel", "fractured_apostle/fractured_apostle_hood", 1.0),
    "frostbitten_golem": ("Frostbitten_GolemModel", "frostbitten_golem/frostbitten_golem", 1.5),
    "guard": ("FHauntedGuardModel", "variant/haunted_guard/haunted_guard_iron", 1.0),
    "haunted_guard": ("HauntedGuardModel", "variant/haunted_guard/haunted_guard_iron", 1.0),
    "haunted_knight": ("LivingArmorModel", "variant/living_armor/living_armor_iron2", 1.0),
    "hovering_hurricane": ("HoveringHurricaneModel", "hovering_hurricane", 0.5),
    "knights_armor": ("FLivingArmorModel", "variant/living_armor/living_armor_iron2", 1.0),
    "lava_eater": ("Lava_eaterModel", "lava_eater", 1.5),
    "mossy_golem": ("MossyGolemModel", "mossy_golem", 0.7),
    "overgrown_colossus": ("Overgrown_colossusModel", "overgrown_colosuss/overgrown_colossus", 1.5),
    "posessed_paladin": ("NewPossessedPaladinModel", "posessed_paladin/new_posessed_paladin", 0.75),
    "resurrected_knight": ("ResurrectedKnightModel", "resurrected_knight/helmet", 1.5),
    "shulker_mimic": ("Shulker_MimicModel", "shulker_mimic/shulker_mimic", 1.5),
    "skeletosaurus": ("SkeletosaurusModel", "skeletosaurus_new5", 2.5),
    "skeloraptor": ("SkeloraptorModel", "skeloraptor", 1.0),
    "spiky_bug": ("SpikebugModel", "spiky_worm", 0.5),
    "stratling": ("StratlingModel", "stratling", 0.5),
    "the_obliterator": ("TheObliteratorModel", "the_warped_one/the_warped_one", 2.25),
    "wandering_eye": ("WanderingEyeModel", "wandering_eye", 0.75),
    "warped_fungussus": ("Warped_FungussusModel", "warped_fungussus/warped_fungussus", 1.0),
    "withered_abomination": ("Withered_AbominationModel", "withered_abomination/withered_abomination", 2.0),
}

# Default locomotion clip, stride and intensity passed to animateWalk.
WALKS = {
    "ambusher": ("WALK2", 1.5, 2.5),
    "ancient_guardian": ("walk4", 1.5, 4.0),
    "annihilation_pursuer": ("walk", 1.5, 4.0),
    "beheaded_knight": ("walk2", 1.0, 4.0),
    "bomber": ("WALK2", 1.65, 2.5),
    "chorusling": ("WALK2", 1.5, 2.5),
    "cloud_golem": ("walk4", 1.5, 2.5),
    # Dune Sentinel's shared WALK targets absent wheel bones only.
    "endersent": ("WALK2", 1.5, 4.0),
    "flame_drifter": ("floatWalk", 1.5, 4.0),
    "flameborn_guard": ("walk2", 1.5, 4.0),
    "flameborn_warrior": ("walk2", 1.5, 4.0),
    "frostbitten_golem": ("WALK5", 1.5, 2.5),
    "guard": ("WALK4", 1.5, 2.5),
    "haunted_guard": ("WALK4", 1.5, 2.5),
    "haunted_knight": ("WALK4", 1.5, 2.5),
    "hovering_hurricane": ("walk", 1.5, 4.0),
    "knights_armor": ("WALK4", 1.5, 2.5),
    "lava_eater": ("walk2", 1.5, 2.5),
    "mossy_golem": ("walk4", 1.0, 2.5),
    "overgrown_colossus": ("WALK4", 1.5, 4.0),
    "posessed_paladin": ("walk", 1.0, 4.0),
    "shulker_mimic": ("walk", 1.5, 4.0),
    "skeletosaurus": ("walk4", 1.5, 2.5),
    "skeloraptor": ("walk4New", 1.0, 2.5),
    "spiky_bug": ("WALK", 2.0, 2.5),
    "stratling": ("walk", 1.5, 4.0),
    "warped_fungussus": ("walk4", 1.5, 2.5),
    "withered_abomination": ("walk", 1.0, 4.0),
}

# ReadRegistrations masks strings containing spaces as TEXT. Only three
# unanimated leaves in the pinned release need identifier-safe aliases.
ALIASES = {
    "fractured": ("left_Arm_r1", "right_Arm_r1"),
    "fractured_apostle": ("Hat_Layer_r1",),
}
# These 2.2.4 tickDeath overrides advance a separate counter. Some declare
# their own deathTime field, hiding the one LivingEntityRenderer reads.
CUSTOM_DEATH_ANIMATION = {
    "ambusher", "ancient_guardian", "annihilation_pursuer", "beheaded_knight",
    "chorusling", "cloud_golem", "dune_sentinel", "endersent", "flame_drifter",
    "flameborn_guard", "flameborn_warrior", "fractured", "fractured_apostle",
    "frostbitten_golem", "guard", "haunted_guard", "haunted_knight", "knights_armor",
    "lava_eater", "overgrown_colossus", "posessed_paladin", "resurrected_knight",
    "shulker_mimic", "skeletosaurus", "the_obliterator", "wandering_eye",
    "warped_fungussus", "withered_abomination",
}
SCALES = {"frostbitten_golem": 1.5, "shulker_mimic": 1.5, "posessed_paladin": 1.75, "the_obliterator": 0.8}
# setupAnim overwrites the root bone's three scale components after animation.
# The renderer's pose-stack scales above use a different pivot.
ROOT_SCALES = {
    "ambusher": 1.25, "ancient_guardian": 1.25, "dune_sentinel": 1.25,
    "guard": 1.25, "haunted_guard": 1.25, "haunted_knight": 1.25, "knights_armor": 1.25,
    "lava_eater": 1.3, "mossy_golem": 1.25, "withered_abomination": 1.5,
}
HEADS = {
    "ancient_guardian": "bone3", "annihilation_pursuer": "jaw",
    "flame_drifter": "Head", "flameborn_guard": "Head", "flameborn_warrior": "Head",
    "skeletosaurus": "head2", "skeloraptor": "head2", "the_obliterator": "the_eye", "wandering_eye": "Eye",
}

EMISSIVE = {
    "annihilation_pursuer": {"eyes": "flameborn/annihilation_pursuer/annihilation_pursuer_glow"},
    "beheaded_knight": {"ghost_arm": "beheaded_knight/ghost_arm"},
    # The model's renderToBuffer overload discards the supplied pulse tint.
    "cloud_golem": {"eyes": "cloud_golem/glow/cloud_golem_angry_glow4"},
    "endersent": {"eyes": "endersent/glow/endersent_glow"},
    "flame_drifter": {"eyes": "flame_drifter/flame_drifter_glow"},
    "flameborn_guard": {"eyes": "flameborn/flameborn_guard/flameborn_guard_glow"},
    "flameborn_warrior": {"eyes": "flameborn/flameborn_warrior/flameborn_warrior_glow"},
    "fractured_apostle": {
        "body": "fractured_apostle/fractured_apostle_body",
        "book": "fractured_apostle/fractured_apostle_book",
        "knife": "fractured_apostle/fractured_apostle_knife",
    },
    "frostbitten_golem": {"eyes": "frostbitten_golem/glow/frostbitten_golem_glow"},
    "posessed_paladin": {"eyes": "posessed_paladin/posessed_paladin_glow"},
    "resurrected_knight": {"ghost_body": "resurrected_knight/ghost_body"},
    "warped_fungussus": {"eyes": "warped_fungussus/glow"},
}


def methods(jar, owners, hashes):
    """Inspect only the referenced classes as data, in bounded batches."""
    frames = bytearray()
    for owner in sorted(owners):
        path = owner + ".class"
        entry = jar.getinfo(path)
        if entry.orig_filename != path or not 0 < entry.file_size <= MAX_MEMBER:
            raise ValueError(f"Invalid model class member: {path}")
        data = jar.read(entry)
        if hashlib.sha256(data).hexdigest() != hashes.get(("class", path)):
            raise ValueError(f"Model class changed after release scan: {path}")
        if frames and len(frames) + len(data) > 400_000:
            yield from read_classes("ReadRegistrations", frames, "--tables")
            frames.clear()
        frames.extend(len(data).to_bytes(4, "big"))
        frames.extend(data)
    if frames:
        yield from read_classes("ReadRegistrations", frames, "--tables")


def pose_clips(kind, model, fields, definitions):
    # KeyframeAnimation ignores channels whose bones are absent from the
    # model. Shared clips in this release include bones for other models.
    parts = {part["name"] for part in model["parts"]}
    clips = {}
    for owner, field in fields:
        source = definitions[owner][field]
        channels = [ch for ch in source["channels"] if ch["bone"] in parts]
        if not channels:
            continue
        name = field
        if field == "newIdle" or (field == "IDLE" and kind != "skeloraptor") or field == "idlenew":
            name = "idle"
        if name in clips:
            # Two paladin death fields belong to different animation classes.
            name = owner.rsplit("/", 1)[-1].removesuffix("Animations") + "." + field
        if name in clips:
            raise ValueError(f"duplicate animation {kind}/{name}")
        # These two setupAnim calls advance at twice the entity clock. Bake
        # that rate into the timeline so it also applies at the loop boundary.
        if (kind, field) in {("ancient_guardian", "jump3"), ("withered_abomination", "run")}:
            channels = [
                dict(ch, frames=[[at / 2, *values] for at, *values in ch["frames"]])
                for ch in channels
            ]
            source = dict(source, length=source["length"] / 2)
        clips[name] = dict(source, channels=channels)
    if "idle" not in clips or "root" not in parts:
        raise ValueError(f"no root or idle animation for {kind}")
    result = dict(root="root", clips=clips)
    if kind in ROOT_SCALES:
        result["root_scale"] = ROOT_SCALES[kind]
    if kind in WALKS:
        clip, stride, intensity = WALKS[kind]
        if clip not in clips:
            raise ValueError(f"missing walk clip {kind}/{clip}")
        result["walk"] = dict(clip=clip, stride=stride, intensity=intensity)
    if kind not in ("beheaded_knight", "warped_fungussus"):
        bone = HEADS.get(kind, "head")
        if bone not in parts:
            raise ValueError(f"missing head bone {kind}/{bone}")
        look = dict(bone=bone, yaw=30, pitch=25)
        if kind == "bomber":
            look["pitch"] = 0
        if kind == "cloud_golem":
            look.update(yaw=300, pitch_min=-180, pitch=220, yaw_scale=math.degrees(0.00826735), pitch_scale=0.5)
        if kind in ("resurrected_knight", "withered_abomination"):
            look["pitch_scale"] = -1
        if kind == "skeletosaurus":
            # The released model passes these bounds to Mth.clamp in this order.
            look.update(pitch_min=25, pitch=-25)
        result["look"] = look
    return result


def appearance(jar, kind, model):
    _, base, radius = RENDERERS[kind]
    textures = []

    def texture(path):
        asset = f"textures/entity/{path}.png"
        jar.getinfo("assets/legendary_monsters/" + asset)
        identifier = "legendary_monsters:" + asset
        textures.append(identifier)
        return identifier

    texture(base)
    model.update(textures=textures, shadow_radius=radius, scale=SCALES.get(kind, 1))
    if kind in CUSTOM_DEATH_ANIMATION:
        model["custom_death_animation"] = True
    if kind in ("beheaded_knight", "resurrected_knight"):
        model["variant_textures"] = {"2": texture(base + "_golden"), "3": texture(base + "_diamond")}
    if kind == "ancient_guardian":
        model["health_variants"] = [{"below": 0.5, "variant": "cracked"}]
        model["variant_textures"] = {"cracked": texture(base + "_crack")}
    if kind == "frostbitten_golem":
        # Frostbitten_GolemEntity.die resets body, head and look in 2.2.4.
        model["death_yaw"] = 0
        model["health_variants"] = [{"below": 0.25, "variant": "high"}, {"below": 0.5, "variant": "medium"}]
        model["variant_textures"] = {
            "medium": texture("frostbitten_golem/crackiness/frostbitten_golem_crack2"),
            "high": texture("frostbitten_golem/crackiness/frostbitten_golem_crack3"),
        }
    if kind == "withered_abomination":
        # Crackiness.byFraction uses strict bounds. NONE and LOW share
        # the undamaged texture and do not add an eye layer.
        model["health_variants"] = [{"below": 0.25, "variant": "high"}, {"below": 0.5, "variant": "medium"}]
        model["variant_textures"] = {}
        model["materials"] = {}
        drawn = [p["name"] for p in model["parts"] if p["cubes"]]
        for index, variant in enumerate(("medium", "high"), 1):
            model["variant_textures"][variant] = texture(
                f"withered_abomination/crackiness/withered_abomination_crack{index}")
            model["materials"][f"eyes{index}"] = dict(
                texture=texture(f"withered_abomination/glow/withered_abomination_eyes{index}"),
                variant=variant, mode="additive", parts=drawn)
    if kind in EMISSIVE:
        drawn = [p["name"] for p in model["parts"] if p["cubes"]]
        model["materials"] = {
            # The 1.21.1 eyes render type blends additively. Ghost layers
            # use entityTranslucentEmissive and must keep alpha blending.
            layer: dict(texture=texture(path),
                        mode="additive" if layer in {"eyes", "book"} else "translucent_emissive", parts=drawn)
            for layer, path in EMISSIVE[kind].items()
        }
    if kind == "beheaded_knight":
        # hasGhostArm gates the layer to attacks 3, 4 and 10. The ten-tick
        # controlled animation starts half faded at tick two of each attack.
        combo = [[0, 0.5], [1, 0.5], [2, 0], [7, 0.5], [99, 0.5], [104, 0]]
        model["materials"]["ghost_arm"].update(opacity=0, pose_opacity={
            "headSlash_combo": combo, "headUppercutTriple2": combo,
            "synergy5": [[0, 0.5], [1, 0.5], [2, 0], [4, 0], [9, 0.5], [182, 0.5], [187, 0]],
        })
    if kind == "resurrected_knight":
        model["materials"]["ghost_body"].update(opacity=0.5, pose_opacity={
            "awaken": [[0, 0.5], [1, 0.5], [2, 0], [19, 0], [24, 0.5]],
            "death": [[54, 0.5], [59, 0]],
        })
    if kind == "fractured":
        # The whole mesh fades. Drawing an opaque base under this pass
        # would leave an opaque silhouette even when the ghost disappears.
        model["base_parts"] = []
        model["materials"] = {"body": dict(
            texture=textures[0], mode="translucent_emissive", opacity=0.5,
            pose_opacity={"death": [[2, 0.5], [7, 0]]},
            parts=[p["name"] for p in model["parts"] if p["cubes"]],
        )}
    if kind == "fractured_apostle":
        model["materials"]["body"].update(opacity=0.5, pose_opacity={"death": [[10, 0.5], [15, 0]]})
        # hasGhostKnife only accepts state 4. Its render call passes the
        # packed fade color as light, leaving the model tint fully opaque.
        model["materials"]["knife"].update(opacity=0, pose_opacity={"attack": [[0, 1]]})


def mob_models(jar, hashes):
    """Called only after the spawn-egg reader has verified the complete release hash."""
    classes = {MOB + "client/Model/" + row[0]: kind for kind, row in RENDERERS.items()}
    models = {}
    references = {kind: {} for kind in RENDERERS}
    for row in methods(jar, classes, hashes):
        owner, method, _, *ops = row.split("\t")
        kind = classes[owner]
        if method in ("createBodyLayer", "createLayerDefinition"):
            if kind in models:
                raise ValueError(f"ambiguous mesh for {kind}")
            models[kind] = layer(ops, ALIASES.get(kind, ()))
        for op in ops:
            if op.startswith("GETSTATIC ") and op.endswith(" L" + ANIM + "AnimationDefinition;"):
                _, target, field, _ = op.split()
                if not target.startswith(MOB):
                    raise ValueError(f"unexpected animation class {target}")
                references[kind][target, field] = None
    if models.keys() != RENDERERS.keys():
        raise ValueError(f"missing meshes: {RENDERERS.keys() - models.keys()}")
    owners = {owner for fields in references.values() for owner, _ in fields}
    definitions = {}
    for row in methods(jar, owners, hashes):
        owner, method, _, *ops = row.split("\t")
        if method == "<clinit>":
            definitions[owner] = animations(owner, ops)
    for kind in sorted(models):
        model = models[kind]
        appearance(jar, kind, model)
        model["vanilla_animations"] = pose_clips(kind, model, references[kind], definitions)
        yield kind, model
