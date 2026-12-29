"""Link a plain CropBlock to its seed, age states, outlines and harvest table."""

import hashlib
import json
from collections import Counter, defaultdict
from pathlib import Path

import port_items
from port_blocks import (BASE, BEHAVIOUR, BLOCK, DEFERRED, DEFERRED_GET, GET, SETTINGS, STATE,
                         block_declarations, loot_path, valid_model)
from port_classfile import class_members, initializers
from port_jar import decode, identifier

CROP = BASE + "CropBlock"
ITEM_LIKE = "net/minecraft/world/level/ItemLike"
SEED = "net/minecraft/world/item/ItemNameBlockItem"
DEFERRED_ITEM = "net/neoforged/neoforge/registries/DeferredItem"
SUPPLIER = "Ljava/util/function/Supplier;"
CTOR = f"(L{SETTINGS};)V"
PROPERTY = BASE + "state/properties/Property"
AGE = f"L{BASE}state/properties/IntegerProperty;"
BUILDER = BASE + "state/StateDefinition$Builder"
VOXEL = "net/minecraft/world/phys/shapes/VoxelShape"
SHAPE = (f"(L{STATE};Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;"
         f"Lnet/minecraft/world/phys/shapes/CollisionContext;)L{VOXEL};")
OUTPUT = "src/release_crops.rs"


def resource(ns, path):
    if len(ns) + len(path) >= 256 or not all(identifier(part) for part in (ns, *path.split("/"))):
        raise ValueError("invalid crop resource key")
    return f"{ns}:{path}"


def fields(methods):
    """Only the unique, final field assigned directly from the registered supplier."""
    writes, bindings = Counter(), defaultdict(list)
    for code in initializers(methods):
        for i, op in enumerate(code):
            if op[0] != "PUTSTATIC":
                continue
            field = op[1:]
            writes[field] += 1
            if (i >= 3 and code[i - 3][0] == "STRING" and code[i - 2][0] == "SUPPLIER"
                    and code[i - 1][0] in {"INVOKEVIRTUAL", "INVOKESTATIC"}):
                bindings[code[i - 3][1], code[i - 2][1:]].append(field)
    # ReadRegistrations already rejects non-final DeferredBlock assignments.
    result = {}
    for key, hits in bindings.items():
        if len(hits) == 1:
            field = hits[0]
            if writes[field] == 1 and (field[2] == f"L{DEFERRED};" or (field[0], "<constant>", field[1]) in methods):
                result[key] = field
    return result


def age_property(owner, body):
    maximum = body.pop(("getMaxAge", "()I"), None)
    if maximum is None:
        return 7
    if (len(maximum) != 2 or maximum[0][0] != "INT" or maximum[0][1] not in {"3", "5", "7"}
            or maximum[1] != ("IRETURN",)):
        raise ValueError("custom maximum crop age")
    age = maximum[0][1]
    getter = body.pop(("getAgeProperty", "()" + AGE), [])
    if (len(getter) != 2 or getter[0][:2] != ("GETSTATIC", owner) or getter[0][3] != AGE
            or getter[1] != ("ARETURN",)):
        raise ValueError("custom crop age property")
    prop = getter[0]
    if (body.pop(("<clinit>", "()V"), []) != [
            ("GETSTATIC", BASE + "state/properties/BlockStateProperties", "AGE_" + age, AGE),
            ("PUTSTATIC", *prop[1:]), ("RETURN",)]
            or body.pop(("createBlockStateDefinition", f"(L{BUILDER};)V"), []) != [
                ("ALOAD_1",), ("INT", "1"), ("ANEWARRAY", PROPERTY), ("DUP",), ("INT", "0"), prop, ("AASTORE",),
                ("INVOKEVIRTUAL", BUILDER, "add", f"([L{PROPERTY};)L{BUILDER};"), ("POP",), ("RETURN",)]):
        raise ValueError("custom crop state definition")
    return int(age)


