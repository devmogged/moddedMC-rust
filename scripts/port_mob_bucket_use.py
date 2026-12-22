"""Bounded source evidence for a guarded adjacent-cell mob-bucket interaction."""

from port_crop_interactions import versioned_classes

MC = "net/minecraft/"
ITEM = MC + "world/item/"
LEVEL = MC + "world/level/Level"
PLAYER = MC + "world/entity/player/Player"
HAND = MC + "world/InteractionHand"
RESULT = MC + "world/InteractionResultHolder"
POS = MC + "core/BlockPos"
FACE = MC + "core/Direction"
HIT = MC + "world/phys/BlockHitResult"
HIT_KIND = MC + "world/phys/HitResult$Type"
CLIP = MC + "world/level/ClipContext$Fluid"
STATE = MC + "world/level/block/state/BlockState"
SERVER_PLAYER = MC + "server/level/ServerPlayer"
CRITERIA = MC + "advancements/CriteriaTriggers"
TRIGGER = MC + "advancements/critereon/ItemUsedOnLocationTrigger"
STATS = MC + "stats/Stats"
STAT_KIND = MC + "stats/StatType"
STAT = MC + "stats/Stat"
STACK = ITEM + "ItemStack"
BUCKET = ITEM + "MobBucketItem"
UTIL = ITEM + "ItemUtils"
OBJ = "java/lang/Object"
RUNTIME = {LEVEL, PLAYER, HAND, RESULT, POS, FACE, HIT, HIT_KIND, CLIP, STATE, SERVER_PLAYER,
           CRITERIA, TRIGGER, STATS, STAT_KIND, STAT, STACK, BUCKET, UTIL, ITEM + "BucketItem", ITEM + "Item"}


def signature(result, *args):
    def type_ref(name):
        return f"L{name};" if "/" in name else name

    return "(" + "".join(map(type_ref, args)) + ")" + type_ref(result)


USE = signature(RESULT, LEVEL, PLAYER, HAND)


def expected_use(owner, *, explicit_miss):
    """Allow just two bytecode forms of the same non-block fallback and guarded hit."""
    code, labels, branches = [], {}, []

    def loads(*slots):
        return [("LOAD", str(slot)) for slot in slots]

    def add(*ops):
        code.extend(ops)

    def field(owner, name, value):
        return "GETSTATIC", owner, name, f"L{value};"

    def call(owner, name, ret, *args, opcode="INVOKEVIRTUAL"):
        return opcode, owner, name, signature(ret, *args)

    def branch(op, label):
        branches.append((len(code), op, label))
        add(())

    def mark(label):
        # The reader counts JVM instructions, excluding its INSTANCE header.
        labels[label] = str(len(code) - 1)

    def fallback():
        add(*loads(0, 1, 2, 3), call(BUCKET, "use", RESULT, LEVEL, PLAYER, HAND, opcode="INVOKESPECIAL"),
            ("ARETURN",))

    add(("INSTANCE",), *loads(2, 3), call(PLAYER, "getItemInHand", STACK, HAND), ("STORE", "4"),
        *loads(1, 2), field(CLIP, "NONE", CLIP),
        call(owner, "getPlayerPOVHitResult", HIT, LEVEL, PLAYER, CLIP, opcode="INVOKESTATIC"), ("STORE", "5"))
    if explicit_miss:
        add(*loads(5), call(HIT, "getType", HIT_KIND), field(HIT_KIND, "MISS", HIT_KIND))
        branch("IF_ACMPNE", "not_miss")
        fallback()
        mark("not_miss")
    add(*loads(5), call(HIT, "getType", HIT_KIND), field(HIT_KIND, "BLOCK", HIT_KIND))
    branch("IF_ACMPEQ", "block")
    fallback()
    mark("block")
    add(*loads(5), call(HIT, "getBlockPos", POS), ("STORE", "6"),
        *loads(5), call(HIT, "getDirection", FACE), ("STORE", "7"),
        *loads(6, 7), call(POS, "relative", POS, FACE), ("STORE", "8"),
        *loads(1, 2, 6), call(LEVEL, "mayInteract", "Z", PLAYER, POS))
    branch("IFEQ", "denied")
    add(*loads(2, 8, 7, 4), call(PLAYER, "mayUseItemAt", "Z", POS, FACE, STACK))
    branch("IFNE", "allowed")
    mark("denied")
    add(*loads(4), call(RESULT, "fail", RESULT, OBJ, opcode="INVOKESTATIC"), ("ARETURN",))
    mark("allowed")
    add(*loads(1, 6), call(LEVEL, "getBlockState", STATE, POS), ("STORE", "9"),
        *loads(0, 2, 1, 4, 8), call(owner, "checkExtraContent", "V", PLAYER, LEVEL, STACK, POS),
        *loads(2), ("INSTANCEOF", SERVER_PLAYER))
    branch("IFEQ", "stats")
    add(field(CRITERIA, "PLACED_BLOCK", TRIGGER), *loads(2), ("CHECKCAST", SERVER_PLAYER), *loads(8, 4),
        call(TRIGGER, "trigger", "V", SERVER_PLAYER, POS, STACK))
    mark("stats")
    add(*loads(2), field(STATS, "ITEM_USED", STAT_KIND), *loads(0), call(STAT_KIND, "get", STAT, OBJ),
        call(PLAYER, "awardStat", "V", STAT), *loads(4, 2, 4, 2),
        call(owner, "getEmptySuccessItem", STACK, STACK, PLAYER, opcode="INVOKESTATIC"),
        call(UTIL, "createFilledResult", STACK, STACK, PLAYER, STACK, opcode="INVOKESTATIC"), ("STORE", "10"),
        *loads(10, 1), call(LEVEL, "isClientSide", "Z"),
        call(RESULT, "sidedSuccess", RESULT, OBJ, "Z", opcode="INVOKESTATIC"), ("ARETURN",))
    for pos, op, label in branches:
        code[pos] = op, labels[label]
    return code


def audit(owner, ops, declared, hashes, shadows=None):
    helpers = {"getPlayerPOVHitResult", "checkExtraContent", "getEmptySuccessItem"}
    if not helpers.isdisjoint(declared):
        return
    if shadows is None:
        shadows = versioned_classes(hashes)
    if shadows.intersection(RUNTIME | {owner}) or any(("class", name + ".class") in hashes for name in RUNTIME):
        return
    if ops not in (expected_use(owner, explicit_miss=True), expected_use(owner, explicit_miss=False)):
        return
    return {
        "raycast_fluid": "NONE",
        "non_block_hit": "delegates to MobBucketItem.use",
        "guards": {"hit_cell": "Level.mayInteract", "adjacent_face_cell": "Player.mayUseItemAt"},
        "denied": "fails with the stack read from the original hand",
        "content_call": {"method": "checkExtraContent", "target": "adjacent_face_cell"},
        "success": ["server-player placement criterion", "item-use statistic", "createFilledResult", "sidedSuccess"],
        "direct_fluid_write": False,
        "review": "only the subclass body; inherited content, empty success item and gameplay are not proved",
    }
