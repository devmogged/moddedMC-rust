"""Report a verified mature-crop interaction without making it generatable."""

import argparse
import json
from collections import Counter
from pathlib import Path

import port_crops as crops
from port_blocks import BlockRegistrations
from port_factories import discover
from port_items import method_groups
from port_neo_block_items import declarations
from port_jar import Release

MC = "net/minecraft/"
LEVEL = MC + "world/level/Level"
POS = MC + "core/BlockPos"
STACK = MC + "world/item/ItemStack"
PLAYER = MC + "world/entity/player/Player"
RESULT = MC + "world/InteractionResult"
RANDOM = MC + "util/RandomSource"
SOUNDS = MC + "sounds/"
PROP = crops.PROPERTY
STATE = crops.STATE
USE = (f"(L{STATE};L{LEVEL};L{POS};L{PLAYER};L{MC}world/phys/BlockHitResult;)L{RESULT};")
RAND = ("GETFIELD", LEVEL, "random", f"L{RANDOM};")


def load(slot):
    return "LOAD", str(slot)


def harvest_arm(owner, ops, max_age):
    """Require the complete known path, not merely the presence of drop/reset calls."""
    if len(ops) not in (64, 65):
        return
    age = ("GETSTATIC", owner, "AGE", crops.AGE)
    fallback = [*(load(i) for i in range(6)), ("INVOKESPECIAL", crops.CROP, "useWithoutItem", USE), ("ARETURN",)]
    if (ops[:10] != [("INSTANCE",), load(1), age,
                    ("INVOKEVIRTUAL", STATE, "getValue", f"(L{PROP};)Ljava/lang/Comparable;"),
                    ("CHECKCAST", "java/lang/Integer"), ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"),
                    ("STORE", "6"), load(6), ("INT", str(max_age)), ("IF_ICMPNE", str(len(ops) - 9))]
            or ops[-8:] != fallback):
        return
    lower, bound, produce = ops[10], ops[13], ops[21]
    if (lower[0] != "INT" or bound[0] != "INT" or produce[0] != "GETSTATIC"
            or produce[3] != f"L{crops.DEFERRED_ITEM};"):
        return
    lo, size = int(lower[1]), int(bound[1])
    if not (1 <= lo <= lo + size - 1 <= 64) or ops[11:27] != [
            load(2), RAND, bound, ("INVOKEINTERFACE", RANDOM, "nextInt", "(I)I"), ("IADD",), ("STORE", "7"),
            load(2), load(3), ("NEW", STACK), ("DUP",), produce,
            ("INVOKEVIRTUAL", crops.DEFERRED_ITEM, "get", "()Ljava/lang/Object;"), ("CHECKCAST", crops.ITEM_LIKE),
            load(7), ("INVOKESPECIAL", STACK, "<init>", f"(L{crops.ITEM_LIKE};I)V"),
            ("INVOKESTATIC", owner, "popResource", f"(L{LEVEL};L{POS};L{STACK};)V")]:
        return
    if ops[27:45] != [
            load(2), ("ACONST_NULL",), load(3),
            ("GETSTATIC", SOUNDS + "SoundEvents", "SWEET_BERRY_BUSH_PICK_BERRIES", f"L{SOUNDS}SoundEvent;"),
            ("GETSTATIC", SOUNDS + "SoundSource", "BLOCKS", f"L{SOUNDS}SoundSource;"),
            ("FLOAT", "1.0"), ("FLOAT", "0.8"), load(2), RAND,
            ("INVOKEINTERFACE", RANDOM, "nextFloat", "()F"), ("FLOAT", "0.4"), ("FMUL",), ("FADD",),
            ("INVOKEVIRTUAL", LEVEL, "playSound", f"(L{PLAYER};L{POS};L{SOUNDS}SoundEvent;L{SOUNDS}SoundSource;FF)V"),
            load(2), load(3), load(1), age]:
        return
    if ops[-13:-8] != [("POP",), load(2), ("GETFIELD", LEVEL, "isClientSide", "Z"),
                       ("INVOKESTATIC", RESULT, "sidedSuccess", f"(Z)L{RESULT};"), ("ARETURN",)]:
        return
    write_at = 46 if len(ops) == 64 else 48
    if ops[write_at:write_at+3] != [
            ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"),
            ("INVOKEVIRTUAL", STATE, "setValue", f"(L{PROP};Ljava/lang/Comparable;)Ljava/lang/Object;"),
            ("CHECKCAST", STATE)]:
        return
    if (write_at == 46 and ops[45][0] == "INT" and ops[49][0] == "INT" and
            ops[50] == ("INVOKEVIRTUAL", LEVEL, "setBlock", f"(L{POS};L{STATE};I)Z")):
        reset = int(ops[45][1])
        update = {"method": "setBlock", "flags": int(ops[49][1])}
    elif (write_at == 48 and ops[45] == load(6) and ops[46][0] == "INT" and ops[47] == ("ISUB",) and
          ops[51] == ("INVOKEVIRTUAL", LEVEL, "setBlockAndUpdate", f"(L{POS};L{STATE};)Z")):
        reset = max_age - int(ops[46][1])
        update = {"method": "setBlockAndUpdate"}
    else:
        return
    if not 0 <= reset < max_age:
        return
    return dict(produce_field=produce[1:], count=[lo, lo + size - 1], mature_age=max_age,
                reset_age=reset, update=update, sound="minecraft:block.sweet_berry_bush.pick_berries",
                immature="delegates to CropBlock.useWithoutItem", write_result="discarded")