def heights(owner, body, maximum):
    shape = body.pop(("getShape", SHAPE), None)
    if shape is None:
        return [2 * (age + 1) for age in range(maximum + 1)]
    # A single full-width box per age. Anything else could change reach or targeting.
    code = body.pop(("<clinit>", "()V"), [])
    if (not shape or shape[0][:2] != ("GETSTATIC", owner) or shape[0][3] != f"[L{VOXEL};"
            or shape[1:] != [("ALOAD_1",), ("ALOAD_0",), ("INVOKEVIRTUAL", owner, "getAgeProperty", "()" + AGE),
                             ("INVOKEVIRTUAL", STATE, "getValue", f"(L{PROPERTY};)Ljava/lang/Comparable;"),
                             ("CHECKCAST", "java/lang/Integer"), ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"),
                             ("AALOAD",), ("ARETURN",)]
            or code[:2] != [("INT", str(maximum + 1)), ("ANEWARRAY", VOXEL)]
            or code[-2:] != [("PUTSTATIC", *shape[0][1:]), ("RETURN",)]
            or len(code) != 4 + 10 * (maximum + 1)):
        raise ValueError("custom crop outline")
    result = []
    for age in range(maximum + 1):
        start = 2 + 10 * age
        box = code[start:start + 10]
        if (box[:2] != [("DUP",), ("INT", str(age))]
                or box[2:6] != [("DOUBLE", "0.0")] * 3 + [("DOUBLE", "16.0")]
                or box[6][0] != "DOUBLE" or not 0 < float(box[6][1]) <= 16
                or box[7:] != [("DOUBLE", "16.0"), ("INVOKESTATIC", BLOCK, "box", f"(DDDDDD)L{VOXEL};"), ("AASTORE",)]):
            raise ValueError("custom crop box")
        result.append(float(box[6][1]))
    return result


def crop_class(owner, methods):
    body = {k[1:]: v for k, v in methods.items() if k[0] == owner and k[1] != "<crop>"}
    if body.pop(("<init>", CTOR), []) != [
            ("ALOAD_0",), ("ALOAD_1",), ("INVOKESPECIAL", CROP, "<init>", CTOR), ("RETURN",)]:
        raise ValueError("custom crop constructor")
    seed = body.pop(("getBaseSeedId", f"()L{ITEM_LIKE};"), [])
    if (len(seed) != 4 or seed[0][0] != "GETSTATIC" or seed[0][3] not in {SUPPLIER, f"L{DEFERRED_ITEM};"}
            or seed[1] != (GET if seed[0][3] == SUPPLIER else
                           ("INVOKEVIRTUAL", DEFERRED_ITEM, "get", "()Ljava/lang/Object;"))
            or seed[2:] != [("CHECKCAST", ITEM_LIKE), ("ARETURN",)]):
        raise ValueError("custom base seed")
    maximum = age_property(owner, body)
    outline = heights(owner, body, maximum)
    if body:
        raise ValueError("custom crop method " + min(body)[0])
    return seed[0][1:], maximum, outline


def block_factory(code, owner):
    optional = [("INVOKEVIRTUAL", SETTINGS, name, f"()L{SETTINGS};") for name in ("noOcclusion", "noCollission")]
    if (len(code) < 6 or code[1] != ("DUP",) or code[2] not in {
            ("GETSTATIC", BASE + "Blocks", name, f"L{BLOCK};") for name in ("WHEAT", "CARROTS")}
            or code[3] != ("INVOKESTATIC", SETTINGS, "ofFullCopy", f"(L{BEHAVIOUR};)L{SETTINGS};")
            or code[4:-2] not in ([], optional)
            or code[-2:] != [("INVOKESPECIAL", owner, "<init>", CTOR), ("ARETURN",)]):
        raise ValueError("custom crop properties")
    return code[2][2].lower()


def seed_item(reg, methods, ns, path, factory, field, values, holders):
    code = methods.get(factory, [])
    if not field or field[2] not in {SUPPLIER, f"L{DEFERRED};"}:
        raise ValueError("unresolved crop block field")
    get = GET if field[2] == SUPPLIER else DEFERRED_GET
    if (code[:5] != [("NEW", SEED), ("DUP",), ("GETSTATIC", *field), get, ("CHECKCAST",)]
            or code[-2:] != [("INVOKESPECIAL", SEED, "<init>", f"(L{BLOCK};L{port_items.PROPS};)V"), ("ARETURN",)]):
        raise ValueError("seed does not plant this crop")
    components, meat = port_items.properties(code[5:-2], methods, values, holders=holders)
    if meat or "minecraft:use_remainder" in components:
        raise ValueError("custom seed properties")
    return dict(label=port_items.item_label(reg, ns, path), model=f"{ns}:item/{path}",
                factory=list(factory), components=components)


def models(reg, key, maximum):
    data, _ = decode(reg.states.get(key, b"{}"), key)
    if not isinstance(data, dict) or data.keys() != {"variants"}:
        raise ValueError("missing crop variants")
    variants = data["variants"]
    names = [f"age={i}" for i in range(maximum + 1)]
    if (not isinstance(variants, dict) or variants.keys() != set(names)
            or not all(isinstance(m, dict) and m.keys() == {"model"} and valid_model(reg, m)
                       for m in variants.values())):
        raise ValueError("missing or custom crop age model")
    return [variants[name]["model"] for name in names]


def harvest(release, key, seed, maximum):
    """Bound the no-Fortune harvest, keeping the release file for actual drops."""
    name = loot_path(key)
    table, raw = release.data.get(name, (None, None))
    ns, path = key.split(":")
    if (not isinstance(table, dict) or name in release.issues or table.get("type") != "minecraft:block"
            or table.keys() - {"type", "functions", "pools", "random_sequence"}
            or table.get("random_sequence", f"{ns}:blocks/{path}") != f"{ns}:blocks/{path}"):
        raise ValueError("missing or unsupported crop loot table")
    pools = table.get("pools")
    if not isinstance(pools, list) or len(pools) not in (1, 2):
        raise ValueError("custom crop loot pools")
    entries = []
    mature = [dict(condition="minecraft:block_state_property", block=key, properties={"age": str(maximum)})]
    for i, pool in enumerate(pools):
        if (not isinstance(pool, dict) or pool.keys() - {"name", "rolls", "bonus_rolls", "entries", "conditions"}
                or pool.get("rolls") != 1 or isinstance(pool["rolls"], bool) or pool.get("bonus_rolls", 0) != 0
                or isinstance(pool.get("bonus_rolls"), bool) or not isinstance(pool.get("entries"), list)
                or len(pool["entries"]) != 1 or pool.get("conditions", []) != (mature if i else [])):
            raise ValueError("custom crop loot pool")
        entries.append(pool["entries"][0])
    decay = dict(function="minecraft:explosion_decay")
    plain = dict(type="minecraft:item", name=seed)
    first = entries[0]
    produce = seed
    single = len(entries) == 1
    if table.get("functions", []) != ([] if single else [decay]):
        raise ValueError("custom crop loot functions")
    fruit = None
    if single or first != plain:
        if (not isinstance(first, dict) or first.keys() != {"type", "children"}
                or first["type"] != "minecraft:alternatives" or not isinstance(first["children"], list)
                or len(first["children"]) != 2 or not isinstance(first["children"][0], dict)
                or first["children"][1] != (dict(plain, functions=[decay]) if single else plain)):
            raise ValueError("custom immature harvest")
        fruit = first["children"][0]
        produce = fruit.get("name")
        if (not isinstance(produce, str) or not produce.startswith(ns + ":")
                or resource(ns, produce.split(":", 1)[1]) != produce):
            raise ValueError("invalid crop produce")
        if not single and fruit != dict(plain, name=produce, conditions=mature):
            raise ValueError("custom mature harvest")
    bonus = fruit if single else entries[1]
    if not isinstance(bonus, dict):
        raise ValueError("invalid crop bonus")
    for extra in (2, 3):
        fortune = dict(function="minecraft:apply_bonus", enchantment="minecraft:fortune",
                       formula="minecraft:binomial_with_bonus_count", parameters=dict(extra=extra, probability=0.5714286))
        if bonus == (dict(plain, name=produce, conditions=mature, functions=[fortune, decay]) if single
                     else dict(plain, functions=[fortune])):
            drops = {produce: [1, 1 + extra if single else 1]}
            if not single:
                count = 2 if seed == produce else 1
                drops[seed] = [count, count + extra]
            return drops, hashlib.sha256(raw).hexdigest()
    raise ValueError("custom crop bonus")