def versioned_classes(hashes):
    return {parts[3].removesuffix(".class") for kind, name in hashes if kind == "class"
            and len(parts := name.split("/", 3)) == 4 and parts[:2] == ["META-INF", "versions"]}


def exact_class_set(shadows, owner, factory, block_registry, item_holder, item_registry):
    """Do not compare a base callback or holder against a JVM's possible override."""
    return not shadows.intersection((owner, factory, block_registry[0], block_registry[1], item_holder,
                                     item_registry, crops.CROP, crops.BLOCK, LEVEL, STACK, RANDOM))


def scan(path):
    reg = BlockRegistrations()
    release = Release(path, reg, normalize=False)
    methods, = method_groups([reg])
    owners = {k[0] for k in methods if k[1] == "<crop>"}
    report = {}
    if not owners:
        return dict(sha256=release.sha256, interactions=report)
    tables, = method_groups([reg], "--tables")
    typed = list(declarations(list(discover(tables)), tables))
    items = {field: (item_id, registry[0]) for _, (kind, item_id, field, registry) in typed if kind == "item"}
    registered = {(row["factory"], block_id): (field[0], registry[0])
                  for row, (kind, block_id, field, registry) in typed if kind == "block"}
    shadows = versioned_classes(release.hashes)
    blocks = list(crops.block_declarations(methods))
    seen = Counter((ns, name) for ns, name, *_ in blocks)
    for ns, name, supplier, paired, _ in blocks:
        code = methods.get(supplier, [])
        if (paired or seen[ns, name] != 1 or not code or code[0][0] != "NEW" or code[0][1] not in owners):
            continue
        owner = code[0][1]
        callback = owner, "useWithoutItem", USE
        method = tables.get(callback)
        class_hash = release.hashes.get(("class", owner + ".class"))
        if (not method or not class_hash or any(k[:2] == (owner, "popResource") for k in tables)
                or ("STATIC", "AGE", crops.AGE) not in tables.get((owner, "<fields>", "-"), ())
                or methods.get((owner, "getAgeProperty", "()" + crops.AGE)) != [
                    ("GETSTATIC", owner, "AGE", crops.AGE), ("ARETURN",)]
                or ("class", crops.CROP + ".class") in release.hashes):
            continue
        try:
            _, maximum, _ = crops.crop_class(owner, {k: v for k, v in methods.items() if k != callback})
            crops.block_factory(code, owner)
            block_id = crops.resource(ns, name)
            proof = harvest_arm(owner, method, maximum)
            if (supplier, block_id) not in registered or not proof or proof["produce_field"] not in items:
                continue
            produce, item_registry = items[proof["produce_field"]]
            if (not produce.startswith(ns + ":") or
                    not exact_class_set(shadows, owner, supplier[0], registered[supplier, block_id],
                                        proof["produce_field"][0], item_registry)):
                continue
            report[block_id] = dict(proof, produce=produce, callback=callback, class_sha256=class_hash,
                                    candidate_checks=["try empty hand at mature age and count produce",
                                                      "verify age reset, then re-use without another produce drop",
                                                      "review stale/unloaded target and failed state-write behavior"],
                                    review="source only; no native callback, gameplay or state/drop atomicity checked")
        except ValueError:
            continue
    return dict(sha256=release.sha256, interactions=report)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    args = parser.parse_args(argv)
    print(json.dumps(scan(args.jar), indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