def analyze(reg, methods, release, items, holders=None):
    owners = {k[0] for k in methods if k[1] == "<crop>"}
    if not owners:
        return {}, {}
    versioned = class_members(release.hashes).numeric_shadows
    by_field, generated, skipped = {}, {}, {}
    bound = fields(methods)
    declarations = list(port_items.declarations(methods))
    counts = Counter((ns, path) for ns, path, _, _ in declarations)
    for ns, path, factory, modifiers in declarations:
        if not modifiers and counts[ns, path] == 1 and (field := bound.get((path, factory))):
            by_field[field] = ns, path, factory
    blocks = list(block_declarations(methods))
    block_counts = Counter((ns, path) for ns, path, *_ in blocks)
    values = port_items.foods(methods, holders)
    for ns, path, factory, paired, _ in blocks:
        code = methods.get(factory, [])
        if not code or code[0][0] != "NEW" or (owner := code[0][1]) not in owners:
            continue
        key = f"{ns}:{path}"
        try:
            resource(ns, path)
            if paired or block_counts[ns, path] != 1:
                raise ValueError("ambiguous crop registration")
            if owner in versioned:
                raise ValueError("version-specific crop behavior owner")
            base = block_factory(code, owner)
            field, maximum, outline = crop_class(owner, methods)
            if field not in by_field or by_field[field][0] != ns:
                raise ValueError("unresolved crop seed registration")
            _, seed_path, item_factory = by_field[field]
            seed = resource(ns, seed_path)
            if seed in items:
                raise ValueError("conflicting crop seed registration")
            item = seed_item(reg, methods, ns, seed_path, item_factory, bound.get((path, factory)), values, holders)
            variants = models(reg, key, maximum)
            drops, digest = harvest(release, key, seed, maximum)
            if missing := drops.keys() - items.keys() - {seed}:
                raise ValueError("unavailable crop produce " + min(missing))
            translation = f"block.{ns}.{path.replace('/', '.')}"
            label = reg.labels.get(ns, {}).get(translation, translation)
            if not isinstance(label, str) or not label or len(label) > 256 or not label.isprintable():
                raise ValueError("missing or invalid crop label")
            generated[key] = dict(label=label, factory=list(factory), owner=owner, base=base, seed=seed, item=item,
                                  max_age=maximum, heights=outline, models=variants, drops=drops, loot_sha256=digest)
        except ValueError as error:
            skipped[key] = str(error)
    return generated, skipped


def attach(reg, methods, release, result, holders=None):
    """Union seed components only when the project will register their behavior."""
    items, item_skips = result["items"]
    _, block_skips = result["blocks"]
    crops, skipped = analyze(reg, methods, release, items, holders)
    for key, crop in crops.items():
        items[crop["seed"]] = crop.pop("item")
        item_skips.pop(crop["seed"], None)
        block_skips.pop(key, None)
    for key in skipped:
        block_skips.pop(key, None)
    result["crops"] = crops, skipped


def outputs(port, release, crops, items):
    rows, files = [], {}
    for key, crop in sorted(crops.items()):
        fields = dict(id=key, label=crop["label"], seed=crop["seed"], item_model=items[crop["seed"]]["model"],
                      physical="minecraft:" + crop["base"])
        args = ", ".join(f"{k}: {json.dumps(v, ensure_ascii=False)}" for k, v in fields.items())
        ages = ",\n".join(f'        ("age={age}", "{model}", {float(height)})'
                          for age, (model, height) in enumerate(zip(crop["models"], crop["heights"], strict=True)))
        rows.append(f"    Crop {{ {args}, ages: &[\n{ages},\n    ] }},")
        name = loot_path(key)
        files[port / "resources/data" / name] = release.data[name][1]
    template = Path(__file__).with_suffix(".rs.in").read_text(encoding="utf-8")
    files[port / OUTPUT] = template.replace("@CROPS@", "\n".join(rows)).encode()
    return files


def steps(crops):
    if not crops:
        return
    check = "await-cmd 5 ^Test passed$ && execute "
    yield from ["cmd gamerule minecraft:random_tick_speed 0", "cmd gamemode survival crafter", "bot hotbar 0",
                "cmd fill 3 151 1 5 151 4 minecraft:stone", "cmd fill 3 152 1 5 155 4 minecraft:air",
                "cmd setblock 4 151 3 minecraft:farmland[moisture=7]", "cmd setblock 4 155 3 minecraft:glowstone"]
    for key, crop in sorted(crops.items()):
        seed, maximum = crop["seed"], crop["max_age"]
        here = f"block 4 152 3 {key}"
        yield from [
            f"# Plant and harvest {key}", "cmd clear crafter",
            f"cmd item replace entity crafter hotbar.0 with {seed} 2",
            f"await-cmd 5 ^Found 2 matching item && clear crafter {seed} 0",
            "bot use 3 151 3 up", "bot use 4 151 3 up",
            check + f"if {here}[age=0] if block 3 152 3 minecraft:air",
            f"await-cmd 5 ^Found 1 matching item && clear crafter {seed} 0",
            "cmd clear crafter", "cmd loot give crafter mine 4 152 3 minecraft:iron_hoe",
            f"await-cmd 5 ^Found 1 matching item && clear crafter {seed} 0",
            "cmd item replace entity crafter hotbar.0 with minecraft:bone_meal 6",
            "await-cmd 5 ^Found 6 matching item && clear crafter minecraft:bone_meal 0",
            "bot use 4 152 3 up",
            check + f"if {here} " + " ".join(f"unless {here}[age={age}]" for age in range(maximum + 1)
                                           if age < 2 or age > 5),
            "await-cmd 5 ^Found 5 matching item && clear crafter minecraft:bone_meal 0",
        ]
        # Even the minimum increase of two will have matured this plant.
        yield from ["bot use 4 152 3 up"] * (maximum // 2)
        yield check + f"if {here}[age={maximum}]"
        yield "cmd item replace entity crafter hotbar.0 with minecraft:bone_meal 1"
        yield "await-cmd 5 ^Found 1 matching item && clear crafter minecraft:bone_meal 0"
        yield "bot use 4 152 3 up"
        yield "wait 0.2"
        yield "await-cmd 5 ^Found 1 matching item && clear crafter minecraft:bone_meal 0"
        yield "cmd clear crafter"
        yield "cmd loot give crafter mine 4 152 3 minecraft:iron_hoe"
        for drop, (low, high) in sorted(crop["drops"].items()):
            count = str(low) if low == high else f"[{low}-{high}]"
            yield f"await-cmd 5 ^Found {count} matching item && clear crafter {drop} 0"
        yield from [
            f"cmd setblock 4 152 3 {key}[age={maximum - 1}]",
            'cmd setblock 5 152 3 minecraft:dispenser[facing=west]{Items:[{Slot:0b,id:"minecraft:bone_meal",count:2}]}',
            "cmd setblock 6 152 3 minecraft:redstone_block",
            check + f"if {here}[age={maximum}] if data block 5 152 3 " + 'Items[{Slot:0b,id:"minecraft:bone_meal",count:1}]',
            "cmd setblock 6 152 3 minecraft:air",
            "cmd setblock 5 152 3 minecraft:air",
        ]
        yield "cmd setblock 4 151 3 minecraft:stone"
        yield check + "if block 4 152 3 minecraft:air"
        yield "cmd kill @e[type=minecraft:item,x=3,y=151,z=2,dx=3,dy=3,dz=3]"
        yield "cmd setblock 4 151 3 minecraft:farmland[moisture=7]"
    yield "cmd setblock 4 155 3 minecraft:air"
    yield "cmd gamerule minecraft:random_tick_speed 3"
