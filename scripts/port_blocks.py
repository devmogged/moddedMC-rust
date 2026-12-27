"""Read ordinary block and block item registrations together, without loading a mod."""

import hashlib
import json
import math
import re
import zipfile
from collections import Counter, defaultdict
from functools import cache
from itertools import product
from pathlib import Path

import port_forge_blocks as forge
import port_wrappers
from port_classfile import (builder_call, class_members, control_edges as _saved_control,
                            control_predecessors, control_reachable as _saved_reachable, dense_array_rows,
                            initializers, linear_predecessors, method_parameters, owner_method_items,
                            owned_control_scope as _saved_scope, parameter_slots)
from port_items import NEO, PROPS, REGISTERS, Registrations, declarations, method_groups, properties, registries
from port_jar import AMBIGUOUS, MAX_MEMBER, Release, decode, identifier, reason, resource_keys, tag_member

BASE = "net/minecraft/world/level/block/"
BLOCK = forge.BLOCK
BLOCK_ITEM = forge.BLOCK_ITEM
BEHAVIOUR = BASE + "state/BlockBehaviour"
SETTINGS = BEHAVIOUR + "$Properties"
SOUND = BASE + "SoundType"
STATE = BASE + "state/BlockState"
GET = ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;")
DEFERRED = port_wrappers.DEFERRED_BLOCK
DEFERRED_GET = ("INVOKEVIRTUAL", DEFERRED, "get", "()Ljava/lang/Object;")
FORGE_GET = ("INVOKEVIRTUAL", forge.HOLDER[1:-1], "get", "()Ljava/lang/Object;")
COLOR = "net/minecraft/world/level/material/MapColor"
INSTRUMENT = BASE + "state/properties/NoteBlockInstrument"
ALIASES = {SETTINGS: forge.MATERIAL, COLOR: forge.COLORS, SOUND: forge.SOUNDS}
SHAPES = {BASE + name: kind for name, kind in (
    ("Block", "cube"), ("RotatedPillarBlock", "pillar"), ("SlabBlock", "slab"),
    ("StairBlock", "stairs"), ("WallBlock", "wall"),
)}


class BlockRegistrations(Registrations):
    markers = (*Registrations.markers, f"L{SETTINGS};".encode(), f"(L{STATE};)I".encode())

    def __init__(self):
        super().__init__()
        self.tables = False
        self.states = {}
        self.block_models = set()

    def wants_release_member(self, kind, name):
        if super().wants_release_member(kind, name):
            return True
        return kind == "assets" and (
            re.fullmatch(r"assets/([a-z0-9_.-]+)/blockstates/(.+)\.json", name) is not None
            or re.fullmatch(r"assets/([a-z0-9_.-]+)/models/block/(.+)\.json", name) is not None
        )

    def __call__(self, kind, name, raw):
        super().__call__(kind, name, raw)
        if (kind == "class" and port_wrappers.PUZZLES.encode() in raw and b"registerBlockItem" in raw
                and b"\x01\x00\x0dregisterBlock" in raw and not name.startswith("META-INF/")):
            self.tables = True
        if kind != "assets":
            return
        if match := re.fullmatch(r"assets/([a-z0-9_.-]+)/blockstates/(.+)\.json", name):
            self.states[f"{match[1]}:{match[2]}"] = raw
        elif match := re.fullmatch(r"assets/([a-z0-9_.-]+)/models/block/(.+)\.json", name):
            self.block_models.add(f"{match[1]}:block/{match[2]}")


def plain_item(body, holder, methods, get=GET):
    if (body[:5] != [("NEW", BLOCK_ITEM), ("DUP",), holder, get, ("CHECKCAST",)]
            or body[-2:] != [("INVOKESPECIAL", BLOCK_ITEM, "<init>", f"(L{BLOCK};L{PROPS};)V"), ("ARETURN",)]):
        return False
    try:
        components, _ = properties(body[5:-2], methods, {})
        return not components
    except ValueError:
        return False


def registration(op):
    return (op[0] == "INVOKEVIRTUAL" and op[1] in REGISTERS | {NEO + "$Blocks"}
            and op[2] == "register" and op[3].startswith("(Ljava/lang/String;Ljava/util/function/Supplier;)"))


def paired_helper(body, methods, blocks, items):
    # Register the block, pass the same name and returned holder to a block item helper,
    # then return the original holder. Follow the captured supplier into its constructor.
    if (len(body) != 11 or body[0][0] != "GETSTATIC" or body[1:3] != [("ALOAD_0",), ("ALOAD_1",)]
            or not registration(body[3]) or body[4:7] != [("ASTORE_2",), ("ALOAD_0",), ("ALOAD_2",)]
            or body[7][0] != "INVOKESTATIC" or body[8:] != [("POP",), ("ALOAD_2",), ("ARETURN",)]):
        return None
    ns = blocks.get(body[0][1:])
    helper = methods.get(body[7][1:], [])
    if (not ns or len(helper) != 6 or helper[0][0] != "GETSTATIC" or items.get(helper[0][1:]) != ns
            or helper[1:3] != [("ALOAD_0",), ("ALOAD_1",)] or helper[3][0] != "CAPTURE"
            or not registration(helper[4]) or helper[5] != ("ARETURN",)):
        return None
    return ns if plain_item(methods.get(helper[3][1:], []), ("ALOAD_0",), methods) else None


def deferred_helper(body, methods, blocks, items):
    """Follow a helper passing its new block to a function that returns the item supplier."""
    if (len(body) != 5 or body[:2] != [("ALOAD_0",), ("ALOAD_1",)] or body[2][0] != "FACTORY"
            or body[3][0] != "INVOKESTATIC" or body[4] != ("ARETURN",)):
        return None
    base = methods.get(body[3][1:], [])
    if (len(base) != 15 or base[0][0] != "GETSTATIC" or base[1:3] != body[:2]
            or not registration(base[3]) or base[4] != ("ASTORE_3",) or base[5][0] != "GETSTATIC"
            or base[6:11] != [("ALOAD_0",), ("ALOAD_2",), ("ALOAD_3",),
                              ("INVOKEINTERFACE", "java/util/function/Function", "apply",
                               "(Ljava/lang/Object;)Ljava/lang/Object;"), ("CHECKCAST",)]
            or not registration(base[11]) or base[12:] != [("POP",), ("ALOAD_3",), ("ARETURN",)]):
        return None
    ns = blocks.get(base[0][1:])
    factory = methods.get(body[2][1:], [])
    if (not ns or items.get(base[5][1:]) != ns or len(factory) != 3 or factory[0] != ("ALOAD_0",)
            or factory[1][0] != "CAPTURE" or factory[2] != ("ARETURN",)):
        return None
    return ns, methods.get(factory[1][1:], [])


def deferred_item(body, holder, fields, methods):
    # Compare only identities of known, distinct registered fields. A test
    # against an alias or an unknown value must never select the default item.
    if holder not in fields:
        return False
    local, i = ("ALOAD_0",), 0
    if body[:4] == [local, ("INVOKESTATIC", "java/util/Objects", "requireNonNull",
                           "(Ljava/lang/Object;)Ljava/lang/Object;"), ("CHECKCAST",), ("ASTORE_1",)]:
        local, i = ("ALOAD_1",), 4
    while i + 2 < len(body) and body[i] == local:
        field, test = body[i + 1:i + 3]
        if (field[0] != "GETSTATIC" or field[1:] not in fields or len(test) != 2
                or test[0] not in {"IF_ACMPEQ", "IF_ACMPNE"} or not i + 2 < int(test[1]) < len(body)):
            return False
        jump = (holder == field[1:]) == (test[0] == "IF_ACMPEQ")
        i = int(test[1]) if jump else i + 3
    end = next((j for j in range(i, len(body)) if body[j] == ("ARETURN",)), len(body))
    return plain_item(body[i:end + 1], local, methods, DEFERRED_GET)


def block_declarations(methods):
    blocks = registries(methods, "BLOCK")
    items = registries(methods, "ITEM")
    by_id = defaultdict(list)
    for ns, path, factory, modifiers in declarations(methods):
        by_id[ns, path].append(methods.get(factory, []) if modifiers == [] else [])
    for ns, path, factory, paired in forge.declarations(methods, blocks, items):
        yield ns, path, factory, paired and not by_id[ns, path], None
    for ns, path, factory, field in port_wrappers.locations(methods, blocks):
        item = by_id[ns, path]
        paired = (len(item) == 1 and field is not None and field[2] == port_wrappers.SUPPLIER
                  and (field[0], "<constant>", field[1]) in methods
                  and plain_item(item[0], ("GETSTATIC", *field), methods))
        yield ns, path, factory, paired, None
    helpers = {key: ns for key, body in methods.items()
               if (ns := paired_helper(body, methods, blocks, items))}
    deferred = {key: result for key, body in methods.items()
                if (result := deferred_helper(body, methods, blocks, items))}
    tab_items = port_wrappers.tab_blocks(methods, items)
    for code in initializers(methods):
        fields = {}
        for i, op in enumerate(code):
            if op[0] != "PUTSTATIC" or op[3] != f"L{DEFERRED};":
                continue
            field = op[1:]
            if (field not in fields and i >= 3 and code[i - 3][0] == "STRING"
                    and code[i - 2][0] == "SUPPLIER" and code[i - 1][0] == "INVOKESTATIC"
                    and code[i - 1][1:] in deferred):
                fields[field] = code[i - 3][1]
            else:
                fields[field] = None
        names = Counter(fields.values())
        unique = {field for field, name in fields.items() if name is not None and names[name] == 1}
        for i, op in enumerate(code):
            if i < 2 or code[i - 1][0] != "SUPPLIER" or code[i - 2][0] != "STRING":
                continue
            path, factory = code[i - 2][1], code[i - 1][1:]
            field = code[i + 1][1:] if i + 1 < len(code) and code[i + 1][0] == "PUTSTATIC" else None
            if op[0] == "INVOKESTATIC" and (ns := helpers.get(op[1:])):
                paired = not by_id[ns, path]
            elif op[0] == "INVOKESTATIC" and op[1:] in deferred:
                ns, body = deferred[op[1:]]
                paired = not by_id[ns, path] and deferred_item(body, field, unique, methods)
            elif (i >= 3 and registration(op) and code[i - 3][0] == "GETSTATIC"
                  and (ns := blocks.get(code[i - 3][1:]))):
                item = by_id[ns, path]
                getter = DEFERRED_GET if field and field[2] == f"L{DEFERRED};" else GET
                if tab := tab_items.get(field):
                    paired = (not item and len(tab) == 1 and tab[0][0] == ns
                              and plain_item(tab[0][1], ("ALOAD_0",), methods, DEFERRED_GET))
                else:
                    paired = (len(item) == 1 and field is not None
                              and plain_item(item[0], ("GETSTATIC", *field), methods, getter))
            else:
                continue
            yield ns, path, factory, paired, field if field in unique else None


def _donor_properties(block, state):
    # Match pumpkin-codegen's block defaults and the TOOL_REQUIRED bit in BlockState.
    sound = state.get("sound_type", block.get("sound_type"))
    flags = block["block_flags"] | state["state_flags"]
    return sound, bool(flags & (1 << 2))


@cache
def templates(*, materials_only=False):
    data = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets/blocks.json"
    raw = json.loads(data.read_text(encoding="utf-8"))
    blocks, sounds = {}, {}
    axes = next(b["properties"] for b in raw["blocks"] if b["name"] == "oak_log")
    cube = raw["shapes"].index({"min": [0, 0, 0], "max": [1, 1, 1]})
    for block in raw["blocks"]:
        state = next(s for s in block["states"] if s["id"] == block["default_state_id"])
        name = "minecraft:" + block["name"]
        sound, tool = _donor_properties(block, state)
        if sound is not None:
            key = raw["sound_types"][sound]["name"].removeprefix("minecraft:").upper()
            sounds.setdefault(key, name)
        pillar = block["properties"] == axes and len(block["states"]) == 3
        # A registered machine keeps its own geometry. A material donor need
        # not be a cube, but all of its states must agree on the projected flags.
        if materials_only:
            if any(_donor_properties(block, v) != (sound, tool) for v in block["states"]):
                continue
        elif block.get("block_entity_type") is not None or (block["properties"] and not pillar):
            continue
        elif any(s["collision_shapes"] != [cube] or s["outline_shapes"] != [cube] for s in block["states"]):
            continue
        blocks[block["name"].upper()] = {
            "template": name, "hardness": block["hardness"], "resistance": block["blast_resistance"],
            "tool": tool, "sound": name,
        }
        if materials_only:
            blocks[block["name"].upper()]["donor_map_color"] = block["map_color"]
        if state["luminance"]:
            blocks[block["name"].upper()]["emission"] = state["luminance"]
        if pillar:
            blocks[block["name"].upper()]["axis"] = True
    return blocks, sounds


@cache
def color_ids():
    path = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets/map_colors.json"
    return {entry["name"]: entry["id"] for entry in json.loads(path.read_bytes())}


@cache
def colors():
    return {name.upper(): name for name in color_ids()}


def unchanged_builder(call, methods):
    """A sibling subclass may customize its own state, but must forward the shared builder intact."""
    if call[0] != "INVOKESPECIAL" or call[2] != "<init>":
        return False
    if call[1] in SHAPES or call[1] == BASE + "FenceBlock":
        return True
    code = methods.get(call[1:], [])
    if call[3] in {f"(L{SETTINGS};)V", f"(L{SETTINGS};Z)V"}:
        index, args = 2, f"(L{SETTINGS};)V"
    elif call[3] == f"(L{STATE};L{SETTINGS};)V":
        index, args = 3, call[3]
    else:
        return False
    if len(code) <= index or code[:index] != [(f"ALOAD_{n}",) for n in range(index)]:
        return False
    parent = code[index]
    return (parent[0] == "INVOKESPECIAL" and parent[1] in SHAPES.keys() | {BASE + "DirectionalBlock"}
            and parent[2:] == ("<init>", args)
            and not any(op[0] in {f"ALOAD_{index - 1}", "ALOAD", "ALOAD_W"} for op in code[index+1:]))


def shared_properties(methods, release):
    """Resolve shared builders, fixed light functions and single-assignment strength fields."""
    found = {}
    strengths = {}
    lights = {}
    for key, code in methods.items():
        if (key[2] == f"(L{STATE};)I" and len(code) == 2 and code[0][0] == "INT"
                and code[1] == ("IRETURN",) and 0 <= int(code[0][1]) <= 15):
            lights[key] = ("EMISSION", code[0][1])
    for code in initializers(methods):
        start = None
        for i, op in enumerate(code):
            if (op[:2] == ("INVOKESTATIC", SETTINGS) and op[2] in {"of", "m_284310_"}
                    and op[3] == f"()L{SETTINGS};"):
                start = i
            if op[0] == "PUTSTATIC":
                if (op[3] == f"L{SETTINGS};" and (op[1], "<builder>", op[2]) in methods
                        and start is not None and i - start <= 64):
                    field = op[1:]
                    found[field] = code[start:i] if field not in found else None
                elif (op[3] == "F" and i and code[i-1][0] == "FLOAT" and (op[1], "<strength>", op[2]) in methods):
                    strengths[op[1:]] = code[i-1]
                start = None
    reads = Counter()
    for code in methods.values():
        for i, op in enumerate(code):
            if op[0] == "GETSTATIC" and op[1:] in found:
                # A final reference can still point to a mutable builder.
                reads[op[1:]] += 1
                if not any(unchanged_builder(step, methods) and all(v[0] == "INT" for v in code[i+1:j])
                           for j, step in enumerate(code[i+1:i+4], i+1)):
                    found.pop(op[1:])
    for owner, field, desc in list(found):
        key = owner, field, desc
        if methods[owner, "<builder>", field] != [("READS", str(reads[key]))]:
            found.pop(key)
    # Decline mutable defaults referenced by a different class, including
    # code outside the JDK reader's registry-method selection.
    used = {op[1:] for code in methods.values() for op in code if op[0] == "GETSTATIC"}
    fields = (found.keys() | strengths.keys()) & used
    if len(fields) > 256 or len({f[0] for f in fields}) > 16:
        return {}, {}, lights
    if fields:
        references = defaultdict(dict)
        for field in fields:
            references[field[0].encode()][field[1].encode()] = field
        with zipfile.ZipFile(release.source_path) as archive:
            for (kind, path), digest in release.hashes.items():
                if kind != "class":
                    continue
                try:
                    info = archive.getinfo(path)
                except KeyError as error:
                    raise ValueError("class missing during block analysis") from error
                if info.file_size > MAX_MEMBER:
                    raise ValueError("oversized class while resolving shared properties")
                raw = archive.read(info)
                if hashlib.sha256(raw).hexdigest() != digest:
                    raise ValueError("class changed during block analysis")
                for owner, names in references.items():
                    if owner in raw and path != owner.decode() + ".class":
                        for name, field in names.items():
                            if name in raw:
                                strengths.pop(field, None)
                                found.pop(field, None)
    return found, strengths, lights


def named(op):
    if len(op) == 4:
        opcode, owner, name, descriptor = op
        aliases = ALIASES.get(owner)
        if aliases and name in aliases:
            return opcode, owner, aliases[name], descriptor
    return op


def material(chain, known, kind):
    profile = kind == "material_only"
    blocks, sounds = templates(materials_only=profile)
    chain = [named(op) for op in chain]
    copy = ("INVOKESTATIC", SETTINGS, "ofFullCopy", f"(L{BEHAVIOUR};)L{SETTINGS};")
    if (len(chain) >= 2 and chain[0][:2] == ("GETSTATIC", BASE + "Blocks")
            and chain[0][3] == f"L{BLOCK};" and chain[1] == copy):
        source = blocks.get(chain[0][2])
        if not source or source.get("axis") and kind != "pillar" and not profile:
            raise ValueError("unsupported material " + chain[0][2])
        spec, i = dict(source), 2
    elif (len(chain) >= 4 and chain[0][0] == "GETSTATIC" and chain[1] == DEFERRED_GET
          and chain[2:4] == [("CHECKCAST",), copy]):
        if chain[0][1:] not in known:
            raise ValueError("unresolved block material " + chain[0][2])
        spec, i = dict(known[chain[0][1:]]), 4
    elif chain and chain[0] == ("INVOKESTATIC", SETTINGS, "of", f"()L{SETTINGS};"):
        # Cake supplies a harp without inheriting the diamond block's tool
        # tier. Its collision shape must never replace the physical cube.
        spec = {"template": "minecraft:diamond_block", "material": "minecraft:cake",
                "tool": False, "sound": "minecraft:stone"}
        i = 1
    else:
        raise ValueError("custom block properties")
    while i < len(chain):
        op = chain[i]
        if builder_call(op, SETTINGS, {"requiresCorrectToolForDrops"}):
            spec["tool"] = True
        elif profile and builder_call(op, SETTINGS, {"noOcclusion", "forceSolidOff", "noCollission"}):
            # Geometry remains the block owner's native state/model/shape.
            pass
        elif kind == "wall" and builder_call(op, SETTINGS, {"forceSolidOn"}):
            # The cobblestone wall template is solid in all 324 states.
            pass
        elif (i + 1 < len(chain) and op[0] == "EMISSION"
              and builder_call(chain[i + 1], SETTINGS, {"lightLevel"}, "Ljava/util/function/ToIntFunction;")):
            spec["emission"] = int(op[1])
            i += 1
        elif (i + 1 < len(chain) and op[:2] == ("GETSTATIC", COLOR) and op[2] in colors()
              and builder_call(chain[i + 1], SETTINGS, {"mapColor"}, f"L{COLOR};")):
            spec["map_color"] = colors()[op[2]]
            i += 1
        elif (i + 1 < len(chain) and op[:2] == ("GETSTATIC", INSTRUMENT)
              and builder_call(chain[i + 1], SETTINGS, {"instrument"}, f"L{INSTRUMENT};")):
            template = {"BASEDRUM": "stone", "BIT": "emerald_block", "HARP": "cake",
                        "BASS": "oak_planks", "SNARE": "sand"}.get(op[2])
            if not template or "map_color" not in spec or spec.get("axis"):
                raise ValueError("unsupported instrument or implicit map color")
            spec["material"] = "minecraft:" + template
            i += 1
        elif (i + 1 < len(chain) and op[:2] == ("GETSTATIC", SOUND) and op[2] in sounds
              and builder_call(chain[i + 1], SETTINGS, {"sound"}, f"L{SOUND};")):
            spec["sound"] = sounds[op[2]]
            i += 1
        elif op[0] == "FLOAT" and i + 1 < len(chain):
            hardness = resistance = float(op[1])
            i += 1
            args = "F"
            if chain[i][0] == "FLOAT" and i + 1 < len(chain):
                args = "FF"
                resistance = float(chain[i][1])
                i += 1
            if not builder_call(chain[i], SETTINGS, {"strength"}, args) or min(hardness, resistance) < 0:
                raise ValueError("unsupported strength")
            spec.update(hardness=hardness, resistance=resistance)
        else:
            raise ValueError("custom block property chain")
        i += 1
    if chain[0][0] == "INVOKESTATIC" and not {"hardness", "map_color"} <= spec.keys():
        raise ValueError("implicit block strength or map color")
    return spec


def constructor(code, known, shared=None):
    if len(code) < 5 or code[0][0] != "NEW" or code[1] != ("DUP",):
        raise ValueError("unresolved block factory")
    owner = code[0][1]
    if owner not in SHAPES:
        raise ValueError("custom block " + owner)
    kind = SHAPES[owner]
    args = f"L{SETTINGS};"
    start = 2
    if kind == "stairs":
        if (len(code) < 9 or code[2][0] != "GETSTATIC" or code[3] not in (GET, DEFERRED_GET, FORGE_GET)
                or code[4] != ("CHECKCAST",) or code[5][:2] != ("INVOKEVIRTUAL", BLOCK)
                or code[5][2] not in {"defaultBlockState", "m_49966_"} or code[5][3] != f"()L{STATE};"):
            raise ValueError("custom stair base")
        start, args = 6, f"L{STATE};" + args
    if code[-2:] != [("INVOKESPECIAL", owner, "<init>", f"({args})V"), ("ARETURN",)]:
        raise ValueError("custom block constructor")
    builders, strengths, lights = shared or ({}, {}, {})
    chain = code[start:-2]
    if len(chain) == 1 and chain[0][0] == "GETSTATIC" and chain[0][3] == f"L{SETTINGS};":
        chain = builders.get(chain[0][1:])
        if not chain:
            raise ValueError("unresolved shared block properties")
    chain = [strengths.get(op[1:], op) if op[0] == "GETSTATIC"
             else lights.get(op[1:], op) if op[0] == "LIGHT" else op for op in chain]
    return kind, material(chain, known, kind)


def _outline_properties(code, *, fresh, identifier=False):
    """Prove an unshifted default outline, not an occlusion or collision approximation."""
    import math

    props = f"L{SETTINGS};"
    code = [named(op) for op in code]
    if fresh:
        if code[:1] != [("INVOKESTATIC", SETTINGS, "of", f"(){props}")]:
            return False
        code = code[1:]
    if identifier:
        key = "Lnet/minecraft/resources/ResourceKey;"
        ident = "Lnet/minecraft/resources/Identifier;"
        if code[-4:] != [
            ("GETSTATIC", "net/minecraft/core/registries/Registries", "BLOCK", key),
            ("LOAD", "0"),
            ("INVOKESTATIC", key[1:-1], "create", f"({key}{ident}){key}"),
            ("INVOKEVIRTUAL", SETTINGS, "setId", f"({key}){props}"),
        ]:
            return False
        code = code[:-4]
    i = 0
    while i < len(code):
        op = code[i]
        if builder_call(op, SETTINGS, {"requiresCorrectToolForDrops"}):
            i += 1
            continue
        if (len(op) == 4 and op[0] == "GETSTATIC" and i + 1 < len(code)
                and ((op[3] == f"L{COLOR};" and op[1] == COLOR
                      and builder_call(code[i + 1], SETTINGS, {"mapColor"}, f"L{COLOR};"))
                     or (op[3] == f"L{SOUND};"
                         and builder_call(code[i + 1], SETTINGS, {"sound"}, f"L{SOUND};")))):
            i += 2
            continue
        n = i
        while n < min(i + 2, len(code)) and code[n][:1] == ("FLOAT",):
            if len(code[n]) != 2 or not math.isfinite(float(code[n][1])):
                return False
            n += 1
        if n > i and n < len(code) and builder_call(code[n], SETTINGS, {"strength"}, "F" * (n - i)):
            i = n + 1
            continue
        # Offset functions and opaque/custom mutators cannot prove an outline.
        return False
    return True


def _outline_plain_factory(body):
    return (body[:2] == [("NEW", BLOCK), ("DUP",)]
            and body[-2:] == [("INVOKESPECIAL", BLOCK, "<init>", f"(L{SETTINGS};)V"), ("ARETURN",)]
            and _outline_properties(body[2:-2], fresh=True))


def _outline_registrate_chain(methods, factory, steps):
    from port_registrate import (API, BLOCK_BUILDER, BLOCK_REGISTER, BLOCK_TRANSFORM, BUILDER, TAG,
                                block_tag_transform, tag_item_transform)

    props = f"L{SETTINGS};"
    builder = f"L{BLOCK_BUILDER};"
    fn = f"L{API}/util/nullness/NonNullFunction;"
    supplier = f"L{API}/util/nullness/NonNullSupplier;"
    operator = f"L{API}/util/nullness/NonNullUnaryOperator;"
    consumer = f"L{API}/util/nullness/NonNullBiConsumer;"
    if factory != ("LAMBDA", "apply", f"(){fn}", "CONSTRUCTOR", BLOCK, "<init>", f"({props})V"):
        return False

    def literal_tags(args):
        if len(args) < 2 or args[0][:1] != ("INT",) or args[1] != ("ARRAY", TAG[1:-1]):
            return False
        count = int(args[0][1])
        return (1 <= count <= 32 and len(args) == 2 + count * 4
                and all(args[2 + 4 * i:4 + 4 * i] == [("DUP",), ("INT", str(i))]
                        and args[4 + 4 * i][:1] == ("GETSTATIC",)
                        and args[4 + 4 * i][-1] == TAG and args[5 + 4 * i] == ("AASTORE",)
                        for i in range(count)))

    receiver = BLOCK_BUILDER
    item, donor, args = False, False, []
    i = 0
    while i < len(steps):
        op = steps[i]
        if op == BLOCK_REGISTER:
            return i == len(steps) - 1 and receiver == BLOCK_BUILDER and donor and item and not args
        if op[:2] != ("INVOKEVIRTUAL", receiver):
            # The only other operations are inputs for the next reviewed builder call.
            if op[0] not in {"LAMBDA", "STRING", "INT", "ARRAY", "DUP", "GETSTATIC", "GETFIELD",
                             "AASTORE", "INVOKESTATIC", "CHECKCAST"}:
                return False
            args.append(op)
            i += 1
            continue
        method, desc = op[2:]
        if receiver == BLOCK_BUILDER and method == "initialProperties" and desc == f"({supplier}){builder}":
            if donor or len(args) != 1 or args[0][:4] != ("LAMBDA", "get", f"(){supplier}", "STATIC"):
                return False
            body = methods.get(args[0][4:], [])
            if (len(body) != 3 or body[0] != ("STATIC",) or body[-1] != ("ARETURN",)
                    or body[1][:2] != ("GETSTATIC", BASE + "Blocks")
                    or body[1][-1] != f"L{BLOCK};"
                    or body[1][2] not in {"IRON_BLOCK", "RAW_GOLD_BLOCK"}
                    or body[1][2] not in templates()[0]):
                return False
            # These exact vanilla donors have an ordinary unshifted cube default.
            # Require their complete native outline as an independent carrier check.
            donor = True
        elif receiver == BLOCK_BUILDER and method == "properties" and desc == f"({operator}){builder}":
            if len(args) != 1 or args[0][:3] != ("LAMBDA", "apply", f"(){operator}"):
                return False
            callback = args[0]
            if callback[3:5] == ("VIRTUAL", SETTINGS) and callback[-1] == f"(){props}":
                body = [("INVOKEVIRTUAL", *callback[4:])]
            else:
                body = methods.get(callback[4:], [])
                if (callback[3] != "STATIC" or callback[-1] != f"({props}){props}"
                        or body[:2] != [("STATIC",), ("LOAD", "0")] or body[-1:] != [("ARETURN",)]):
                    return False
                body = body[2:-1]
            if not _outline_properties(body, fresh=False):
                return False
        elif receiver == BLOCK_BUILDER and op == BLOCK_TRANSFORM:
            if not args or args[-1][:1] != ("INVOKESTATIC",):
                return False
            transform = args[-1]
            if len(args) == 1 and block_tag_transform(methods, transform):
                pass
            elif (not item and tag_item_transform(methods, transform)
                  and len(args) in {2, 3}
                  and args[0][:1] == ("GETSTATIC",)
                  and (len(args) == 2 or args[1][:1] == ("GETFIELD",))):
                # The existing exact tag transform returns the original block's child ItemBuilder.
                item, receiver = True, BUILDER
            else:
                return False
            expected = ("CHECKCAST", receiver)
            if steps[i + 1:i + 2] != [expected]:
                return False
            i += 1
        elif receiver == BLOCK_BUILDER and method == "simpleItem" and desc == f"(){builder}":
            if item or args:
                return False
            item = True
        elif receiver == BUILDER and method == "build" and desc == "()Ljava/lang/Object;":
            if args or steps[i + 1:i + 2] != [("CHECKCAST", BLOCK_BUILDER)]:
                return False
            receiver = BLOCK_BUILDER
            i += 1
        elif method == "tag" and desc == f"([{TAG})L{receiver};":
            if not literal_tags(args):
                return False
        elif receiver == BLOCK_BUILDER and method == "lang" and desc == f"(Ljava/lang/String;){builder}":
            if len(args) != 1 or args[0][:1] != ("STRING",):
                return False
        elif receiver == BLOCK_BUILDER and method == "blockstate" and desc == f"({consumer}){builder}":
            # Data-only blockstate provider, not a live block registration callback.
            if not (len(args) == 1 and args[0][:2] == ("LAMBDA", "accept")
                    or len(args) == 2 and args[0][:1] == ("STRING",)
                    and args[1][0] == "INVOKESTATIC" and args[1][-1] == f"(Ljava/lang/String;){consumer}"):
                return False
        else:
            return False
        args = []
        i += 1
    return False


def full_outline_materials(jar, policy, expected=None):
    """Generate item-backed default outline donors from provable released registration routes."""
    from port_factory_receivers import ClassIndex, OWNER
    from port_probe import java_ids
    from port_registrate import registered_block_chains, release_methods

    common = {"source_sha256", "namespace", "kind", "owner", "ids"}
    if not isinstance(policy, dict) or policy.get("kind") not in {"forge_plain", "registrate", "fabric_callback"}:
        raise ValueError("invalid full-outline material policy")
    kind, namespace, owner, ids = (policy.get(k) for k in ("kind", "namespace", "owner", "ids"))
    extra = {"item_registry"} if kind == "forge_plain" else {"route", "bindings"} if kind == "fabric_callback" else set()
    digest = policy.get("source_sha256")
    if (set(policy) != common | extra or not isinstance(digest, str) or not re.fullmatch("[0-9a-f]{64}", digest)
            or expected is not None and digest != expected
            or not isinstance(namespace, str) or not re.fullmatch("[a-z0-9_.-]+", namespace)
            or not isinstance(owner, str) or not OWNER.fullmatch(owner)
            or not isinstance(ids, list) or not 1 <= len(ids) <= 128
            or any(not isinstance(i, str) or not re.fullmatch("[a-z][a-z0-9_]*", i) for i in ids)
            or len(ids) != len(set(ids))):
        raise ValueError("invalid full-outline material selection")
    reader = BlockRegistrations() if kind == "forge_plain" else None
    release = Release(jar, reader, normalize=False)
    if release.sha256 != digest or namespace not in java_ids(jar):
        raise ValueError("full-outline material release or namespace changed")
    if kind == "forge_plain":
        item_registry = policy["item_registry"]
        if not isinstance(item_registry, str) or not OWNER.fullmatch(item_registry):
            raise ValueError("invalid companion item registry")
        # The compact Forge pass already recognizes the original paired helper and
        # selects its exact default item branch. Reject any shadowed reviewed class.
        shadowed = class_members(release.hashes).conservative_shadows
        if owner in shadowed or item_registry in shadowed:
            raise ValueError("versioned Forge material registry")
        methods = reader.methods()
        if not any(field[0] == item_registry and ns == namespace
                   for field, ns in registries(methods, "ITEM").items()):
            raise ValueError("unverified companion item registry")
        rows = list(block_declarations(methods))
        for name in ids:
            selected = [(factory, paired) for ns, path, factory, paired, _ in rows if (ns, path) == (namespace, name)]
            if (len(selected) != 1 or not selected[0][1] or selected[0][0][0] != owner
                    or not _outline_plain_factory(methods.get(selected[0][0], []))):
                raise ValueError("unproved plain block/item outline: " + name)
    else:
        with zipfile.ZipFile(jar) as archive:
            if kind == "registrate":
                methods = release_methods(release, archive)
                rows = registered_block_chains(methods, owner, ids, namespace=namespace)
                for name, (factory, steps) in rows.items():
                    if not _outline_registrate_chain(methods, factory, steps):
                        raise ValueError("unproved Registrate block/item outline: " + name)
            else:
                from port_factory_block_entities import fabric_outline_materials
                index = ClassIndex(archive, release.hashes, {"--tables": "<type>"}, max_classes=64)
                fabric_outline_materials(index, namespace, owner, ids, policy["route"], policy["bindings"],
                                         _outline_properties)
    result = sorted(f"{namespace}:{name}" for name in ids)
    for name, ident in zip(sorted(ids), result, strict=True):
        if ("assets", f"assets/{namespace}/blockstates/{name}.json") not in release.hashes:
            raise ValueError("missing registered default blockstate: " + ident)
        # Geometry eligibility is independent of model availability: the
        # actual renderer decides whether a default model or donor fallback
        # exists. A weighted/multipart visual cannot change this proved outline.
    return (f"# Released source SHA-256: {digest}\n" + "\n".join(result) + "\n").encode()


def simple_terrain_ids(jar, digest, registrate_provider=None):
    """Read exact released base-block factories, independent of models and item factories."""
    from contextlib import ExitStack

    import port_registrate as registrate
    from port_factories import straight
    from port_probe import java_ids

    reader = BlockRegistrations()
    registrate_owners = set()
    signature = registrate.BLOCK_FACTORY_DESCRIPTOR.encode()
    def visit(kind, name, raw):
        reader(kind, name, raw)
        if (kind == "class" and not name.startswith("META-INF/") and signature in raw
                and registrate.REGISTRATE.encode() in raw):
            registrate_owners.add(name.removesuffix(".class"))
    release = Release(jar, visit, normalize=False)
    if release.sha256 != digest:
        raise ValueError("simple terrain release does not match its pinned SHA-256")
    methods = reader.methods()
    rows = list(block_declarations(methods))
    tables, = method_groups([reader], "--tables")
    rows.extend(forge.property_wrapper_declarations(
        tables, registries(methods, "BLOCK"), registries(methods, "ITEM")))
    ids = Counter(f"{namespace}:{path}" for namespace, path, *_ in rows)
    shadowed = class_members(release.hashes).conservative_shadows
    values = []
    for namespace, path, factory, *_ in rows:
        name = f"{namespace}:{path}"
        body = methods.get(factory, [])
        if (ids[name] != 1 or name not in reader.states or factory[0] in shadowed
                or not all(identifier(part) for part in (namespace, *path.split("/")))
                or len(body) < 5 or not straight(body)):
            continue
        for owner in (BLOCK, BASE + "GrassBlock"):
            if (body[:2] == [("NEW", owner), ("DUP",)]
                    and body[-2:] == [("INVOKESPECIAL", owner, "<init>", f"(L{SETTINGS};)V"), ("ARETURN",)]):
                values.append(name)
                break
    if registrate_owners:
        with ExitStack() as stack:
            archive = stack.enter_context(zipfile.ZipFile(jar))
            local = registrate.release_methods(release, archive)
            parent = None
            if registrate_provider:
                provider_name, provider_digest = registrate_provider
                rule = dict(jar=provider_name, sha256=provider_digest, classes=[
                    "com/simibubi/create/foundation/data/ModelGen",
                    "com/simibubi/create/foundation/data/TagGen",
                ])
                peer_path, peer_release = registrate.material_dependency(jar, rule)
                peer = stack.enter_context(zipfile.ZipFile(peer_path))
                if "create" not in java_ids(peer_path):
                    raise ValueError("simple terrain provider must own Create Registrate")
                parent = registrate.material_sources(
                    release, local, peer_release, registrate.release_methods(peer_release, peer), rule["classes"])
            for name in registrate.plain_terrain_registrations(
                    local, registrate_owners - shadowed, java_ids(jar), decorations=parent):
                if name in reader.states and not ids[name]:
                    values.append(name)
    if not values:
        raise ValueError("no unique supported simple terrain constructors in this release")
    return sorted(values)


def simple_terrain_output(ids, digest, *, entityless_rust=False):
    if entityless_rust:
        header = ("// Generated by port_blocks.py --simple-terrain --entityless-rust.\n"
                  f"// Released source SHA-256: {digest}\n"
                  "// Exact vanilla base classes have no block entity factory.\n")
        prefix = "pub(crate) const ENTITYLESS: &[&str] = &["
        compact = prefix + ", ".join(f'"{name}"' for name in ids) + "];"
        if len(compact) <= 100:
            return (header + compact + "\n").encode()
        return (header + prefix + "\n"
                + "".join(f'    "{name}",\n' for name in ids) + "];\n").encode()
    rows = [{"id": name, "required": False} for name in ids]
    return (json.dumps({"replace": False, "values": rows}, indent=2) + "\n").encode()


def variant_keys(kind):
    if kind == "cube":
        return [""]
    if kind == "pillar":
        return ["axis=y", "axis=x", "axis=z"]
    if kind == "slab":
        return ["type=bottom", "type=top", "type=double"]
    return [f"facing={face},half={half},shape={shape}" for face, half, shape in product(
        ("north", "east", "south", "west"), ("bottom", "top"),
        ("straight", "inner_left", "inner_right", "outer_left", "outer_right"))]


def models(reg, key, kind):
    value, _ = decode(reg.states[key], key)
    if not isinstance(value, dict):
        raise ValueError("invalid blockstate")
    if kind == "wall":
        # The companion evaluates the full multipart file, with the post as the fallback.
        parts = value.get("multipart")
        if set(value) != {"multipart"} or not isinstance(parts, list) or not parts:
            raise ValueError("missing wall multipart")
        variants = {}
        for part in parts:
            if not isinstance(part, dict) or set(part) != {"apply", "when"} or not isinstance(part["when"], dict):
                raise ValueError("unsupported wall part")
            if part["when"] == {"up": "true"}:
                variants[""] = part["apply"]
            if not isinstance(part["apply"], dict) or not valid_model(reg, part["apply"]):
                raise ValueError("unknown wall model")
        keys = [""]
    else:
        keys = variant_keys(kind)
        variants = value.get("variants")
        if set(value) != {"variants"} or not isinstance(variants, dict):
            raise ValueError("unsupported blockstate")
        if kind == "pillar" and set(variants) == {""}:
            # Some RotatedPillarBlocks really use one model for every axis.
            variants = dict.fromkeys(keys, variants[""])
    if set(variants) != set(keys):
        raise ValueError("unexpected variants")
    result = []
    for props in keys:
        variant = variants[props]
        if isinstance(variant, list) and len(variant) == 1:
            variant = variant[0]
        if not isinstance(variant, dict) or not valid_model(reg, variant):
            raise ValueError("unresolved or weighted model")
        result.append([props, variant["model"], variant.get("x", 0), variant.get("y", 0)])
    return result


def valid_model(reg, model):
    name = model.get("model")
    return (not model.keys() - {"model", "x", "y", "uvlock"}
            and isinstance(name, str) and name in reg.block_models
            and re.fullmatch(r"[a-z0-9_.-]+:block/[a-z0-9_./-]+", name)
            and all(identifier(part) for part in name.split("/")[1:])
            and isinstance(model.get("uvlock", False), bool)
            and all(type(i) is int and i in (0, 90, 180, 270) for i in (model.get("x", 0), model.get("y", 0))))


def loot_path(key):
    ns, path = key.split(":")
    return f"{ns}/loot_table/blocks/{path}.json"


def self_drop(release, key, kind):
    """Return the expected drop count when the player breaks the fully placed block."""
    name = loot_path(key)
    table, _ = release.data.get(name, (None, None))
    if (name in release.issues or not isinstance(table, dict) or table.get("type") != "minecraft:block"
            or table.keys() - {"type", "pools", "random_sequence"}):
        raise ValueError("missing or custom loot")
    pools = table.get("pools")
    if not isinstance(pools, list) or len(pools) != 1 or not isinstance(pools[0], dict):
        raise ValueError("custom loot pools")
    pool = pools[0]
    if (pool.keys() - {"rolls", "bonus_rolls", "conditions", "entries"} or pool.get("rolls") != 1
            or pool.get("bonus_rolls", 0) != 0 or pool.get("conditions", []) not in
            ([], [{"condition": "minecraft:survives_explosion"}])):
        raise ValueError("conditional loot")
    item = {"type": "minecraft:item", "name": key}
    if pool.get("entries") == [item]:
        return 1
    if kind == "slab":
        item["functions"] = [
            {"function": "minecraft:set_count", "add": False, "count": 2, "conditions": [
                {"condition": "minecraft:block_state_property", "block": key, "properties": {"type": "double"}}]},
            {"function": "minecraft:explosion_decay"},
        ]
        if pool.get("entries") == [item]:
            return 2
    raise ValueError("custom block drop")


def provider_block_items(reg, release, providers):
    """The provider proves only default properties; the consumer must prove the typed block holder."""
    if not providers:
        return {}
    from port_factories import discover
    from port_neo_block_items import links

    tables, = method_groups([reg], "--tables")
    rows = list(discover(tables))
    for row in rows:
        owner = row["factory"][0]
        row["factory_source"] = release.hashes.get(("class", owner + ".class"))
    pairs = {}
    for pair in links(rows, tables, release.hashes):
        method = pair.get("property_factory")
        if (pair["item"] == pair["block"] and pair["item_type"] == BLOCK_ITEM
                and method in providers):
            pairs[pair["block"], pair["block_factory"]] = dict(providers[method], method=method)
    return pairs


def definitions(reg, methods, release, skipped, provider_properties=None):
    from port_table_blocks import families
    tables, failures = families(reg, release)
    skipped.update(failures)
    for key, (factory, kind, spec) in tables.items():
        yield key, factory, kind, spec
    known = {}
    shared = shared_properties(methods, release)
    external = provider_block_items(reg, release, provider_properties)
    for ns, path, factory, paired, field in block_declarations(methods):
        key = f"{ns}:{path}"
        try:
            kind, spec = constructor(methods.get(factory, []), known, shared)
            if field and kind == "cube":
                known[field] = spec
            if not paired:
                if (key, factory) not in external:
                    raise ValueError("no matching plain block item")
                spec = dict(spec, provider_properties=external[key, factory])
            yield key, factory, kind, spec
        except ValueError as error:
            yield key, factory, None, str(error)


def analyze(reg, methods, release, *, provider_properties=None):
    generated, skipped = {}, {}
    for key, factory, kind, spec in definitions(reg, methods, release, skipped, provider_properties):
        try:
            if key in generated or key in skipped:
                generated.pop(key, None)
                raise ValueError("ambiguous registration")
            ns, path = key.split(":", 1)
            if len(key) > 256 or not all(identifier(part) for part in (ns, *path.split("/"))):
                raise ValueError("invalid block ID")
            if kind is None:
                raise ValueError(spec)
            label = reg.labels.get(ns, {}).get(f"block.{ns}.{path.replace('/', '.')}")
            if label is AMBIGUOUS:
                raise ValueError("ambiguous block label")
            if not isinstance(label, str) or not label or len(label) > 256 or not label.isprintable():
                raise ValueError("missing or invalid block label")
            if key not in reg.models or key not in reg.states:
                raise ValueError("missing item model or blockstate")
            generated[key] = dict(spec, label=label, kind=kind, factory=list(factory),
                                  variants=models(reg, key, kind), drops=self_drop(release, key, kind))
        except ValueError as error:
            skipped[key] = str(error)
    return generated, skipped


def mining_members(release, name, blocks, additional=()):
    """Resolve additive mining tags over this release, including nested block families."""
    sources = (release, *additional)
    pending = [name] if any(name in source.data for source in sources) else []
    seen, known = set(), set()
    complete = True
    while pending:
        path = pending.pop()
        if path in seen:
            continue
        seen.add(path)
        supplied = False
        for source in sources:
            if path not in source.data:
                continue
            supplied = True
            value = source.data[path][0]
            if path in source.issues or reason(path, value, set()):
                if path == name and source is release:
                    raise ValueError(f"{path}: check mining tag conditions")
                complete = False
                continue
            for entry in value["values"]:
                key, _ = tag_member(entry)
                if key.startswith("#"):
                    ns, tag = key[1:].split(":")
                    pending.append(f"{ns}/tags/block/{tag}.json")
                elif key in blocks:
                    known.add(key)
        if not supplied:
            complete = False
    return known, complete


def resources(release, blocks):
    result = {loot_path(key): release.data[loot_path(key)][1] for key in blocks}
    for name in resource_keys(release.data, "tags", namespace="minecraft", section="block"):
        if not re.fullmatch(r"minecraft/tags/block/(mineable/[a-z_]+|needs_[a-z_]+_tool)\.json", name):
            continue
        ids, _ = mining_members(release, name, blocks)
        if ids:
            result[name] = (json.dumps({"values": sorted(ids)}, indent=2) + "\n").encode()
    return result


def module(blocks):
    if not blocks:
        raise ValueError("no supported block declarations")
    rows = []
    for key, spec in sorted(blocks.items()):
        ns, path = key.split(":")
        values = dict(id=key, label=spec["label"], item=f"{ns}:item/{path}", shape=spec["kind"],
                      template=spec["template"], material=spec.get("material", spec["template"]),
                      hardness=float(spec["hardness"]),
                      resistance=float(spec["resistance"]), tool=spec["tool"], sound=spec["sound"])
        fields = ", ".join(f"{k}: {json.dumps(v, ensure_ascii=False, allow_nan=False)}" for k, v in values.items())
        emission = f"Some({spec['emission']})" if "emission" in spec else "None"
        fields += f", emission: {emission}"
        color = f'Some("{spec["map_color"]}")' if "map_color" in spec else "None"
        fields += f", color: {color}, axis: {json.dumps(spec.get('axis', False))}"
        variants = ",\n".join(f'        ("{props}", "{model}", {x}, {y})'
                               for props, model, x, y in spec["variants"])
        rows.append(f"    Spec {{ {fields}, variants: &[\n{variants},\n    ] }},")
    template = Path(__file__).with_suffix(".rs.in").read_text(encoding="utf-8")
    return template.replace("@BLOCKS@", "\n".join(rows)).encode()


STATE_COUNTS = {"cube": 1, "pillar": 3, "slab": 6, "stairs": 80, "wall": 324}


def scenario(lines, blocks):
    """Place in Survival, evaluate the live loot table, then check every placement after restart."""
    if not blocks or len(blocks) > 1024:
        raise ValueError("select between 1 and 1024 blocks per trial")
    counts, reloads = [], []
    lines.extend(["cmd difficulty peaceful", "bot hotbar 0"])
    for index, (key, spec) in enumerate(sorted(blocks.items())):
        if not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", key):
            raise ValueError("invalid scenario block ID")
        kind = spec["kind"]
        counts.append(rf"registered content block {re.escape(key)} \({STATE_COUNTS[kind]} states\)")
        x, z = 4 + index % 32 * 5, 4 + index // 32 * 5
        target = f"{x} 152 {z}"
        n = {"slab": 2, "pillar": 3}.get(kind, 1)
        lines += [
            f"cmd tp tester {x}.5 152 {z - 2}.5 0 0",
            rf"await 15 \[bot\] teleported to .*{x}\.5.*152\.0.*{z - 2}\.5",
            f"cmd forceload add {x - 1} {z - 2} {x + 1} {z + 1}",
            f"await-cmd 30 ^Test passed$ && execute if loaded {x - 1} 152 {z - 2} if loaded {x + 1} 152 {z + 1}",
            f"cmd fill {x - 1} 151 {z - 2} {x + 1} 151 {z + 1} minecraft:stone",
            f"cmd fill {x - 1} 152 {z - 2} {x + 1} 155 {z + 1} minecraft:air",
            "cmd clear tester",
            f"cmd item replace entity tester hotbar.0 with {key} {n}",
            f'await-cmd 5 ^Test passed$ && execute if data entity tester Inventory[{{Slot:0b,id:"{key}",count:{n}}}]',
            f"bot place {x} 151 {z} up",
        ]
        check = f"if block {target} {key}"
        if kind == "pillar":
            check += "[axis=y]"
            lines += [f"await-cmd 5 ^Test passed$ && execute {check}", f"bot place {target} east"]
            check += f" if block {x + 1} 152 {z} {key}[axis=x]"
            lines += [f"await-cmd 5 ^Test passed$ && execute {check}", f"bot place {target} south"]
            check += f" if block {x} 152 {z + 1} {key}[axis=z]"
        elif kind == "slab":
            lines += [f"await-cmd 5 ^Test passed$ && execute {check}[type=bottom,waterlogged=false]",
                      f"bot place {target} up"]
            check += "[type=double,waterlogged=false]"
        elif kind == "stairs":
            check += "[half=bottom,shape=straight,waterlogged=false]"
        elif kind == "wall":
            check += "[north=none,east=none,south=none,west=none,up=true,waterlogged=false]"
        lines += [
            f"await-cmd 5 ^Test passed$ && execute {check} unless data entity tester Inventory[{{Slot:0b}}]",
            f"cmd loot give tester mine {target} minecraft:netherite_pickaxe",
            f"await-cmd 5 Found {spec['drops']} matching item && clear tester {key} 0",
        ]
        reloads.append(f"await-cmd 30 ^Test passed$ && execute {check}")
    # Boot logs interleave between packages. The harness advances its cursor after each assertion.
    lines.insert(2, "expect-all " + " && ".join(counts))
    lines += ["bot quit", "stop", "start", "botstart tester", r"await 40 \[bot\] joined as tester",
              *reloads, f"cmd forceload remove 3 2 {5 + min(index, 31) * 5} {z + 1}", "bot quit", "stop"]
    return ("\n".join(lines) + "\n").encode()


# Persisted scalar fields are a separate proof from block registration. Only paired
# load/write operations on the same receiver, literal key and field can own Rust.
SAVED_FIELDS = "src/release_saved_fields.rs"
COMPARATORS = "src/release_comparators.rs"

_SIGNAL_RATIO = "com/simibubi/create/foundation/blockEntity/ComparatorUtil"
_SIGNAL_ENTITY_LOOKUP = "(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;)Ljava/util/Optional;"
_SIGNAL_DESCRIPTOR = "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;)I"
_SIGNAL_MAP = ("INVOKEVIRTUAL", "java/util/Optional", "map",
               "(Ljava/util/function/Function;)Ljava/util/Optional;")
_SIGNAL_LAMBDA = ("LAMBDA", "apply", "()Ljava/util/function/Function;")
_SIGNAL_BOX = ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;")


def fraction_comparator(methods, block, signal):
    """Follow controller, ratio getters, widening and the clamp; not just a nearby constant."""
    handler = methods.get((block, signal, _SIGNAL_DESCRIPTOR), [])
    if len(handler) != 15 or len(handler[5]) != 7 or len(handler[7]) != 7:
        raise ValueError("unproved analogue controller lookup")
    entity, _, _ = handler[5][4:]
    lift = handler[7][5]
    boxed = f"(L{entity};)Ljava/lang/Integer;"
    if handler != [
        ("INSTANCE",), ("LOAD", "0"), ("LOAD", "2"), ("LOAD", "3"),
        ("INVOKEVIRTUAL", block, "getBlockEntityOptional", _SIGNAL_ENTITY_LOOKUP),
        (*_SIGNAL_LAMBDA, "VIRTUAL", entity, "getControllerBE", f"()L{entity};"), _SIGNAL_MAP,
        (*_SIGNAL_LAMBDA, "STATIC", block, lift, boxed), _SIGNAL_MAP, ("INT", "0"), _SIGNAL_BOX,
        ("INVOKEVIRTUAL", "java/util/Optional", "orElse", "(Ljava/lang/Object;)Ljava/lang/Object;"),
        ("CHECKCAST", "java/lang/Integer"), ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"),
        ("IRETURN",),
    ]:
        raise ValueError("changed analogue controller or empty fallback")
    wrapper = methods.get((block, lift, boxed), [])
    if wrapper != [
        ("STATIC",), ("LOAD", "0"), ("INVOKEVIRTUAL", entity, "getFillState", "()F"), ("F2D",),
        ("INVOKESTATIC", _SIGNAL_RATIO, "fractionToRedstoneLevel", "(D)I"), _SIGNAL_BOX, ("ARETURN",),
    ]:
        raise ValueError("unproved analogue scaling delegate")
    ratio = methods.get((entity, "getFillState", "()F"), [])
    if len(ratio) != 11 or len(ratio[2]) != 4:
        raise ValueError("unproved analogue storage ratio")
    receiver = ratio[2]
    storage = receiver[3].removeprefix("L").removesuffix(";")
    matched = False
    for amount, capacity in (("getFluidAmount", "getCapacity"),
                             ("getEnergyStored", "getMaxEnergyStored")):
        if (receiver[:2] == ("GETFIELD", entity) and receiver[3] == f"L{storage};"
                and ratio == [
                    ("INSTANCE",), ("LOAD", "0"), receiver, ("INVOKEVIRTUAL", storage, amount, "()I"),
                    ("I2F",), ("LOAD", "0"), receiver, ("INVOKEVIRTUAL", storage, capacity, "()I"),
                    ("I2F",), ("FDIV",), ("FRETURN",),
                ]):
            matched = True
            break
    if not matched:
        raise ValueError("analogue ratio does not read two unmodified values from the same storage")
    return entity


def wide_comparator(methods, block, entity, signal):
    """Recognize a primary fluid-handler callback with a branch on an empty slot."""
    direction = "Lnet/minecraft/core/Direction;"
    desc = _SIGNAL_DESCRIPTOR.removesuffix(")I") + direction + ")I"
    handler = methods.get((block, signal, desc), [])
    if len(handler) != 15 or len(handler[7]) != 7:
        raise ValueError("unproved primary fluid lookup")
    boxed = f"(L{entity};)Ljava/lang/Integer;"
    lift = handler[7][5]
    if handler != [
        ("INSTANCE",), ("LOAD", "2"), ("LOAD", "3"), ("CLASS", f"L{entity};"),
        ("INVOKESTATIC", "net/p3pp3rf1y/sophisticatedcore/util/WorldHelper", "getBlockEntity",
         _SIGNAL_ENTITY_LOOKUP.replace(")Ljava", "Ljava/lang/Class;)Ljava")),
        (*_SIGNAL_LAMBDA, "VIRTUAL", entity, "getPrimary", "()Ljava/util/Optional;"),
        ("INVOKEVIRTUAL", "java/util/Optional", "flatMap", _SIGNAL_MAP[3]),
        (*_SIGNAL_LAMBDA, "STATIC", block, lift, boxed), _SIGNAL_MAP, ("INT", "0"), _SIGNAL_BOX,
        ("INVOKEVIRTUAL", "java/util/Optional", "orElse", "(Ljava/lang/Object;)Ljava/lang/Object;"),
        ("CHECKCAST", "java/lang/Integer"), ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"),
        ("IRETURN",),
    ]:
        raise ValueError("changed analogue primary selection or empty lookup fallback")
    code = methods.get((block, lift, boxed), [])
    if len(code) != 28 or len(code[2]) != 4 or len(code[3]) != 4:
        raise ValueError("unproved scaled primary fluid read")
    wrapper, tank = (code[i][3].removeprefix("()L").removesuffix(";") for i in (2, 3))
    fluid = "net/neoforged/neoforge/fluids/FluidStack"
    if code != [
        ("STATIC",), ("LOAD", "0"),
        ("INVOKEVIRTUAL", entity, "getStorageWrapper", f"()L{wrapper};"),
        ("INVOKEVIRTUAL", wrapper, "getTankFluidHandler", f"()L{tank};"),
        ("STORE", "1"), ("LOAD", "1"), ("INT", "0"),
        ("INVOKEVIRTUAL", tank, "getFluidInTank", f"(I)L{fluid};"),
        ("INVOKEVIRTUAL", fluid, "getAmount", "()I"), ("STORE", "2"), ("LOAD", "2"),
        ("IFNE", "13"), ("INT", "0"), ("GOTO", "25"), ("INT", "1"), ("LOAD", "2"),
        ("I2L",), ("LONG", "14"), ("LMUL",), ("LOAD", "1"), ("INT", "0"),
        ("INVOKEVIRTUAL", tank, "getTankCapacity", "(I)I"),
        ("I2L",), ("LDIV",), ("L2I",), ("IADD",), _SIGNAL_BOX, ("ARETURN",),
    ]:
        raise ValueError("unproved wide analogue scale or handler index")


def comparator_module(jar, policy, expected):
    """Generate the released analogue projection; it never selects the native storage."""
    if (not isinstance(policy, dict) or set(policy) != {"block", "entity", "signal", "shape"}
            or any(not isinstance(policy[k], str) or not re.fullmatch(r"[A-Za-z0-9_$/]+", policy[k])
                   for k in ("block", "entity", "signal"))
            or policy["shape"] not in ("fraction-owner", "fraction-addon", "wide-fluid")):
        raise ValueError("invalid comparator rules")
    block, entity = policy["block"], policy["entity"]
    shape = policy["shape"]
    from port_factory_receivers import ClassIndex

    release = Release.members(jar)
    if release.sha256 != expected:
        raise ValueError("release changed during comparator analysis")
    mode = "--typed-tables" if shape == "wide-fluid" else "--tables"
    owners = {block, entity}
    if shape == "fraction-owner":
        owners.add(_SIGNAL_RATIO)
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {mode: "<type>"}, max_member=MAX_MEMBER)
        if shape != "wide-fluid" and (
                (("class", _SIGNAL_RATIO + ".class") in release.hashes) != (shape == "fraction-owner")
                or _SIGNAL_RATIO in index.versioned):
            raise ValueError("analogue helper changed between local and dependency-owned")
        index.require(owners)
        methods = index.tables[mode]
    if shape == "wide-fluid":
        wide_comparator(methods, block, entity, policy["signal"])
        return b"""//! Generated by the release importer's comparator renderer. Do not edit.

pub(crate) fn controller_signal(amount: u32, capacity: u32) -> u8 {
    if amount == 0 || capacity == 0 {
        return 0;
    }
    (1 + 14 * u64::from(amount.min(capacity)) / u64::from(capacity)) as u8
}
"""
    if fraction_comparator(methods, block, policy["signal"]) != entity:
        raise ValueError("analogue controller read changed owner")
    if shape == "fraction-owner" and methods.get((_SIGNAL_RATIO, "fractionToRedstoneLevel", "(D)I")) != [
        ("STATIC",), ("LOAD", "0"), ("DOUBLE", "14.0"), ("DMUL",), ("LOAD", "0"),
        ("DOUBLE", "0.0"), ("DCMPL",), ("IFLE", "9"), ("INT", "1"), ("GOTO", "10"),
        ("INT", "0"), ("I2D",), ("DADD",), ("DOUBLE", "0.0"), ("DOUBLE", "15.0"),
        ("INVOKESTATIC", "net/minecraft/util/Mth", "clamp", "(DDD)D"),
        ("INVOKESTATIC", "net/minecraft/util/Mth", "floor", "(D)I"), ("IRETURN",),
    ]:
        raise ValueError("analogue helper arithmetic changed")
    # Add-ons link to the same Create helper in the pack; the owning Create profile
    # checks the helper bytecode. Keep the Java float division before double widening.
    return b"""//! Generated by the release importer's comparator renderer. Do not edit.

pub(crate) fn controller_signal(amount: u32, capacity: u32) -> u8 {
    if amount == 0 || capacity == 0 {
        return 0;
    }
    let fraction = f64::from(amount as f32 / capacity as f32);
    (fraction * 14.0 + 1.0).clamp(0.0, 15.0).floor() as u8
}
"""
_COMPOUND = "net/minecraft/nbt/CompoundTag"
_SAVED = {
    "Z": ("bool", "Byte", "false", {"getBoolean"}, {"putBoolean"}),
    "I": ("i32", "Int", "0", {"getInt", "m_128451_"}, {"putInt", "m_128405_"}),
    "J": ("i64", "Long", "0", {"getLong"}, {"putLong"}),
    "F": ("f32", "Float", "0.0", {"getFloat"}, {"putFloat"}),
}
_JAVA_NAME = r"[A-Za-z_$][A-Za-z0-9_$]*"
_NATIVE_FIELD = r"[a-z][a-z0-9_]*"
_RUST_WORDS = set(("as break const continue crate else enum extern false fn for if impl in let loop match "
                   "mod move mut pub ref return self static struct super trait true type unsafe use where while "
                   "async await dyn abstract become box do final gen macro override priv try typeof unsized "
                   "virtual yield").split())
_SAVED_KEYS = {"access", "missing", "name", "setter", "expose_key", "optional_read"}


def _saved_method(code):
    if code[:1] != [("INSTANCE",)] or not 1 < len(code) <= 4096:
        raise ValueError("missing bounded instance saved-field method")
    body = code[1:]
    if any(op[:2] in {("STORE", "0"), ("STORE", "1"), ("INC", "0"), ("INC", "1")} for op in body):
        raise ValueError("saved-field receiver or CompoundTag is reassigned")
    edges = _saved_control(body)
    return body, edges, control_predecessors(edges)


def _saved_pairs(code, owner, fields, guard, *, write):
    body, edges, predecessors = _saved_method(code)
    pairs = {}
    for pc in range(len(body) - 4):
        a, b, c, d, e = body[pc:pc + 5]
        if write:
            tag, literal, receiver, cell, call = a, b, c, d, e
        else:
            receiver, tag, literal, call, cell = a, b, c, d, e
        if (tag != ("LOAD", "1") or receiver != ("LOAD", "0") or len(cell) != 4
                or cell[:2] != ("GETFIELD" if write else "PUTFIELD", owner)
                or cell[2] not in fields or cell[3] not in _SAVED
                or len(literal) != 2 or literal[0] != "STRING"
                or not re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", literal[1])):
            continue
        field, kind = cell[2:]
        key = literal[1]
        _, _, _, getters, setters = _SAVED[kind]
        descriptor = f"(Ljava/lang/String;{kind})V" if write else f"(Ljava/lang/String;){kind}"
        if (len(call) != 4 or call[:2] != ("INVOKEVIRTUAL", _COMPOUND)
                or call[2] not in (setters if write else getters) or call[3] != descriptor
                or sum(op == literal for op in body) != 1
                or (not write and sum(op == cell for op in body) != 1)
                or not linear_predecessors(predecessors, pc, pc + 5)
                or not _saved_scope(body, edges, pc, owner, guard)):
            raise ValueError(f"unproved saved-field operand or scope: {field}")
        if field in pairs:
            raise ValueError(f"ambiguous saved field: {field}")
        pairs[field] = (key, kind)
    return pairs


def scalar_codec(methods, owner, policy):
    """One unconditionally loaded and stored native scalar; not an inferred capacity or payment."""
    kind = policy["scalar_codec"]
    rule, = policy["fields"].values()
    wire = "Int" if kind == "I" else "Long"
    match_pair = []
    for direction in ("read", "write"):
        name, desc = policy[direction]
        code = methods.get((owner, name, desc), [])
        write = direction == "write"
        if not code or code[0] not in {("INSTANCE",), ("STATIC",)} or len(code) > 96:
            raise ValueError("expected a small straight-line scalar codec")
        ops = code[1:]
        if (not ops or ops[-1] not in {("RETURN",), ("ARETURN",)} or any(op[0].startswith(("IF", "GOTO", "JSR"))
                or op[0].endswith(("SWITCH", "RETURN")) or op[0] in {"?", "RET", "ATHROW"} for op in ops[:-1])):
            raise ValueError("conditional, unknown or redirected scalar IO")
        args = method_parameters(desc)
        if args is None:
            raise ValueError("invalid scalar method descriptor")
        slots = parameter_slots(args, int(code[0] == ("INSTANCE",)))
        tags = {f"L{_COMPOUND};", "Lnet/minecraft/world/level/storage/Value" + ("Output;" if write else "Input;")}
        indices = [i for i, typ in enumerate(args) if typ in tags]
        if len(indices) != 1:
            raise ValueError("expected one named tag parameter")
        i, = indices
        tag = args[i][1:-1]
        slot = slots[i]
        if any(op[0] in {"STORE", "INC"} for op in ops):
            raise ValueError("scalar codec reassigns an input or local")
        if ops[-1] == ("ARETURN",) and (not write or len(ops) < 2 or ops[-2] != ("LOAD", str(slot))):
            raise ValueError("writer does not return its original tag")
        operation = ("put" if write else "get") + wire
        opcode = "INVOKEVIRTUAL" if tag == _COMPOUND else "INVOKEINTERFACE"
        result = kind if tag == _COMPOUND else "Ljava/util/Optional;"
        if not write and rule.get("optional_read") and tag == _COMPOUND:
            raise ValueError("optional saved scalar requires the released optional input")
        target = (opcode, tag, operation, f"(Ljava/lang/String;{kind})V" if write else f"(Ljava/lang/String;){result}")
        if ops.count(target) != 1:
            raise ValueError("missing or ambiguous typed scalar operation")
        pc = ops.index(target)
        keys = [(i, op[1]) for i, op in enumerate(ops[:pc]) if i and len(op) == 2 and op[0] == "STRING"
                and ops[i-1] == ("LOAD", str(slot)) and re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", op[1])]
        if len(keys) != 1 or ops.count(("STRING", keys[0][1])) != 1:
            raise ValueError("literal key not anchored to the selected tag")
        index, key = keys[0]
        # Exact argument, direct field, or a stored object's typed getter.
        value = ops[index+1:pc]
        arg_slots = {str(slot): typ for slot, typ in zip(slots, args, strict=True)}
        rest = ops[pc+1:]
        if write:
            if not (index == 1 and 1 <= len(value) <= 3 and value[0][0] == "LOAD"
                    and (len(value) != 1 or arg_slots.get(value[0][1]) == kind)
                    and (len(value) == 1 or value[0] == ("LOAD", "0") and value[1][:2] == ("GETFIELD", owner))
                    and (len(value) != 2 or value[1][-1] == kind)
                    and (len(value) != 3 or value[2][0] in {"INVOKEVIRTUAL", "INVOKEINTERFACE"}
                         and value[1][-1] == f"L{value[2][1]};" and value[2][-1] == f"(){kind}")):
                raise ValueError("unsupported scalar writer operand")
        elif value or pc + 1 >= len(ops):
            raise ValueError("invalid scalar read value")
        elif result == kind:
            sink = ops[pc+1]
            receiver = ops[:index-1]
            anchored = receiver == [("LOAD", "0")] and len(sink) == 4 and sink[1] == owner
            if (len(receiver) == 2 and receiver[0] == ("LOAD", "0") and receiver[1][:2] == ("GETFIELD", owner)
                    and len(sink) == 4 and receiver[1][3] == f"L{sink[1]};"):
                anchored = True
            if not anchored or sink[0] not in {"INVOKEVIRTUAL", "INVOKEINTERFACE"} or not sink[3].startswith(f"({kind})"):
                raise ValueError("scalar is not passed directly to a typed setter")
            returned = sink[3].split(")")[1]
            pop = [] if returned == "V" else [("POP2",)] if returned in ("J", "D") else [("POP",)]
            if rest[1:1+len(pop)] != pop:
                raise ValueError("scalar setter result is transformed")
            rest = rest[1+len(pop):]
        elif not (index == 1 and pc + 3 < len(ops) and ops[pc+1][0] == "LOAD" and ops[pc+2][:2] == ("LAMBDA", "accept")
                  and len(ops[pc+2]) == 7 and ops[pc+2][3:5] == ("STATIC", owner) and ops[pc+3] == ("INVOKEVIRTUAL", "java/util/Optional",
                        "ifPresent", "(Ljava/util/function/Consumer;)V")):
            raise ValueError("optional scalar is not consumed by the owner's callback")
        else:
            callback = ops[pc+2]
            body = methods.get((owner, *callback[5:]), [])
            box = "Integer" if kind == "I" else "Long"
            unbox = ("INVOKEVIRTUAL", "java/lang/" + box, "intValue" if kind == "I" else "longValue", f"(){kind}")
            signature = re.fullmatch(rf"\(L([\w$/]+);Ljava/lang/{box};\)V", callback[6])
            tail = body[4:]
            # Optional snapshots may pass an enum indicating execution; never
            # turn a filter, transformed number or other receiver into a plain read.
            token = tail[0][-1] if tail and tail[0][0] == "GETSTATIC" else ""
            action = policy.get("scalar_action")
            if (bool(token) != bool(action) or token and tail[0] != ("GETSTATIC", *action, f"L{action[0]};")):
                raise ValueError("optional callback does not use the reviewed execution action")
            if token:
                tail = tail[1:]
            call = tail[0] if tail else ()
            suffix = tail[1:]
            if (not signature or arg_slots.get(ops[pc+1][1]) != f"L{signature[1]};" or body[:4] != [("STATIC",), ("LOAD", "0"), ("LOAD", "1"), unbox]
                    or len(call) != 4 or call[0] not in {"INVOKEVIRTUAL", "INVOKEINTERFACE"}
                    or call[1] != signature[1] or not call[3].startswith(f"({kind}{token})")
                    or suffix != ([("RETURN",)] if call[3].endswith(")V") else
                                  [("POP2",), ("RETURN",)] if call[3].endswith((")J", ")D")) else
                                  [("POP",), ("RETURN",)])):
                raise ValueError("optional scalar callback does not forward the original typed value")
            rest = ops[pc+4:]
        # Do not ignore extra stores, post-load mutations or forwarded arbitrary
        # helpers. Create kinetic codecs may finish by passing unchanged original
        # arguments to the corresponding superclass save/load method.
        final = [("LOAD", str(slot)), ("ARETURN",)] if ops[-1] == ("ARETURN",) else [("RETURN",)]
        if rest != final:
            loads = [("LOAD", "0"), *(("LOAD", idx) for idx in arg_slots)]
            parent = rest[len(loads)] if len(rest) > len(loads) else ()
            if (code[0] != ("INSTANCE",) or rest[:len(loads)] != loads or len(parent) != 4
                    or parent[0] != "INVOKESPECIAL" or parent[1] == owner or parent[2:] != (name, desc)
                    or rest[len(loads)+1:] != final or final != [("RETURN",)]):
                raise ValueError("unexpected work after scalar IO")
        match_pair.append(key)
    if match_pair[0] != match_pair[1]:
        raise ValueError("stored and loaded scalar keys disagree")
    return {rule["name"]: dict(key=match_pair[0], kind=kind, missing=rule["missing"], take=False,
                               setter=rule.get("setter", False), **({"expose_key": True} if rule.get("expose_key") else {}),
                               **({"optional_read": True} if rule.get("optional_read") else {}))}


def _saved_policy(policy):
    if (not isinstance(policy, dict)
            or not {"owner", "read", "write", "map", "fields"} <= policy.keys()
            or policy.keys() - {"owner", "read", "write", "map", "fields", "guard", "read_via", "scalar_codec", "scalar_action"}):
        raise ValueError("invalid saved-field policy")
    owner, fields = policy["owner"], policy["fields"]
    guard = policy.get("guard")
    if (not isinstance(owner, str) or not re.fullmatch(rf"{_JAVA_NAME}(/{_JAVA_NAME})+", owner)
            or guard is not None and (not isinstance(guard, str) or not re.fullmatch(_JAVA_NAME, guard))
            or policy["map"] not in ("HashMap", "BTreeMap", "serde")
            or not isinstance(fields, dict) or not 1 <= len(fields) <= 32):
        raise ValueError("invalid saved-field owner, scope or container")
    scalar = "scalar_codec" in policy
    serde = policy["map"] == "serde"
    if serde and (scalar or guard is not None or "read_via" in policy):
        raise ValueError("serde saved fields require direct unguarded assignments")
    if "scalar_action" in policy:
        action = policy["scalar_action"]
        if (not scalar or not isinstance(action, list) or len(action) != 2
                or not all(isinstance(v, str) for v in action)
                or not re.fullmatch(r"[A-Za-z0-9_$/]+", action[0]) or not re.fullmatch(_JAVA_NAME, action[1])):
            raise ValueError("invalid scalar execution action")
    if scalar and (policy["scalar_codec"] not in ("I", "J") or len(fields) != 1
            or guard is not None or "read_via" in policy
            or any(isinstance(rule, dict) and "access" in rule for rule in fields.values())):
        raise ValueError("expected one non-destructive signed scalar codec")
    for name in ("read", "write"):
        ref = policy[name]
        if (not isinstance(ref, list) or len(ref) != 2 or not all(isinstance(s, str) for s in ref)
                or not re.fullmatch(_JAVA_NAME, ref[0])
                or not re.fullmatch((r"\((?:[ZBCSIJFD]|L[\w$/]+;)+\)(?:V|Lnet/minecraft/nbt/CompoundTag;)"
                                     if scalar else rf"\(L{_COMPOUND};(?:[A-Z]|L[A-Za-z0-9_$/]+;)*\)V"), ref[1])):
            raise ValueError(f"invalid saved-field {name} signature")
    if policy["read"] == policy["write"]:
        raise ValueError("saved-field reader and writer must differ")
    if "read_via" in policy:
        via = policy["read_via"]
        if (not isinstance(via, str) or not re.fullmatch(_JAVA_NAME, via)
                or via in (policy["read"][0], policy["write"][0])
                or policy["read"][1] != f"(L{_COMPOUND};)V"):
            raise ValueError("invalid saved-field load delegate")
    names = set()
    for java, rule in fields.items():
        if (not re.fullmatch(_JAVA_NAME, java) or not isinstance(rule, dict)
                or not {"missing", "name"} <= rule.keys() or rule.keys() - _SAVED_KEYS
                or rule["missing"] not in ("required", "zero")
                or rule.get("access", "borrow") not in ("borrow", "take")
                or type(rule.get("setter", False)) is not bool
                or type(rule.get("expose_key", False)) is not bool
                or type(rule.get("optional_read", False)) is not bool
                or not isinstance(rule["name"], str) or not re.fullmatch(_NATIVE_FIELD, rule["name"])
                or rule["name"] in names | _RUST_WORDS):
            raise ValueError(f"invalid saved-field binding: {java}")
        if rule.get("optional_read") and (not scalar or rule["missing"] != "required"):
            raise ValueError("optional read requires one required scalar field")
        if serde and (rule["missing"] != "zero" or rule.get("access", "borrow") != "borrow"
                      or rule.get("setter", False) or rule.get("expose_key", False)):
            raise ValueError("serde saved fields require plain zero-default borrowed fields")
        names.add(rule["name"])
    if any(rule.get("access") == "take" for rule in fields.values()) and any(
            rule["missing"] == "required" for rule in fields.values()):
        raise ValueError("destructive read cannot precede a fallible field read")
    return owner, fields, guard


def saved_fields(methods, policy):
    """Select literal Java save/load pairs under the reviewed native access contract."""
    owner, fields, guard = _saved_policy(policy)
    if "scalar_codec" in policy:
        return scalar_codec(methods, owner, policy)
    load = methods.get((owner, *policy["read"]), [])
    wrapper = []
    if via := policy.get("read_via"):
        # A private, direct same-tag tail call cannot select overridable code or
        # hide an early normal return. All the scalar assignments are in its body.
        descriptor = policy["read"][1]
        target = (owner, via, descriptor)
        wrapper, edges, predecessors = _saved_method(load)
        pc = len(wrapper) - 4
        if ((owner, "<private>", via + descriptor) not in methods or pc < 0
                or wrapper[pc:pc + 2] != [("LOAD", "0"), ("LOAD", "1")]
                or wrapper[-2][0] not in {"INVOKEVIRTUAL", "INVOKESPECIAL"} or wrapper[-2][1:] != target
                or wrapper[-1] != ("RETURN",)
                or sum(op[1:] == target for op in wrapper) != 1
                or not linear_predecessors(predecessors, pc, pc + 4)
                or not _saved_scope(wrapper, edges, pc, owner, None)
                or any(op[:2] == ("PUTFIELD", owner) and op[2] in fields for op in wrapper)):
            raise ValueError("unproved private saved-field load delegate")
        load = methods.get(target, [])
    read = _saved_pairs(load, owner, fields, guard, write=False)
    if any(op == ("STRING", key) for op in wrapper for key, _ in read.values()):
        raise ValueError("saved-field wrapper also accesses a selected key")
    write = _saved_pairs(methods.get((owner, *policy["write"]), []), owner, fields, guard, write=True)
    if any(field not in read or write.get(field) != read[field] for field in fields):
        raise ValueError("unpaired or changed saved-field key, type or receiver")
    if len({key for key, _ in read.values()}) != len(fields):
        raise ValueError("duplicate persisted key")
    if policy["map"] == "serde" and any(kind not in ("I", "J") for _, kind in read.values()):
        raise ValueError("serde saved fields require signed integer wire types")
    return {rule["name"]: dict(key=read[java][0], kind=read[java][1], missing=rule["missing"],
                               take=rule.get("access") == "take", setter=rule.get("setter", False),
                               **({"expose_key": True} if rule.get("expose_key") else {}))
            for java, rule in fields.items()}


def select_saved_fields(jar, policy, *, expected):
    raw_profiles = policy.get("profiles", {}) if isinstance(policy, dict) else {}
    multiple = isinstance(policy, dict) and "profiles" in policy
    if multiple and (
            not isinstance(raw_profiles, dict) or not 1 <= len(raw_profiles) <= 16
            or any(not isinstance(name, str) or not re.fullmatch(_NATIVE_FIELD, name)
                   or name in _RUST_WORDS for name in raw_profiles)):
        raise ValueError("invalid saved-field profiles")
    primary = {k: v for k, v in policy.items() if k != "profiles"} if multiple else policy
    profiles = [primary, *(raw_profiles[name] for name in sorted(raw_profiles))]
    from port_factory_receivers import ClassIndex

    owners = {_saved_policy(profile)[0] for profile in profiles}
    release = Release.members(jar)
    if release.sha256 != expected:
        raise ValueError("release changed during saved-field analysis")
    mode = ("--tables", "--private-members") if any("read_via" in profile for profile in profiles) else "--tables"
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {mode: "<type>"}, max_member=MAX_MEMBER)
        index.require(owners)
        # A second reviewed profile is not new permission to follow its owner
        # from the first. Preserve the original per-owner proof boundary.
        methods = {owner: {key: body for key, body in index.tables[mode].items() if key[0] == owner}
                   for owner in owners}
    selected = [saved_fields(methods[profile["owner"]], profile) for profile in profiles]
    if not multiple:
        return selected[0]
    return dict(primary=selected[0], profiles=dict(zip(sorted(raw_profiles), selected[1:], strict=True)))


def saved_module(fields, policy):
    """Emit typed Rust; conversions, range constraints and inventory stay in the caller."""
    if "profiles" in policy:
        primary = {k: v for k, v in policy.items() if k != "profiles"}
        output = [saved_module(fields["primary"], primary).decode()]
        for name, profile in sorted(policy["profiles"].items()):
            body = saved_module(fields["profiles"][name], profile).decode().splitlines()[2:]
            output.append(f"\npub(crate) mod {name} {{\n")
            output.extend(f"    {line}\n" if line else "\n" for line in body)
            output.append("}\n")
        return "".join(output).encode()
    if policy["map"] == "serde":
        # Preserve the existing native direct-serde record contract: a missing
        # field defaults individually, a malformed field rejects the record.
        # This is not a change to the Java numeric conversion policy.
        if any(field["kind"] not in ("I", "J") or field["missing"] != "zero"
               or field["take"] or field["setter"] or field.get("expose_key") for field in fields.values()):
            raise ValueError("invalid serde saved-field representation")
        rows = ["//! Generated by the release importer's saved-field renderer. Do not edit.",
                "", "use serde::{Deserialize, Serialize};", "",
                "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]",
                "#[serde(default)]", "pub(crate) struct SavedFields {"]
        for name, field in fields.items():
            rows += [f"    #[serde(rename = {json.dumps(field['key'])})]",
                     f"    pub(crate) {name}: {_SAVED[field['kind']][0]},"]
        return "\n".join([*rows, "}", ""]).encode()
    fallible = any(v["missing"] == "required" for v in fields.values())
    mutable = "mut " if any(v["take"] for v in fields.values()) else ""
    container = policy["map"]
    rows = ["//! Generated by the release importer's saved-field renderer. Do not edit.",
            "", f"use std::collections::{container};", "", "use fastnbt::Value;", "",
            "pub(crate) struct SavedFields {"]
    exposed = [f"pub(crate) const {name.upper()}_KEY: &str = {json.dumps(field['key'])};"
               for name, field in fields.items() if field.get("expose_key")]
    if exposed:
        rows[-1:-1] = exposed + [""]
    rows.extend(f"    pub(crate) {name}: {_SAVED[field['kind']][0]}," for name, field in fields.items())
    rows += ["}", "", "impl SavedFields {",
             f"    pub(crate) fn read(nbt: &{mutable}{container}<String, Value>) -> "
             f"{'Option<Self>' if fallible else 'Self'} {{",
             "        Some(Self {" if fallible else "        Self {"]
    for name, field in fields.items():
        _, variant, zero, _, _ = _SAVED[field["kind"]]
        access = "remove" if field["take"] else "get"
        key = json.dumps(field["key"])
        if field["kind"] == "Z" and field["missing"] == "zero":
            rows.append(f"            {name}: matches!(nbt.{access}({key}), Some(Value::Byte(1))),")
            continue
        value = "value" if field["take"] else "*value"
        fallback = "return None" if field["missing"] == "required" else zero
        rows += [f"            {name}: match nbt.{access}({key}) {{",
                 f"                Some(Value::{variant}(value)) => {value}{' == 1' if field['kind'] == 'Z' else ''},",
                 f"                _ => {fallback},",
                 "            },"]
    rows += ["        })" if fallible else "        }", "    }"]
    optional = [(name, field) for name, field in fields.items() if field.get("optional_read")]
    if optional:
        if len(fields) != 1 or not fallible or mutable or len(optional) != 1:
            raise ValueError("invalid optional saved-field representation")
        name, field = optional[0]
        key = f"{name.upper()}_KEY" if field.get("expose_key") else json.dumps(field["key"])
        rows += ["", f"    pub(crate) fn read_optional(nbt: &{container}<String, Value>) -> Option<Option<Self>> {{",
                 f"        if nbt.contains_key({key}) {{", "            Self::read(nbt).map(Some)",
                 "        } else {", "            Some(None)", "        }", "    }"]
    rows += ["", f"    pub(crate) fn write_to(self, nbt: &mut {container}<String, Value>) {{"]
    for name, field in fields.items():
        if field["setter"]:
            rows.append(f"        Self::set_{name}(nbt, self.{name});")
        else:
            _, variant, _, _, _ = _SAVED[field["kind"]]
            access = f"i8::from(self.{name})" if field["kind"] == "Z" else f"self.{name}"
            rows.append(f"        nbt.insert({json.dumps(field['key'])}.into(), Value::{variant}({access}));")
    rows += ["    }"]
    for name, field in fields.items():
        if field["setter"]:
            ty, variant, _, _, _ = _SAVED[field["kind"]]
            value = "i8::from(value)" if field["kind"] == "Z" else "value"
            rows += ["", f"    pub(crate) fn set_{name}(nbt: &mut {container}<String, Value>, value: {ty}) {{",
                     f"        nbt.insert({json.dumps(field['key'])}.into(), Value::{variant}({value}));",
                     "    }"]
    rows += ["}", ""]
    return "\n".join(rows).encode()


SUPPORT_MODULE = "src/release_support.rs"
_CORE_POS = "net/minecraft/core/BlockPos"
_CORE_DIR = "net/minecraft/core/Direction"
_LEVEL_READER = "net/minecraft/world/level/LevelReader"
_BLOCK_GETTER = "net/minecraft/world/level/BlockGetter"
_SUPPORT = BASE + "SupportType"
_PROPERTY = BASE + "state/properties/Property"
_DIR_PROP = BASE + "state/properties/DirectionProperty"
_FACE_ATTACHED = BASE + "FaceAttachedHorizontalDirectionalBlock"
_SHAPE = "net/minecraft/world/phys/shapes/VoxelShape"
_SUPPORT_OVERRIDE = f"(L{STATE};L{_LEVEL_READER};L{_CORE_POS};)Z"
_SUPPORT_HELPER = f"(L{_LEVEL_READER};L{_CORE_POS};L{_CORE_DIR};)Z"
_CONNECTED_DIRECTION = f"(L{STATE};)L{_CORE_DIR};"
_WORLD, _POS, _STATE, _FACING = ("world",), ("pos",), ("state",), ("facing",)
_BELOW, _MOUNTED = ("cell", "below"), ("cell", "mount")
_UP, _BACK = ("direction", "up"), ("opposite", _FACING)

# Whitelist both named and Forge/SRG spellings. Read data flow, not the
# existence of a convenient call; every queried coordinate must agree.
_SUPPORT_CALLS = {
    (owner, alias, signature): (kind, arity, opcode)
    for owner, aliases, signature, kind, arity, opcode in [
        (_CORE_POS, ("below", "m_7495_"), f"()L{_CORE_POS};", "below", 1, "INVOKEVIRTUAL"),
        (_CORE_POS, ("relative", "m_121945_"), f"(L{_CORE_DIR};)L{_CORE_POS};", "relative", 2, "INVOKEVIRTUAL"),
        (_CORE_DIR, ("getOpposite", "m_122424_"), f"()L{_CORE_DIR};", "opposite", 1, "INVOKEVIRTUAL"),
        (_LEVEL_READER, ("getBlockState", "m_8055_"), f"(L{_CORE_POS};)L{STATE};", "state", 2, "INVOKEINTERFACE"),
        (_LEVEL_READER, ("isEmptyBlock",), f"(L{_CORE_POS};)Z", "empty", 2, "INVOKEINTERFACE"),
        (STATE, ("getValue", "m_61143_"), f"(L{_PROPERTY};)Ljava/lang/Comparable;", "property", 2, "INVOKEVIRTUAL"),
        (STATE, ("canBeReplaced",), "()Z", "replaceable", 1, "INVOKEVIRTUAL"),
        (STATE, ("isFaceSturdy", "m_60783_"), f"(L{_BLOCK_GETTER};L{_CORE_POS};L{_CORE_DIR};)Z",
         "sturdy", 4, "INVOKEVIRTUAL"),
        (STATE, ("isFaceSturdy", "m_60659_"), f"(L{_BLOCK_GETTER};L{_CORE_POS};L{_CORE_DIR};L{_SUPPORT};)Z",
         "sturdy", 5, "INVOKEVIRTUAL"),
        (STATE, ("getCollisionShape",), f"(L{_BLOCK_GETTER};L{_CORE_POS};)L{_SHAPE};",
         "collision", 3, "INVOKEVIRTUAL"),
        (_SHAPE, ("isEmpty",), "()Z", "shape_empty", 1, "INVOKEVIRTUAL"),
    ] for alias in aliases
}


def _support_result(kind, args, owner):
    if kind == "below" and args == [_POS]:
        return _BELOW
    if kind == "relative" and args == [_POS, _BACK]:
        return _MOUNTED
    if kind == "opposite" and args == [_FACING]:
        return _BACK
    if kind == "property" and args == [_STATE, ("field", owner, "FACING", f"L{_DIR_PROP};")]:
        return ("unboxed_direction",)
    if kind in ("state", "empty") and args[0] == _WORLD and args[1] in (_BELOW, _MOUNTED):
        return (kind, args[1])
    if kind in ("replaceable", "shape_empty") and args[0][0] == ("state" if kind == "replaceable" else "collision"):
        return (kind, args[0][1])
    if kind in ("sturdy", "collision") and args[1] == _WORLD and args[0] == ("state", args[2]):
        if kind == "collision":
            return ("collision", args[2])
        if (args[2], args[3]) not in ((_BELOW, _UP), (_MOUNTED, _FACING)):
            return
        support = args[4] if len(args) == 5 else ("support", "full")
        if support in (("support", "full"), ("support", "center")):
            return (support[1], args[2])


def _support_expression(methods, method, locals_, mode, *, nested=False):
    owner = method[0]
    code = methods.get(method, [])
    if (not 3 <= len(code) <= 38 or code[:1] != [(mode,)] or code[-1] != ("IRETURN",)):
        return
    body, stack = code[1:-1], []
    # Typical javac boolean negation: evaluate the exact branch, otherwise
    # do not infer a predicate from one arm or from an unrelated nearby call.
    n = len(body)
    invert = body[-4:] == [("IFNE", str(n-1)), ("INT", "1"), ("GOTO", str(n)), ("INT", "0")]
    if invert:
        body = body[:-4]
    for op in body:
        action, *args = op
        if action == "LOAD" and len(args) == 1 and args[0] in locals_:
            stack.append(locals_[args[0]])
        elif (action == "STORE" and len(args) == 1 and args[0] not in locals_
              and args[0].isdigit() and 3 <= int(args[0]) <= 16 and stack):
            locals_[args[0]] = stack.pop()
        elif action == "GETSTATIC" and len(args) == 3:
            if args == [_CORE_DIR, "UP", f"L{_CORE_DIR};"]:
                stack.append(_UP)
            elif args[0] == _SUPPORT and args[1] in ("FULL", "CENTER") and args[2] == f"L{_SUPPORT};":
                stack.append(("support", args[1].lower()))
            elif args == [owner, "FACING", f"L{_DIR_PROP};"]:
                stack.append(("field", *args))
            else:
                return
        elif op == ("CHECKCAST", _CORE_DIR) and stack[-1:] == [("unboxed_direction",)]:
            stack[-1] = _FACING
        elif len(args) == 3 and (primitive := _SUPPORT_CALLS.get(tuple(args))):
            kind, arity, opcode = primitive
            if action != opcode or len(stack) < arity:
                return
            if (result := _support_result(kind, stack[-arity:], owner)) is None:
                return
            stack[-arity:] = [result]
        elif (op == ("INVOKESTATIC", owner, "getConnectedDirection", _CONNECTED_DIRECTION)
              and stack[-1:] == [_STATE]
              and (parent := inheritance_parent(methods, owner)) == _FACE_ATTACHED
              and (owner, "getConnectedDirection", _CONNECTED_DIRECTION) not in methods):
            stack[-1] = _FACING
        elif (not nested and action == "INVOKESTATIC" and len(args) == 3 and args[0] == owner
              and args[2] == _SUPPORT_HELPER and stack[-3:] == [_WORLD, _POS, _BACK]):
            resolved = _support_expression(methods, tuple(args), dict(zip(("0", "1", "2"), stack[-3:], strict=True)),
                                           "STATIC", nested=True)
            if not resolved:
                return
            stack[-3:] = [resolved]
        else:
            return
    if len(stack) == 1:
        return ("not", stack[0]) if invert else stack[0]


def inheritance_parent(methods, owner):
    parents = [key[2] for key, _ in owner_method_items(methods, owner, "<type>")]
    return parents[0] if len(parents) == 1 else None


_SUPPORT_KINDS = {
    ("not", ("empty", _BELOW)): "BelowNonAir",
    ("not", ("replaceable", _MOUNTED)): "MountNotReplaceable",
    ("not", ("shape_empty", _MOUNTED)): "MountCollision",
    ("full", _MOUNTED): "MountSturdy",
    ("full", _BELOW): "BelowSturdy",
    ("center", _BELOW): "BelowCenter",
}


def block_support_rule(methods, method):
    """Recognize a single neighbor predicate and its actual attached face."""
    if (method[1] not in ("canSurvive", "m_7898_") or method[2] != _SUPPORT_OVERRIDE
            or len(tuple(key for key in ("canSurvive", "m_7898_")
                         if (method[0], key, _SUPPORT_OVERRIDE) in methods)) != 1):
        return
    result = _support_expression(methods, method, {"1": _STATE, "2": _WORLD, "3": _POS}, "INSTANCE")
    return _SUPPORT_KINDS.get(result)


def support_module(jar, policy, expected):
    from port_factory_receivers import ClassIndex, OWNER
    from port_hooks import reviewed_gameplay_archive

    if (not isinstance(policy, dict) or not {"bindings"} <= policy.keys()
            or policy.keys() - {"bindings", "archive"} or not isinstance(policy["bindings"], dict)
            or not 1 <= len(policy["bindings"]) <= 48):
        raise ValueError("invalid released block support selection")
    if "archive" in policy:
        jar, expected = reviewed_gameplay_archive(jar, policy["archive"])
    release = Release.members(jar)
    if release.sha256 != expected:
        raise ValueError("changed block support release")
    bindings = policy["bindings"]
    for key, clazz in bindings.items():
        if not re.fullmatch(r"[a-z][a-z0-9_]+", key) or not isinstance(clazz, str) or not OWNER.fullmatch(clazz):
            raise ValueError(f"invalid support class selection {key}")
    selected = {}
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--typed-tables": "<type>"}, max_classes=64)
        index.add(set(bindings.values()))
        table = index.tables["--typed-tables"]
        for key, owner in sorted(bindings.items()):
            candidates = [(owner, name, _SUPPORT_OVERRIDE) for name in ("canSurvive", "m_7898_")]
            recognized = [(method, rule) for method in candidates if (rule := block_support_rule(table, method))]
            if len(recognized) != 1:
                raise ValueError(f"{key}: released support predicate is unrecognized ({owner})")
            method, rule = recognized[0]
            selected[key] = {"method": f"{owner}.{method[1]}{method[2]}", "rule": rule}
    lines = ["// Generated from released canSurvive methods by scripts/port_blocks.py.",
             "use moddedmc_api::block_physics::SupportRule;", ""]
    lines += [f"pub(crate) const {name.upper()}: SupportRule = SupportRule::{row['rule']};"
              for name, row in selected.items()]
    return ("\n".join(lines) + "\n").encode(), selected


BLOCK_DEFAULTS = "src/release_block_defaults.rs"
_DEFAULT_STATE_DEFINITION = BASE + "state/StateDefinition"
_DEFAULT_BUILDER = _DEFAULT_STATE_DEFINITION + "$Builder"
_DEFAULT_HOLDER = BASE + "state/StateHolder"
_DEFAULT_PROPERTIES = BASE + "state/properties/"
_DEFAULT_PROPERTY = _DEFAULT_PROPERTIES + "Property"
_DEFAULT_BOOL = "L" + _DEFAULT_PROPERTIES + "BooleanProperty;"
_DEFAULT_DIRECTION = "L" + _DEFAULT_PROPERTIES + "DirectionProperty;"
_DEFAULT_INT = "L" + _DEFAULT_PROPERTIES + "IntegerProperty;"
_DEFAULT_ENUM = "L" + _DEFAULT_PROPERTIES + "EnumProperty;"
_DEFAULT_CATNIP_LANG = "net/createmod/catnip/lang/Lang"
_DEFAULT_LOCALE = ("GETSTATIC", "java/util/Locale", "ROOT", "Ljava/util/Locale;")
_DEFAULT_LOWER = ("INVOKEVIRTUAL", "java/lang/String", "toLowerCase", "(Ljava/util/Locale;)Ljava/lang/String;")
_DEFAULT_VANILLA = _DEFAULT_PROPERTIES + "BlockStateProperties"
_DEFAULT_DIR = "net/minecraft/core/Direction"
_DEFAULT_DEFINE = {"createBlockStateDefinition", "m_7926_"}
_DEFAULT_REGISTER = {"registerDefaultState", "m_49959_"}
_DEFAULT_STATE = {"defaultBlockState", "m_49966_"}
_DEFAULT_SET = {"setValue", "m_61124_"}
_DEFAULT_DEFINE_DESC = f"(L{_DEFAULT_BUILDER};)V"
# Reviewed vanilla literal fields, not guesses from an arbitrary Java field name.
_DEFAULT_NATIVE_FIELDS = {
    (_DEFAULT_VANILLA, name, _DEFAULT_BOOL): (prop, "bool", ("vanilla", prop))
    for name, prop in (("POWERED", "powered"), ("f_61448_", "powered"),
                       ("WATERLOGGED", "waterlogged"), ("f_61362_", "waterlogged"))
}
_DEFAULT_NATIVE_FIELDS.update({
    (owner, "FACING", _DEFAULT_DIRECTION): ("facing", "direction", ("vanilla", "facing"))
    for owner in (_DEFAULT_VANILLA, BASE + "DirectionalBlock")
})
# The native POWER property is the reviewed vanilla redstone domain, not
# a claim that the add-on locally creates an IntegerProperty.
_DEFAULT_NATIVE_FIELDS[(_DEFAULT_VANILLA, "POWER", _DEFAULT_INT)] = (
    "power", ("integer", 0, 15), ("vanilla", "power"))
_DEFAULT_KNOWN_EXTERNAL = {BASE + name for name in ("Block", "DirectionalBlock", "BaseEntityBlock",
                                                     "SimpleWaterloggedBlock", "EntityBlock")} | {
    _DEFAULT_VANILLA, "java/lang/Object"
}
# DirectionalBlock in the reviewed 1.21.1 profile declares FACING but no
# createBlockStateDefinition override; Block's default implementation is empty.
_DEFAULT_EMPTY_BUILDERS = {BASE + "Block", BASE + "DirectionalBlock"}


def _default_cfg(code, mode):
    if code[:1] != [(mode,)] or not 1 < len(code) <= 4096 or any("?" in op for op in code):
        raise ValueError("missing or opaque block-default method")
    body = code[1:]
    if any(op[:2] in {("STORE", "0"), ("INC", "0")} for op in body):
        raise ValueError("block-default receiver reassigned")
    edges = _saved_control(body)
    reachable = _saved_reachable(edges, 0)
    if any(target <= pc for pc in reachable for target in edges[pc]):
        raise ValueError("loop in block-default method")
    return body, edges, control_predecessors(edges)


def _default_unconditional(body, edges, predecessors, start, stop):
    return (_saved_scope(body, edges, start, "", None)
            and any(body[i] == ("RETURN",) for i in _saved_reachable(edges, stop))
            and linear_predecessors(predecessors, start, stop + 1))


class ReleasedBlockDefaults:
    """Prove constructor state registration and complete declared properties together."""

    def __init__(self, index, mode="--tables"):
        self.index = index
        self.methods = index.tables[mode]
        self.properties = {}
        self.catnip_verified = False

    def type_row(self, owner):
        self.index.require({owner})
        rows = list(owner_method_items(self.methods, owner, "<type>"))
        if len(rows) != 1:
            raise ValueError("missing exact block/property owner " + owner)
        key, metadata = rows[0]
        return key[2], [op[1] for op in metadata if len(op) == 2 and op[0] == "IMPLEMENTS"]

    def property(self, field, trail=()):
        owner, name, desc = field
        if field in self.properties:
            return self.properties[field]
        if owner in _DEFAULT_KNOWN_EXTERNAL:
            if ("class", owner + ".class") in self.index.hashes or owner in self.index.versioned:
                raise ValueError("release shadows reviewed vanilla property owner")
            return _DEFAULT_NATIVE_FIELDS.get(field)
        if owner in trail or len(trail) >= 12:
            raise ValueError("cyclic or deep block property inheritance")
        parent, interfaces = self.type_row(owner)
        declarations = self.methods.get((owner, "<fields>", "-"), [])
        mutable = self.methods.get((owner, "<mutable-properties>", "-"), [])
        named = [op for op in declarations + mutable if len(op) == 3 and op[1] == name]
        if named:
            if named != [("STATIC", name, desc)]:
                raise ValueError("property is not a unique static final field")
            body, edges, predecessors = _default_cfg(self.methods.get((owner, "<clinit>", "()V"), []), "STATIC")
            site = ("PUTSTATIC", *field)
            if body.count(site) != 1:
                raise ValueError("property initializer is absent or repeated")
            end = body.index(site)
            value = None
            if end and len(body[end - 1]) == 4 and body[end - 1][0] == "GETSTATIC":
                start = end - 1
                alias = body[start][1:]
                if alias[2] != desc:
                    raise ValueError("block property alias changes type")
                value = self.property(alias, (*trail, owner))
            elif (desc == _DEFAULT_BOOL and end >= 2 and len(body[end - 2]) == 2
                  and body[end - 2][0] == "STRING" and re.fullmatch(r"[a-z][a-z0-9_]*", body[end - 2][1])
                  and len(body[end - 1]) == 4 and body[end - 1][:2] == ("INVOKESTATIC", _DEFAULT_PROPERTIES + "BooleanProperty")
                  and body[end - 1][2] in {"create", "m_61465_"}
                  and body[end - 1][3] == "(Ljava/lang/String;)" + _DEFAULT_BOOL):
                start = end - 2
                value = body[start][1], "bool", field
            elif desc == _DEFAULT_INT and end >= 4:
                literal, low, high, call = body[end - 4:end]
                if (len(literal) == 2 and literal[0] == "STRING" and re.fullmatch(r"[a-z][a-z0-9_]*", literal[1])
                        and len(low) == len(high) == 2 and low[0] == high[0] == "INT"
                        and low[1].isdigit() and high[1].isdigit() and 0 <= int(low[1]) < int(high[1]) <= 255
                        and len(call) == 4 and call[:2] == ("INVOKESTATIC", _DEFAULT_PROPERTIES + "IntegerProperty")
                        and call[2] in {"create", "m_61631_"}
                        and call[3] == "(Ljava/lang/String;II)" + _DEFAULT_INT):
                    start = end - 4
                    value = literal[1], ("integer", int(low[1]), int(high[1])), field
            if value is None or not _default_unconditional(body, edges, predecessors, start, end):
                raise ValueError("unproved static block property initializer")
        else:
            inherited = [value for interface in interfaces
                         if (value := self.property((interface, name, desc), (*trail, owner))) is not None]
            if len(set(inherited)) > 1:
                raise ValueError("ambiguous interface block property")
            value = (inherited[0] if inherited else
                     self.property((parent, name, desc), (*trail, owner)))
        self.properties[field] = value
        return value

    def field(self, op):
        if len(op) != 4 or op[0] != "GETSTATIC" or op[3] not in {_DEFAULT_BOOL, _DEFAULT_DIRECTION, _DEFAULT_INT}:
            raise ValueError("unsupported default state property field")
        value = self.property(op[1:])
        if value is None:
            raise ValueError("unresolved default state property " + op[2])
        return value

    def declarations(self, owner, trail=(), *, raw=False, follow_parents=True):
        if owner in _DEFAULT_EMPTY_BUILDERS:
            return []
        if owner in trail or len(trail) >= 12:
            raise ValueError("cyclic or deep default state builder inheritance")
        parent, _ = self.type_row(owner)
        methods = [body for name in _DEFAULT_DEFINE
                   if (body := self.methods.get((owner, name, _DEFAULT_DEFINE_DESC))) is not None]
        if not methods:
            if not follow_parents:
                raise ValueError("missing direct state definition builder")
            return self.declarations(parent, (*trail, owner), raw=raw)
        if len(methods) != 1 or methods[0][:1] != [("INSTANCE",)] or len(methods[0]) > 160:
            raise ValueError("ambiguous or opaque state definition builder")
        body = methods[0][1:]
        pos, fields, inherited = 0, [], False
        while pos < len(body):
            if body[pos:] == [("RETURN",)]:
                return fields
            super_call = body[pos:pos + 1] == [("LOAD", "0")]
            if super_call:
                pos += 1
            if body[pos:pos + 1] != [("LOAD", "1")]:
                break
            pos += 1
            if pos + 1 < len(body) and body[pos][:1] == ("INT",):
                if (len(body[pos]) != 2 or not body[pos][1].isdigit()
                        or not 1 <= int(body[pos][1]) <= 16 or body[pos + 1] != ("ARRAY", _DEFAULT_PROPERTY)):
                    break
                parsed = dense_array_rows(body, pos + 2, int(body[pos][1]), 1, (("AASTORE",),))
                if parsed is None:
                    break
                rows, pos = parsed
                fields.extend(row[0] if raw else self.field(row[0]) for row in rows)
                if (pos >= len(body) or len(body[pos]) != 4 or body[pos][:2] != ("INVOKEVIRTUAL", _DEFAULT_BUILDER)
                        or body[pos][2] not in {"add", "m_61104_"}
                        or body[pos][3] != f"([L{_DEFAULT_PROPERTY};)L{_DEFAULT_BUILDER};"):
                    break
                pos += 1
                if not super_call:
                    if body[pos:pos+1] != [("POP",)]:
                        break
                    pos += 1
                    continue
            elif not super_call:
                break
            if (not super_call or inherited or pos >= len(body) or len(body[pos]) != 4
                    or body[pos][:2] != ("INVOKESPECIAL", parent)
                    or body[pos][2] not in _DEFAULT_DEFINE or body[pos][3] != _DEFAULT_DEFINE_DESC):
                break
            if follow_parents:
                fields.extend(self.declarations(parent, (*trail, owner), raw=raw))
            inherited = True
            pos += 1
        raise ValueError("unproved literal state definition builder")

    def constructor(self, owner, parent, descriptor):
        actual_parent, _ = self.type_row(owner)
        constructors = list(owner_method_items(self.methods, owner, "<init>"))
        if actual_parent != parent or len(constructors) != 1 or constructors[0][0][2] != descriptor:
            raise ValueError("review released block constructor or overloads")
        body, edges, predecessors = _default_cfg(constructors[0][1], "INSTANCE")
        # Only this instance may receive the proven final vanilla state. Let a
        # symbolic inherited member refer to the actual selected class or its
        # reviewed parent; do not accept a method declared by another class.
        receivers = {owner, parent, BASE + "Block"}
        ancestry, ancestor = {owner, parent}, parent
        for _ in range(12):
            if ("class", ancestor + ".class") not in self.index.hashes:
                break
            ancestor, _ = self.type_row(ancestor)
            if ancestor in ancestry:
                raise ValueError("cyclic block constructor ancestry")
            ancestry.add(ancestor)
            receivers.add(ancestor)
        else:
            raise ValueError("deep block constructor ancestry")
        sites = [i for i, op in enumerate(body) if len(op) == 4 and op[2] in _DEFAULT_REGISTER
                 and op[3] == f"(L{STATE};)V"]
        supers = [i for i, op in enumerate(body) if len(op) == 4 and op[:3] == ("INVOKESPECIAL", parent, "<init>")]
        if len(sites) != 1 or len(supers) != 1:
            raise ValueError("missing or repeated default registration or superclass constructor")
        end, super_at = sites[0], supers[0]
        if (super_at >= end or body[end][0] != "INVOKEVIRTUAL" or body[end][1] not in receivers
                or not _saved_scope(body, edges, super_at, owner, None)):
            raise ValueError("default registration does not follow this superclass constructor")
        tail = body[end + 1:]
        if tail != [("RETURN",)]:
            # Reviewed Zeta IZetaBlock.setCreativeTab is a presentation-only
            # default method. Permit its exact optional module-guarded tail,
            # not arbitrary helpers that could overwrite the default state.
            params = method_parameters(descriptor)
            if (parent != "org/violetmoon/zeta/block/ZetaBlock" or not params
                    or params[0] != "Lorg/violetmoon/zeta/module/ZetaModule;" or len(tail) != 10
                    or tail[:4] != [("LOAD", "1"), ("IFNONNULL", str(end + 4)), ("RETURN",), ("LOAD", "0")]
                    or len(tail[4]) != 4 or tail[4][:2] != ("GETSTATIC", "net/minecraft/world/item/CreativeModeTabs")
                    or tail[4][3] != "Lnet/minecraft/resources/ResourceKey;"
                    or len(tail[5]) != 4 or tail[5][:2] != ("GETSTATIC", BASE + "Blocks")
                    or tail[5][3] != f"L{BASE}Block;" or tail[6] not in {("INT", "0"), ("INT", "1")}
                    or len(tail[7]) != 4 or tail[7][0] != "INVOKEVIRTUAL" or tail[7][1] not in receivers
                    or tail[7][2:] != ("setCreativeTab", "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/world/level/ItemLike;Z)L" + BASE + "Block;")
                    or tail[8:] != [("POP",), ("RETURN",)]):
                raise ValueError("unproved tail after default state registration")
        def root_at(pos):
            if body[pos:pos + 2] != [("LOAD", "0"), ("LOAD", "0")]:
                return None
            start = pos + 2
            if start >= end:
                return None
            op = body[start]
            if (len(op) == 4 and op[0] == "INVOKEVIRTUAL" and op[1] in receivers
                    and op[2] in _DEFAULT_STATE and op[3] == f"()L{STATE};"):
                return start + 1
            if (len(op) == 4 and op[0] == "GETFIELD" and op[1] in receivers and op[2] == "stateDefinition"
                    and op[3] == f"L{_DEFAULT_STATE_DEFINITION};" and start + 2 < end
                    and len(body[start + 1]) == 4 and body[start + 1][:2] == ("INVOKEVIRTUAL", _DEFAULT_STATE_DEFINITION)
                    and body[start + 1][2] in {"any", "m_61090_"} and body[start + 1][3] == f"()L{_DEFAULT_HOLDER};"
                    and body[start + 2] == ("CHECKCAST", STATE)):
                return start + 3
            return None
        candidates = [(start, pos) for start in range(super_at + 1, end)
                      if (pos := root_at(start)) is not None]
        if len(candidates) != 1:
            raise ValueError("missing or ambiguous this-state default producer")
        start, pos = candidates[0]
        chosen = self.literal_assignments(body, pos, end)
        if not chosen or not _default_unconditional(body, edges, predecessors, start, end):
            raise ValueError("conditional or unreachable default registration")
        return self.complete_values(owner, chosen)

    def literal_assignments(self, body, pos, end):
        """Decode only a complete chain of literal writes to the current state."""
        chosen = {}
        while pos < end:
            name, kind, identity = self.field(body[pos])
            if name in chosen:
                raise ValueError("repeated default state property " + name)
            pos += 1
            if (kind == "bool" and body[pos:pos+1] in [[("INT", "0")], [("INT", "1")]]
                    and body[pos+1:pos+2] == [("INVOKESTATIC", "java/lang/Boolean", "valueOf", "(Z)Ljava/lang/Boolean;")]):
                value = "true" if body[pos][1] == "1" else "false"
                pos += 2
            elif (kind == "direction" and pos < end and len(body[pos]) == 4
                  and body[pos][:2] == ("GETSTATIC", _DEFAULT_DIR)
                  and body[pos][2] in {"DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST"}
                  and body[pos][3] == f"L{_DEFAULT_DIR};"):
                value = body[pos][2].lower()
                pos += 1
            elif (isinstance(kind, tuple) and kind[0] == "integer" and pos < end
                  and len(body[pos]) == 2 and body[pos][0] == "INT" and body[pos][1].isdigit()
                  and kind[1] <= int(body[pos][1]) <= kind[2]
                  and body[pos + 1:pos + 2] == [("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;")]):
                value = body[pos][1]
                pos += 2
            else:
                raise ValueError("nonliteral or mismatched default state value")
            if (pos + 1 >= end or len(body[pos]) != 4 or body[pos][0] != "INVOKEVIRTUAL"
                    or body[pos][1] not in {STATE, _DEFAULT_HOLDER} or body[pos][2] not in _DEFAULT_SET
                    or body[pos][3] != f"(L{_DEFAULT_PROPERTY};Ljava/lang/Comparable;)Ljava/lang/Object;"
                    or body[pos + 1] != ("CHECKCAST", STATE)):
                raise ValueError("unproved fluent default state assignment")
            chosen[name] = identity, value
            pos += 2
        return chosen

    def complete_values(self, owner, chosen):
        declared = self.declarations(owner)
        if (len(declared) != len(chosen) or len(set(declared)) != len(declared)
                or {(name, identity) for name, _, identity in declared} != {(name, identity) for name, (identity, _) in chosen.items()}):
            raise ValueError("default assignment does not cover the complete declared state")
        return {name: value for name, (_, value) in sorted(chosen.items())}

    def virtual_constructor(self, owner, parent, descriptor, key):
        """A selected concrete supplier uses one parent-registered virtual default."""
        props = f"L{BASE}state/BlockBehaviour$Properties;"
        parent_desc = f"({props})V"
        block = BASE + "Block"
        getter = ("getDefaultState", f"()L{STATE};")
        definition = ("getStateDefinition", f"()L{_DEFAULT_STATE_DEFINITION};")
        if (descriptor != "()V" or self.type_row(owner)[0] != parent
                or self.type_row(parent)[0] != block
                or any(("class", name + ".class") in self.index.hashes or name in self.index.versioned
                       for name in (block, STATE, _DEFAULT_HOLDER, _DEFAULT_STATE_DEFINITION))):
            raise ValueError("unproved concrete virtual-default ancestry")
        if any(len(list(owner_method_items(self.methods, name, "<init>"))) != 1 for name in (owner, parent)):
            raise ValueError("review virtual-default constructor overloads")
        if any((name, *definition) in self.methods
               or (name, "registerDefaultState", f"(L{STATE};)V") in self.methods
               for name in (owner, parent)):
            raise ValueError("virtual default shadows native state definition or registration")
        child = self.methods.get((owner, "<init>", descriptor), [])
        # The only argument producer is a static properties factory on the
        # exact selected registry identifier; it never receives this instance.
        if (len(child) != 6 or child[:3] != [("INSTANCE",), ("LOAD", "0"), ("GETSTATIC", *key)]
                or len(child[3]) != 4 or child[3][0] != "INVOKESTATIC"
                or child[3][3] != f"({key[2]}){props}"
                or child[4:] != [("INVOKESPECIAL", parent, "<init>", parent_desc), ("RETURN",)]):
            raise ValueError("unproved concrete virtual-default constructor")
        parent_init = self.methods.get((parent, "<init>", parent_desc), [])
        if (len(parent_init) != 9 or parent_init[:7] != [
                ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"),
                ("INVOKESPECIAL", block, "<init>", parent_desc),
                ("LOAD", "0"), ("LOAD", "0"), ("INVOKEVIRTUAL", parent, *getter)]
                or parent_init[7] not in {("INVOKEVIRTUAL", name, "registerDefaultState", f"(L{STATE};)V")
                                          for name in (parent, block)}
                or parent_init[8] != ("RETURN",)):
            raise ValueError("unproved parent virtual default registration")
        base_getter = self.methods.get((parent, *getter), [])
        if (len(base_getter) != 6 or base_getter[:2] != [("INSTANCE",), ("LOAD", "0")]
                or base_getter[2] not in {("INVOKEVIRTUAL", name, *definition) for name in (parent, block)}
                or base_getter[3:] != [
                    ("INVOKEVIRTUAL", _DEFAULT_STATE_DEFINITION, "any", f"()L{_DEFAULT_HOLDER};"),
                    ("CHECKCAST", STATE), ("ARETURN",)]):
            raise ValueError("unproved parent virtual default factory")
        concrete = self.methods.get((owner, *getter), [])
        if (not 4 < len(concrete) <= 160
                or concrete[:3] != [("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", parent, *getter)]
                or concrete[-1] != ("ARETURN",)):
            raise ValueError("unproved concrete virtual default factory")
        chosen = self.literal_assignments(concrete, 3, len(concrete) - 1)
        if not chosen:
            raise ValueError("empty concrete virtual default factory")
        return self.complete_values(owner, chosen)

    def integer_domain(self, rule):
        owner, field = rule["owner"], rule["field"]
        # The selected direct array cell must belong to the released builder,
        # but a range-only binding need not invent the other property domains.
        fields = self.declarations(owner, raw=True, follow_parents=False)
        matches = [op for op in fields if len(op) == 4 and op[2:] == (field, _DEFAULT_INT)]
        if len(matches) != 1:
            raise ValueError("missing or ambiguous direct integer property in state builder")
        name, kind, identity = self.field(matches[0])
        if name != rule["property"] or not isinstance(kind, tuple) or kind[0] != "integer":
            raise ValueError("released integer property identity changed")
        _, minimum, maximum = kind
        origin = "vanilla_power" if identity == ("vanilla", "power") else "literal"
        if origin != rule["origin"]:
            raise ValueError("review changed integer property factory or vanilla alias")
        # The native enum/model slots are reviewed, zero-based and finite.
        # A source update may not make the native model array index unsafe.
        if minimum != 0 or maximum + 1 != rule["count"]:
            raise ValueError("review released integer property range against native model domain")
        return dict(owner=owner, property=name, origin=origin, minimum=minimum, maximum=maximum)

    def enum_field(self, owner, field):
        # The released builder must refer to this exact static field. Java
        # may declare a complete EnumProperty factory through Property<T>
        # (e.g. Create's BeltBlock); the factory below still proves its type.
        references = [op for op in self.declarations(owner, raw=True, follow_parents=False)
                      if len(op) == 4 and op[:3] == ("GETSTATIC", owner, field)]
        if len(references) != 1 or references[0][3] not in {_DEFAULT_ENUM, f"L{_DEFAULT_PROPERTY};"}:
            raise ValueError("missing direct enum property in released state builder")
        descriptor = references[0][3]
        declarations = self.methods.get((owner, "<fields>", "-"), [])
        mutable = self.methods.get((owner, "<mutable-properties>", "-"), [])
        named = [op for op in declarations + mutable if len(op) == 3 and op[1] == field]
        if named != [("STATIC", field, descriptor)]:
            raise ValueError("enum property is not a static final field")
        body, edges, predecessors = _default_cfg(self.methods.get((owner, "<clinit>", "()V"), []), "STATIC")
        site = ("PUTSTATIC", owner, field, descriptor)
        if body.count(site) != 1:
            raise ValueError("enum property initializer is absent or repeated")
        return body, edges, predecessors, body.index(site), descriptor

    def literal_direction_enum_table(self, owner, rule):
        # Some source enums store a vanilla direction beside an independent
        # literal string (e.g. LimitedBarrelBlock.VerticalFacing). Prove the
        # exact constructor operands, but never interpret the direction.
        from port_table import Table, Value

        direction = f"L{_DEFAULT_DIR};"
        if ("class", _DEFAULT_DIR + ".class") in self.index.hashes or _DEFAULT_DIR in self.index.versioned:
            raise ValueError("release shadows reviewed opaque vanilla direction")
        desc = f"(Ljava/lang/String;ILjava/lang/String;{direction}I)V"
        constructors = list(owner_method_items(self.methods, owner, "<init>"))
        if len(constructors) != 1 or constructors[0][0] != (owner, "<init>", desc):
            raise ValueError("unproved literal direction enum constructor")
        code = constructors[0][1]
        if (len(code) != 15 or code[:5] != [
                ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"),
                ("INVOKESPECIAL", "java/lang/Enum", "<init>", "(Ljava/lang/String;I)V")]
                or code[-1] != ("RETURN",)):
            raise ValueError("unproved literal direction enum constructor")
        assignments = []
        for i, field_type in enumerate(("Ljava/lang/String;", direction, "I"), 3):
            at = 5 + (i - 3) * 3
            put = code[at + 2]
            if (code[at:at + 2] != [("LOAD", "0"), ("LOAD", str(i))]
                    or len(put) != 4 or put[:2] != ("PUTFIELD", owner) or put[3] != field_type):
                raise ValueError("unproved literal direction enum field assignments")
            assignments.append(("INSTANCE", put[2], field_type))
        fields = self.methods.get((owner, "<fields>", "-"), [])
        if (len(set(assignments)) != 3
                or set(op for op in fields if op[:1] == ("INSTANCE",)) != set(assignments)):
            raise ValueError("unproved final literal direction enum fields")

        init = (owner, "<clinit>", "()V")
        body, edges, _ = _default_cfg(self.methods.get(init, []), "STATIC")
        if body[-1] != ("RETURN",) or edges != [(i + 1,) for i in range(len(body) - 1)] + [()]:
            raise ValueError("unproved linear literal direction enum initialization")
        cells = [(i, op) for i, op in enumerate(body) if op[:2] == ("GETSTATIC", _DEFAULT_DIR)]
        if len(cells) != len(rule["variants"]):
            raise ValueError("unproved literal direction enum operands")
        allowed = set()
        for ordinal, (variant, (at, op)) in enumerate(zip(rule["variants"], cells, strict=True)):
            expected = ("GETSTATIC", _DEFAULT_DIR, rule["opaque_directions"][variant], direction)
            if (op != expected or at < 5 or at + 3 >= len(body)
                    or body[at - 5:at - 1] != [
                        ("NEW", owner), ("DUP",), ("STRING", variant), ("INT", str(ordinal))]
                    or len(body[at - 1]) != 2 or body[at - 1][0] != "STRING"
                    or body[at + 1:at + 4] != [
                        ("INT", str(ordinal)), ("INVOKESPECIAL", owner, "<init>", desc),
                        ("PUTSTATIC", owner, variant, f"L{owner};")]):
                raise ValueError("unproved literal direction enum operands")
            allowed.add(op[1:])

        class LiteralDirectionTable(Table):
            def constant(self, key):
                if key in allowed:
                    return Value(_DEFAULT_DIR)
                return super().constant(key)

            def fold(self, method, code, slots):
                if method != init and any(
                        op[:2] == ("GETSTATIC", _DEFAULT_DIR)
                        or (len(op) == 4 and op[0] == "GETFIELD" and op[3] == direction)
                        for op in code):
                    raise ValueError("opaque vanilla direction cannot be interpreted")
                return super().fold(method, code, slots)

        return LiteralDirectionTable

    def enum_domain(self, rule, jar, release):
        from port_layouts import enum_entries
        from port_items import nested_methods_many
        from port_settings import catnip_member

        owner, field, enum = rule["owner"], rule["field"], rule["enum"]
        body, edges, predecessors, end, descriptor = self.enum_field(owner, field)
        if (end < 3 or body[end - 3:end - 1] != [("STRING", rule["property"]), ("CLASS", f"L{enum};")]
                or len(body[end - 1]) != 4 or body[end - 1][:2] != ("INVOKESTATIC", _DEFAULT_PROPERTIES + "EnumProperty")
                or body[end - 1][2] not in {"create", "m_61587_"}
                or body[end - 1][3] != "(Ljava/lang/String;Ljava/lang/Class;)" + _DEFAULT_ENUM
                or not _default_unconditional(body, edges, predecessors, end - 3, end)):
            raise ValueError("unproved complete enum property factory or filtered enum subset")
        for alias in rule.get("aliases", []):
            alias_body, alias_edges, alias_pred, alias_end, alias_descriptor = self.enum_field(
                alias["owner"], alias["field"])
            if (not alias_end or alias_body[alias_end - 1] != ("GETSTATIC", owner, field, descriptor)
                    or (alias_descriptor == _DEFAULT_ENUM and descriptor != _DEFAULT_ENUM)
                    or not _default_unconditional(alias_body, alias_edges, alias_pred, alias_end - 1, alias_end)):
                raise ValueError("unproved shared enum property alias")
        parent, interfaces = self.type_row(enum)
        if parent != "java/lang/Enum" or "net/minecraft/util/StringRepresentable" not in interfaces:
            raise ValueError("expected a released serializable block enum")
        enum_rule = {"owner": enum, "variants": rule["variants"]}
        if "opaque_directions" in rule:
            entries = list(enum_entries(
                self.methods, enum_rule, table_factory=self.literal_direction_enum_table(enum, rule)))
        else:
            entries = list(enum_entries(self.methods, enum_rule))
        getters = [(key, code) for key, code in owner_method_items(self.methods, enum)
                   if key[1] in {"getSerializedName", "m_7912_"} and key[2] == "()Ljava/lang/String;"]
        if len(getters) != 1:
            raise ValueError("missing or ambiguous enum serialized-name method")
        getter, code = getters[0]
        values = []
        if rule["serialization"] == "literal_field":
            if (len(code) != 4 or code[:2] != [("INSTANCE",), ("LOAD", "0")]
                    or len(code[2]) != 4 or code[2][:2] != ("GETFIELD", enum) or code[2][3] != "Ljava/lang/String;"
                    or code[-1] != ("ARETURN",) or ("INSTANCE", code[2][2], code[2][3])
                    not in self.methods.get((enum, "<fields>", "-"), [])):
                raise ValueError("unproved literal enum serialized-name getter")
            values = [table.method(getter, [value]) for _, table, value in entries]
        else:
            if (len(code) < 4 or code[:2] != [("INSTANCE",), ("LOAD", "0")] or len(code[2]) != 4
                    or code[2][0] != "INVOKEVIRTUAL" or code[2][1] not in {enum, "java/lang/Enum"}
                    or code[2][2:] != ("name", "()Ljava/lang/String;")):
                raise ValueError("unproved enum name receiver")
            if rule["serialization"] == "locale_root":
                if code[3:] != [_DEFAULT_LOCALE, _DEFAULT_LOWER, ("ARETURN",)]:
                    raise ValueError("enum serialized-name is not exact ROOT locale lower-case")
            else:
                if code[3:] != [("INVOKESTATIC", _DEFAULT_CATNIP_LANG, "asId",
                                 "(Ljava/lang/String;)Ljava/lang/String;"), ("ARETURN",)]:
                    raise ValueError("enum serialized-name does not call reviewed Catnip helper")
                if not self.catnip_verified:
                    library = catnip_member(jar, release)
                    methods = nested_methods_many(jar, library, [_DEFAULT_CATNIP_LANG], outer=release)
                    if methods.get((_DEFAULT_CATNIP_LANG, "asId", "(Ljava/lang/String;)Ljava/lang/String;")) != [
                        ("STATIC",), ("LOAD", "0"), _DEFAULT_LOCALE, _DEFAULT_LOWER, ("ARETURN",)
                    ]:
                        raise ValueError("unproved embedded Catnip enum serialization")
                    self.catnip_verified = True
            # The reviewed enum symbols are ASCII uppercase plus underscores.
            # ROOT lower-casing is exact, unlike the ambient process locale.
            values = [name.lower() for name, _, _ in entries]
        if (len(values) != len(entries) or not all(isinstance(value, str) and re.fullmatch(r"[a-z0-9_]+", value)
                                                  for value in values)
                or len(set(values)) != len(values)):
            raise ValueError("invalid or duplicate serialized enum value")
        result = dict(owner=owner, property=rule["property"], enum=enum, serialization=rule["serialization"],
                      variants=dict(zip(rule["variants"], values, strict=True)))
        if "opaque_directions" in rule:
            result["opaque_directions"] = rule["opaque_directions"]
        return result


def native_boolean_variant_rules(policy):
    """Only bind the existing complete boolean fields in the owner's exact order."""
    if "native_boolean_variants" not in policy:
        return {}
    names = policy["native_boolean_variants"]
    bindings = policy.get("bindings", {})
    if (not isinstance(names, dict) or not 1 <= len(names) <= 16 or not isinstance(bindings, dict)
            or any(not isinstance(key, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,63}", key)
                   or key not in bindings or not isinstance(mode, str)
                   or mode not in ("rows", "rows_and_selector") for key, mode in names.items())):
        raise ValueError("invalid native boolean variant selection")
    result = {}
    for key, mode in sorted(names.items()):
        rule = bindings[key]
        props = rule.get("properties") if isinstance(rule, dict) else None
        if (not isinstance(rule, dict) or rule.get("boolean_constants") is not True
                or not isinstance(props, list) or not 1 <= len(props) <= 4
                or any(not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,63}", name)
                       for name in props) or len(set(props)) != len(props)):
            raise ValueError(f"{key}: native variants need existing complete boolean defaults")
        result[key] = (tuple(props), mode)
    return result


def native_boolean_variant_lines(rules, selected):
    """Generate the old native Cartesian order; do not grant a placement or state transition."""
    lines = []
    for key, (props, mode) in rules.items():
        values = selected.get(key)
        if (not isinstance(values, dict) or set(values) != set(props)
                or any(value not in ("true", "false") for value in values.values())):
            raise ValueError(f"{key}: missing complete proved boolean defaults")
        defaults = [values[name] == "true" for name in props]
        constants = [f"{key}_{name}".upper() for name in props]
        name = key.upper() + "_NATIVE_VARIANTS"
        size = len(props)
        lines.extend(("", f"pub(crate) const {name}: [([bool; {size}], &str); {1 << size}] = ["))
        for row in product(*((value, not value) for value in defaults)):
            operands = ", ".join(constant if bit == default else "!" + constant
                                 for constant, bit, default in zip(constants, row, defaults, strict=True))
            selector = ",".join(f"{name}={str(bit).lower()}" for name, bit in zip(props, row, strict=True))
            # Emit compact tuples only within the standard small-expression
            # width; longer rows keep the same stable multiline array shape.
            line = f"    ([{operands}], {json.dumps(selector)}),"
            if len(line) <= 60:
                lines.append(line)
            else:
                lines.extend(("    (", f"        [{operands}],", f"        {json.dumps(selector)},", "    ),"))
        lines.append("];")
        if mode == "rows_and_selector":
            lines.extend(("", f"pub(crate) fn {key}_native_selector(values: [bool; {size}]) -> &'static str {{"))
            terms = [f"usize::from(values[{i}] != {constant})" for i, constant in enumerate(constants)]
            terms = [f"({term} << {size - i - 1})" if i + 1 < size else term
                     for i, term in enumerate(terms)]
            expression = " | ".join(terms)
            if len(terms) == 1 or len(f"    let index = {expression};") <= 100:
                lines.append(f"    let index = {expression};")
            else:
                lines.append(f"    let index = {terms[0]}")
                lines.extend(f"        | {term}" + (";" if i == len(terms) - 1 else "")
                             for i, term in enumerate(terms[1:], 1))
            lines.extend((f"    {name}[index].1", "}"))
    return lines


def render_locked_boolean_variants(raw, before, after):
    """Append native registration rows from the exact protected prior bool constants."""
    if (not isinstance(before, dict) or not isinstance(after, dict)
            or "archive" in before or "native_boolean_variants" in before
            or {key: value for key, value in after.items() if key != "native_boolean_variants"} != before):
        raise ValueError("retained native variants may only add the binding selection")
    rules = native_boolean_variant_rules(after)
    if not rules:
        raise ValueError("retained native variants need a new selection")
    text = raw.decode("utf-8")
    header = "//! Generated from released block state registration by scripts/port_blocks.py. Do not edit.\n"
    if (not text.startswith(header) or not text.endswith("\n") or "\r" in text
            or "_NATIVE_VARIANTS" in text or "_native_selector(" in text):
        raise ValueError("retained block-default output must be the original unbound generation")
    selected = {}
    for key, (props, _) in rules.items():
        values = {}
        for prop in props:
            name = f"{key}_{prop}".upper()
            matches = re.findall(rf"^pub\(crate\) const {name}: bool = (true|false);$", text, re.MULTILINE)
            if len(matches) != 1 or text.count(f"const {name}: ") != 1:
                raise ValueError(f"{key}.{prop}: retained boolean declaration differs")
            values[prop] = matches[0]
        selected[key] = values
    return raw + ("\n".join(native_boolean_variant_lines(rules, selected)) + "\n").encode()


def block_defaults_module(jar, policy, expected):
    """Emit exact complete source defaults. Native state transitions remain caller-owned."""
    from port_factory_receivers import ClassIndex, OWNER
    from port_factory_block_entities import fabric_callback, rust_string_array_lines
    from port_hooks import reviewed_gameplay_archive
    if (not isinstance(policy, dict) or policy.keys() - {"bindings", "domains", "enums", "archive", "native_boolean_variants"}
            or any(not isinstance(policy.get(key, {}), dict) for key in ("bindings", "domains", "enums"))):
        raise ValueError("invalid block-default selection")
    bindings, domains, enums = (policy.get(key, {}) for key in ("bindings", "domains", "enums"))
    native_variants = native_boolean_variant_rules(policy)
    count = len(bindings) + len(domains) + len(enums)
    if not 1 <= count <= 48 or len(bindings.keys() | domains.keys() | enums.keys()) != count:
        raise ValueError("invalid or overlapping block-default and domain selections")
    if "archive" in policy:
        jar, expected = reviewed_gameplay_archive(jar, policy["archive"])
    release = Release(jar, normalize=False)
    if release.sha256 != expected:
        raise ValueError("changed block-default release")
    selected = {}
    with zipfile.ZipFile(jar) as archive:
        virtual_factory = any(isinstance(rule, dict) and "virtual" in rule for rule in bindings.values())
        # Fabric startup may contain class literals before registration, as in
        # the existing machine-owner pass. Preserve the same typed route proof.
        mode = "--typed-tables" if enums or virtual_factory else "--tables"
        index = ClassIndex(archive, release.hashes, {mode: "<type>"},
                           max_classes=64, max_member=MAX_MEMBER)
        if virtual_factory:
            index.tables["--tables"] = index.tables[mode]
        proof = ReleasedBlockDefaults(index, mode)
        for key, rule in sorted(bindings.items()):
            required = {"owner", "super", "constructor", "properties"}
            if (not re.fullmatch(r"[a-z][a-z0-9_]*", key) or not isinstance(rule, dict)
                    or not required <= rule.keys() or rule.keys() - required - {"boolean_constants", "virtual"}
                    or ("boolean_constants" in rule and rule["boolean_constants"] is not True)
                    or not all(isinstance(rule[k], str) and OWNER.fullmatch(rule[k]) for k in ("owner", "super"))
                    or not isinstance(rule["constructor"], str) or method_parameters(rule["constructor"]) is None
                    or not rule["constructor"].endswith(")V")
                    or not isinstance(rule["properties"], list) or not 1 <= len(rule["properties"]) <= 16
                    or not all(isinstance(k, str) and re.fullmatch(r"[a-z][a-z0-9_]*", k) for k in rule["properties"])
                    or len(set(rule["properties"])) != len(rule["properties"])):
                raise ValueError("invalid reviewed block-default binding")
            if "virtual" in rule:
                virtual = rule["virtual"]
                names = {"namespace", "common", "field", "load", "blocks", "entities"}
                if (not isinstance(virtual, dict) or virtual.keys() != names
                        or not isinstance(virtual["namespace"], str) or not re.fullmatch(r"[a-z0-9_]+", virtual["namespace"])
                        or not isinstance(virtual["common"], str) or not OWNER.fullmatch(virtual["common"])
                        or any(not isinstance(virtual[name], str) or not re.fullmatch(_JAVA_NAME, virtual[name])
                               for name in ("field", "load", "blocks", "entities"))):
                    raise ValueError("invalid reviewed virtual-default registration")
                registry_key = fabric_callback(
                    proof.index, virtual["namespace"], virtual["common"],
                    {name: virtual[name] for name in ("load", "blocks", "entities")},
                    selected_block=(virtual["field"], key, rule["owner"]),
                )
                values = proof.virtual_constructor(rule["owner"], rule["super"], rule["constructor"], registry_key)
            else:
                values = proof.constructor(rule["owner"], rule["super"], rule["constructor"])
            if set(values) != set(rule["properties"]):
                raise ValueError(f"{key}: review changed block-default property domain")
            selected[key] = dict(owner=rule["owner"], properties=values)
            if rule.get("boolean_constants"):
                if any(value not in {"true", "false"} for value in values.values()):
                    raise ValueError(f"{key}: expected complete boolean block defaults")
                selected[key]["boolean_constants"] = True
        for key, rule in sorted(domains.items()):
            if (not re.fullmatch(r"[a-z][a-z0-9_]*", key) or not isinstance(rule, dict)
                    or set(rule) != {"owner", "field", "property", "origin", "count"}
                    or not isinstance(rule["owner"], str) or not OWNER.fullmatch(rule["owner"])
                    or not isinstance(rule["field"], str) or not re.fullmatch(_JAVA_NAME, rule["field"])
                    or not isinstance(rule["property"], str) or not re.fullmatch(r"[a-z][a-z0-9_]*", rule["property"])
                    or not isinstance(rule["origin"], str) or rule["origin"] not in {"literal", "vanilla_power"}
                    or type(rule["count"]) is not int or not 2 <= rule["count"] <= 256):
                raise ValueError("invalid reviewed block integer-domain binding")
            selected[key] = proof.integer_domain(rule)
        for key, rule in sorted(enums.items()):
            if (not re.fullmatch(r"[a-z][a-z0-9_]*", key) or not isinstance(rule, dict)
                    or not {"owner", "field", "property", "enum", "serialization", "variants"} <= rule.keys()
                    or rule.keys() - {"owner", "field", "property", "enum", "serialization", "variants", "aliases", "opaque_directions"}
                    or not all(isinstance(rule[k], str) and OWNER.fullmatch(rule[k]) for k in ("owner", "enum"))
                    or not isinstance(rule["field"], str) or not re.fullmatch(_JAVA_NAME, rule["field"])
                    or not isinstance(rule["property"], str) or not re.fullmatch(r"[a-z][a-z0-9_]*", rule["property"])
                    or not isinstance(rule["serialization"], str)
                    or rule["serialization"] not in {"literal_field", "locale_root", "catnip_root"}
                    or not isinstance(rule["variants"], list) or not 2 <= len(rule["variants"]) <= 64
                    or not all(isinstance(v, str) and re.fullmatch(r"[A-Z][A-Z0-9_]*", v) for v in rule["variants"])
                    or len(set(rule["variants"])) != len(rule["variants"])
                    or ("opaque_directions" in rule and (
                        rule["serialization"] != "literal_field"
                        or not isinstance(rule["opaque_directions"], dict)
                        or set(rule["opaque_directions"]) != set(rule["variants"])
                        or not all(isinstance(value, str) and value in {"NORTH", "SOUTH", "WEST", "EAST", "UP", "DOWN"}
                                   for value in rule["opaque_directions"].values())))
                    or not isinstance(rule.get("aliases", []), list) or len(rule.get("aliases", [])) > 8
                    or any(not isinstance(alias, dict) or alias.keys() != {"owner", "field"}
                           or not isinstance(alias["owner"], str) or not OWNER.fullmatch(alias["owner"])
                           or not isinstance(alias["field"], str) or not re.fullmatch(_JAVA_NAME, alias["field"])
                           for alias in rule.get("aliases", []))):
                raise ValueError("invalid reviewed block enum-domain binding")
            selected[key] = proof.enum_domain(rule, jar, release)
    lines = ["//! Generated from released block state registration by scripts/port_blocks.py. Do not edit."]
    selectors = [key for key in sorted(bindings) if not selected[key].get("boolean_constants")]
    if selectors:
        lines += ["", "pub(crate) fn properties(block: &str) -> Option<&'static str> {", "    Some(match block {"]
        for key in selectors:
            row = selected[key]
            selector = ",".join(f"{name}={value}" for name, value in row["properties"].items())
            lines.append(f"        {json.dumps(key)} => {json.dumps(selector)},")
        lines += ["        _ => return None,", "    })", "}"]
    boolean_rows = [(f"{key}_{name}".upper(), value)
                    for key in sorted(bindings) if selected[key].get("boolean_constants")
                    for name, value in selected[key]["properties"].items()]
    emitted = [key for key, _ in boolean_rows] + [key.upper() for key in domains.keys() | enums.keys()]
    emitted.extend(key.upper() + "_NATIVE_VARIANTS" for key in native_variants)
    if len(emitted) != len(set(emitted)):
        raise ValueError("overlapping generated block-default constant names")
    if boolean_rows:
        lines.append("")
        lines.extend(f"pub(crate) const {key}: bool = {value};" for key, value in boolean_rows)
    if domains:
        lines.append("")
        for key in sorted(domains):
            row = selected[key]
            lines.append(f"pub(crate) const {key.upper()}: std::ops::RangeInclusive<u8> = {row['minimum']}..={row['maximum']};")
    if enums:
        lines.append("")
        for key in sorted(enums):
            entries = list(selected[key]["variants"].values())
            lines.extend(rust_string_array_lines(key.upper(), entries))
    lines.extend(native_boolean_variant_lines(
        native_variants, {key: selected[key]["properties"] for key in native_variants}))
    return ("\n".join(lines) + "\n").encode(), selected


def placement_module(jar, policy, expected):
    """Generate only the direction at a selected state write; item admission and other fields stay native."""
    from port_registrate import release_methods
    release = Release(jar, normalize=False)
    if release.sha256 != expected or not isinstance(policy, dict) or not policy:
        raise ValueError("changed release or empty placement selection")
    lines = ["// Generated from the released placement methods by scripts/port_blocks.py.",
             "use moddedmc_api::content::placement::LookRule;", ""]
    with zipfile.ZipFile(jar) as archive:
        synthetic = {r["oriented_enum"]+"$1" for r in policy.values() if isinstance(r,dict) and isinstance(r.get("oriented_enum"),str)}
        methods = release_methods(release, archive, lambda c: "--enum-switch-init" if c in synthetic else "--tables")
        for key, rule in sorted(policy.items()):
            if not re.fullmatch(r"[a-z][a-z0-9_]*", key) or not isinstance(rule, dict):
                raise ValueError("invalid placement selection")
            method = tuple(rule["method"])
            if len(method) != 3 or not all(isinstance(x,str) for x in method):
                raise ValueError("expected a complete placement method")
            ops = methods.get(method, [])
            if set(rule) in ({"method","property"},{"method","property","through"},{"method","property","vertical"}):
                value = placement_write(methods, method, ops, rule)
                lines.append(f"pub(crate) const {key.upper()}: LookRule = LookRule::{value};")
            elif set(rule) == {"method","oriented_enum","declared_by"}:
                enum = rule["oriented_enum"]
                if not isinstance(enum, str) or not isinstance(rule["declared_by"], str):
                    raise ValueError("invalid oriented block binding")
                desc = "L"+method[0].rsplit("/",1)[0]+"/DirectionType;"
                field = (method[0],"INSTANCE",desc)
                selection = methods.get((rule["declared_by"],"getDirectionType",f"(){desc}"), [])
                init = methods.get((method[0],"<clinit>","()V"), [])
                if (selection != [("INSTANCE",),("GETSTATIC",*field),("ARETURN",)] or
                    init[:5]!=[("STATIC",),("NEW",method[0]),("DUP",),
                        ("INVOKESPECIAL",method[0],"<init>","()V"),("PUTSTATIC",*field)] or
                    init.count(("PUTSTATIC",*field))!=1 or
                    methods.get((method[0],"rotate",f"(L{enum};)L{enum};")) != [("INSTANCE",),("LOAD","1"),
                        ("INVOKEVIRTUAL",enum,"rotate",f"()L{enum};"),("ARETURN",)]):
                    raise ValueError("block does not select this orientation and rotation")
                limit, targets = placement_oriented(methods, method, ops, enum)
                lines += [f"pub(crate) const {key.upper()}: LookRule = LookRule::Oriented {{",
                          f"    down: {limit[0]},", f"    up: {limit[1]},", "};", "",
                          f"pub(crate) fn {key}_next(state: &str) -> Option<&'static str> {{",
                          "    Some(match state {"]
                lines += [f'        "{a}" => "{b}",' for a,b in targets]
                lines += ["        _ => return None,", "    })", "}"]
            else:
                raise ValueError("unknown placement policy")
    return ("\n".join(lines)+"\n").encode()


_PDIR = "net/minecraft/core/Direction"
_PCTX = "net/minecraft/world/item/context/BlockPlaceContext"
_PUSE = "net/minecraft/world/item/context/UseOnContext"
_PPLAYER = "net/minecraft/world/entity/player/Player"
_PPROP = BASE+"state/properties/"
_PSET = ("INVOKEVIRTUAL", STATE, "setValue", f"(L{_PPROP}Property;Ljava/lang/Comparable;)Ljava/lang/Object;")
_OPPOSITE = ("INVOKEVIRTUAL",_PDIR,"getOpposite",f"()L{_PDIR};")


def placement_write(methods, method, ops, rule):
    owner, name, desc = method
    field = tuple(rule["property"])
    if len(field) != 2 or not ops or ops[0] != ("INSTANCE",):
        raise ValueError("missing placement instance/property")
    def unique(indices, reason):
        items = list(indices)
        if len(items) != 1: raise ValueError(reason)
        return items[0]
    def prop(body):
        return unique((i for i,x in enumerate(body) if x == ("GETSTATIC",*field,f"L{_PPROP}EnumProperty;")),
                      "missing or ambiguous placement property")
    def prohibit_jump_into(body, begin, end):
        # Reader branch labels count real JVM instructions (the mode header is not one).
        # Entering after the start of the producer could substitute another stack value.
        for op in body:
            targets = (op[1:2] if op[0].startswith(("IF","GOTO")) else
                       [op[1], *op[3::2]] if op[0] in ("TABLESWITCH","LOOKUPSWITCH") else ())
            if any(begin < int(target) + 1 <= end for target in targets):
                raise ValueError("branch enters placement data flow")

    def producer(body, ends):
        for cls, getter, kind, root in [
                (_PCTX,"getNearestLookingDirection","NearestOpposite","1"),
                (_PCTX,"getHorizontalDirection","HorizontalOpposite","1"),
                (_PPLAYER,"getDirection","HorizontalOpposite",None)]:
            if ends < 3: continue
            load, get, inv = body[ends-3:ends]
            if (load[:1] != ("LOAD",) or get != ("INVOKEVIRTUAL",cls,getter,f"()L{_PDIR};") or inv != _OPPOSITE):
                continue
            if root is not None:
                if load != ("LOAD",root) or not desc.startswith(f"(L{_PCTX};)") or ("STORE",root) in body: continue
            else:
                store = ("STORE",load[1])
                i = unique((i for i,x in enumerate(body[:ends-3]) if x == store), "ambiguous placing player")
                prohibit_jump_into(body, i-2, i)
                if (body[i-2:i] != [("LOAD","1"),("INVOKEVIRTUAL",_PUSE,"getPlayer",f"()L{_PPLAYER};")]
                        or desc != f"(L{_PUSE};)Lnet/minecraft/world/InteractionResult;"): continue
            return kind
        raise ValueError("unsupported direction producer")
    if "through" not in rule:
        if desc != f"(L{_PCTX};)L{STATE};" or any(x[0].startswith(("IF","GOTO")) or
                x[0] in ("TABLESWITCH","LOOKUPSWITCH","ATHROW") for x in ops):
            raise ValueError("conditional or unrecognized direct placement")
        if ops[-1]!=("ARETURN",) or sum(t==("ARETURN",) for t in ops)!=1:
            raise ValueError("ambiguous placement state result")
        i = prop(ops)+1
        # A discarded setter followed by a different return is not a placement.
        # Permit only fluent casts and other typed properties chained off the result.
        def returning_state(sink):
            tail=ops[sink+1:]
            while tail[:1]==[("CHECKCAST",STATE)]:
                tail=tail[1:]
                if tail==[("ARETURN",)]: return
                if (not tail or len(tail[0])!=4 or tail[0][0]!="GETSTATIC"
                        or not tail[0][3].startswith("L"+_PPROP) or not tail[0][3].endswith("Property;")): break
                tail=tail[1:]
                if not tail or tail[0][0] not in ("LOAD","GETSTATIC","INT"):break
                tail=tail[1:]
                # Each helper consumes exactly the previously loaded value, not the state.
                unary=r"\((?:L[^;]+;|[ZBSCIJFD])\)(?:L[^;]+;|[ZBSCIJFD])"
                while tail and len(tail[0])==4 and tail[0][0]=="INVOKESTATIC" and re.fullmatch(unary,tail[0][3]):
                    tail=tail[1:]
                if tail[:1]!=[_PSET]:break
                tail=tail[1:]
            raise ValueError("placement does not return its selected state write")
        adapt = rule.get("vertical")
        if adapt is not None:
            if not isinstance(adapt,str) or not adapt: raise ValueError("invalid vertical adapter")
            out = f"L{adapt};"
            conv = (adapt, "fromDirection", f"(L{_PDIR};){out}")
            axis = _PDIR+"$Axis"
            enum_field = lambda n: ("GETSTATIC",adapt,n,out)
            expected = [("STATIC",),("LOAD","0"),("INVOKEVIRTUAL",_PDIR,"getAxis",f"()L{axis};"),
                        ("INVOKEVIRTUAL",axis,"isHorizontal","()Z"),("IFEQ","6"),enum_field("NO"),("ARETURN",),
                        ("LOAD","0"),("GETSTATIC",_PDIR,"UP",f"L{_PDIR};"),("IF_ACMPNE","11"),enum_field("UP"),
                        ("ARETURN",),enum_field("DOWN"),("ARETURN",)]
            if methods.get(conv) != expected or ops[i+1:i+3]!=[("INVOKESTATIC",*conv), _PSET]:
                raise ValueError("unrecognized vertical enum projection")
            returning_state(i+2)
            ops = ops[:i+1] + ops[i+2:]
        if ops[i+3:i+4] == [_PSET]:
            returning_state(i+3)
            return producer(ops, i+3)
        if i+1 < len(ops) and ops[i][:1] == ("LOAD",) and ops[i+1] == _PSET:
            if adapt is None: returning_state(i+1)
            k=unique((k for k,x in enumerate(ops) if x==("STORE",ops[i][1])), "ambiguous direction local")
            if k>=i: raise ValueError("direction not initialized at property")
            return producer(ops,k)
        raise ValueError("unsupported placement write")
    # An item placement may pass the computed face to the real block commit.
    helper = tuple(rule["through"])
    inner = methods.get(helper, [])
    if (len(helper)!=3 or helper[0]!=owner or helper[2]!=f"(L{_PPLAYER};L{_PDIR};L{_PCTX};)Lnet/minecraft/world/InteractionResult;"
            or inner[:1]!=[("INSTANCE",)] or ("STORE","2") in inner):
        raise ValueError("unsupported delegated placement direction")
    i=prop(inner)
    if inner[i+1:i+3] != [("LOAD","2"), _PSET]:
        raise ValueError("delegated field does not use the direction argument")
    call=unique((i for i,x in enumerate(ops) if x==("INVOKEVIRTUAL",*helper)), "ambiguous placement call")
    if call<4 or ops[call-4]!=("LOAD","0") or any(x[:1]!=("LOAD",) for x in ops[call-3:call]):
        raise ValueError("delegated placement has an opaque receiver or arguments")
    local=ops[call-2][1]
    k=unique((k for k,x in enumerate(ops) if x==("STORE",local)), "ambiguous delegated facing")
    if k>=call: raise ValueError("uninitialized delegated facing")
    prohibit_jump_into(ops, k-3, call)
    prohibit_jump_into(inner, i, i+2)
    return producer(ops,k)

def enum_switch_assignments(methods, owner):
    """Read javac switch maps only when *every* guarded write and its missing-field catch match."""
    ops=methods.get((owner,"<enum-switch-init>","()V"),[])
    guards=methods.get((owner,"<enum-switch-guards>","()V"),[])
    if not ops or ops[0]!=("STATIC",) or ops[-1]!=("RETURN",): raise ValueError("unreviewed enum initializer")
    ops=ops[1:]; tables={}; used=[]; i=0; current=None
    while i < len(ops)-1:
        op=ops[i]
        if op[0]=="INVOKESTATIC":
            _,cls,name,desc=op
            dest=ops[i+3] if i+3<len(ops) else ()
            if (name!="values" or desc!=f"()[L{cls};" or ops[i+1:i+3]!=[("ARRAYLENGTH",),("INT_ARRAY",)]
                    or len(dest)!=4 or dest[0:2]!=("PUTSTATIC",owner) or dest[3]!="[I" or dest[2] in tables):
                raise ValueError("unrecognized enum table allocation")
            current=(dest[2],cls); tables[dest[2]]={};i+=4;continue
        if not current or i+7>=len(ops): raise ValueError("unrecognized enum table write")
        field,cls=current; named=ops[i+1];value=ops[i+3]
        if (op!=("GETSTATIC",owner,field,"[I") or len(named)!=4 or named[:2]!=("GETSTATIC",cls)
                or named[3]!=f"L{cls};" or ops[i+2]!=("INVOKEVIRTUAL",cls,"ordinal","()I")
                or value[:1]!=("INT",) or ops[i+4]!=("IASTORE",) or ops[i+5]!=("GOTO",str(i+7))
                or ops[i+6][:1]!=("STORE",) or value[1] in tables[field] or named[2] in tables[field].values()):
            raise ValueError("unrecognized enum table assignment")
        tables[field][value[1]]=named[2];used.append(("MISSING",str(i),str(i+5),str(i+6)));i+=7
    if used!=guards: raise ValueError("enum assignments have unexpected exception handlers")
    return tables


def placement_oriented(methods, method, ops, enum):
    """Read original pitch branches, enum mappings and the actual Wrench cycle."""
    ep=f"L{enum};"; ds=f"L{_PDIR};"; target=f"({ds}){ep}"
    def bad(): raise ValueError("unrecognized twelve-way orientation dispatch")
    if method[2]!=f"({ds}{ds}F){ep}" or len(ops)!=20 or ops[2][:1]!=("FLOAT",) or ops[9][:1]!=("FLOAT",):bad()
    up,down=ops[2],ops[9]
    if any(len(ops[k])!=4 for k in (6,14,18)):bad()
    names=[ops[k][-2] for k in (6,14,18)]
    if len(set(names))!=3 or not (-90 <= float(down[1]) < 0 < float(up[1]) <= 90):bad()
    virtual=lambda n:("INVOKESTATIC",enum,n,target)
    if ops!=[("INSTANCE",),("LOAD","3"),up,("FCMPL",),("IFLE","7"),("LOAD","2"),virtual(names[0]),("ARETURN",),
             ("LOAD","3"),down,("FCMPG",),("IFGE","15"),("LOAD","2"),_OPPOSITE,virtual(names[1]),("ARETURN",),
             ("LOAD","2"),_OPPOSITE,virtual(names[2]),("ARETURN",)]:bad()
    # The synthetic table maps actual vanilla named directions, not enum ordinals guessed from one branch.
    cases={}
    for name,prefix in zip(names,("UP_","DOWN_","")):
        arm=methods.get((enum,name,target),[])[1:]
        if (len(arm)<10 or arm[0][:1]!=("GETSTATIC",) or arm[0][3]!="[I" or arm[1:4]!=[
                ("LOAD","0"),("INVOKEVIRTUAL",_PDIR,"ordinal","()I"),("IALOAD",)]
                or arm[4][:1]!=("TABLESWITCH",) or arm[-1]!=("ARETURN",)):bad()
        _,owner,table,_=arm[0]
        if owner not in cases: cases[owner]=enum_switch_assignments(methods,owner)
        lookup=cases[owner].get(table,{})
        checks=set()
        for key,index in zip(arm[4][2::2],arm[4][3::2]):
            side=lookup.get(key);j=int(index)
            if not side or j+1>=len(arm) or arm[j]!=("GETSTATIC",enum,prefix+side,ep) or arm[j+1]!=("GOTO",str(len(arm)-1)):bad()
            checks.add(side)
        if checks!={"NORTH","EAST","SOUTH","WEST"}:bad()
    init=methods.get((enum,"<clinit>","()V"),[]); order={}
    for i,op in enumerate(init):
        if op[:2]!=("PUTSTATIC",enum) or op[3]!=ep:continue
        name=op[2]; start=next((j for j in range(i-1,-1,-1) if init[j]==("NEW",enum)),None)
        if start is None or init[start+1:start+3]!=[("DUP",),("STRING",name)] or init[start+3][:1]!=("INT",):bad()
        ctor_desc=f"(Ljava/lang/String;ILorg/joml/Vector3f;{ds})V"
        if (i-start!=12 or init[start+4:start+6]!=[("NEW","org/joml/Vector3f"),("DUP",)]
                or any(x[:1]!=("FLOAT",) for x in init[start+6:start+9])
                or init[start+9:i]!=[("INVOKESPECIAL","org/joml/Vector3f","<init>","(FFF)V"),
                    ("GETSTATIC",_PDIR,name.split("_")[0],ds),("INVOKESPECIAL",enum,"<init>",ctor_desc)]):bad()
        ordinal=init[start+3][1]
        if ordinal in order or name in order.values():bad()
        order[ordinal]=name
    rotations=methods.get((enum,"rotate",f"(){ep}"),[])[1:]
    if (len(order)!=12 or len(rotations)<18 or rotations[:2]!=[("LOAD","0"),("INVOKEVIRTUAL",enum,"ordinal","()I")]
            or rotations[2][0]!="TABLESWITCH" or rotations[-1]!=("ARETURN",)):bad()
    cycle=[]
    for k,addr in zip(rotations[2][2::2],rotations[2][3::2]):
        j=int(addr)
        if k not in order or j+1>=len(rotations) or rotations[j][:2]!=("GETSTATIC",enum) or rotations[j][3]!=ep:bad()
        dest=rotations[j][2]
        if dest not in order.values() or rotations[j+1] not in (("GOTO",str(len(rotations)-1)),("ARETURN",)):bad()
        cycle.append((order[k].lower(),dest.lower()))
    links=dict(cycle)
    if len(cycle)!=12 or set(links)!={n.lower() for n in order.values()} or set(links)!=set(links.values()):bad()
    visited=set(); node=cycle[0][0]
    while node not in visited:
        visited.add(node); node=links[node]
    if len(visited)!=12:bad()
    field=("GETFIELD",enum,"name","Ljava/lang/String;")
    if methods.get((enum,"getSerializedName","()Ljava/lang/String;"))!=[("INSTANCE",),("LOAD","0"),field,("ARETURN",)]:bad()
    # All ordinal names used above derive from the serialized case-independent Java enum name.
    constructor=init[next(i for i,x in enumerate(init) if x[:3]==("INVOKESPECIAL",enum,"<init>"))]
    ctor=methods.get((enum,"<init>",constructor[3]),[])
    write=("PUTFIELD",enum,"name",field[3])
    if ctor.count(write)!=1:bad()
    j=ctor.index(write)
    if ctor[j-5:j]!=[("LOAD","0"),("LOAD","0"),("INVOKEVIRTUAL",enum,"name","()Ljava/lang/String;"),
                      ("GETSTATIC","java/util/Locale","ROOT","Ljava/util/Locale;"),
                      ("INVOKEVIRTUAL","java/lang/String","toLowerCase","(Ljava/util/Locale;)Ljava/lang/String;")]:bad()
    return (down[1],up[1]),cycle

BLOCK_SHAPES = "src/release_block_shapes.rs"
_SHAPE_VOXEL = "Lnet/minecraft/world/phys/shapes/VoxelShape;"
_SHAPE_BOX_CALL = "(DDDDDD)" + _SHAPE_VOXEL
_SHAPE_GETTER = (
    "(Lnet/minecraft/world/level/block/state/BlockState;"
    "Lnet/minecraft/world/level/BlockGetter;"
    "Lnet/minecraft/core/BlockPos;"
    "Lnet/minecraft/world/phys/shapes/CollisionContext;)" + _SHAPE_VOXEL
)
_SHAPE_BOX_NAMES = {"box", "m_49796_"}
_SHAPE_GETTER_NAMES = {"getShape", "m_5940_"}


def _shape_method_digest(code, expected):
    return hashlib.sha256(json.dumps(code, separators=(",", ":")).encode()).hexdigest() == expected


def _shape_block_lineage(index, methods, owner, unshadowed_method=None):
    """A local class really inherits the selected vanilla Block method."""
    seen = set()
    # The existing reviewed vanilla Block/DirectionalBlock profile may
    # terminate the consumer ancestry. Literal factory inheritance is
    # narrower: it must reach the actual vanilla Block declaration.
    terminals = _DEFAULT_EMPTY_BUILDERS if unshadowed_method is None else {BLOCK}
    for _ in range(12):
        if owner in terminals:
            if any(("class", terminal + ".class") in index.hashes or terminal in index.versioned
                   for terminal in {BLOCK, owner}):
                raise ValueError("release shadows vanilla shape owner")
            return
        if owner in seen:
            break
        seen.add(owner)
        index.require({owner})
        if unshadowed_method and (owner, unshadowed_method, _SHAPE_BOX_CALL) in methods:
            raise ValueError("local class shadows vanilla shape factory")
        rows = list(owner_method_items(methods, owner, "<type>"))
        if len(rows) != 1:
            break
        owner = rows[0][0][2]
    raise ValueError("unproved shape Block ancestry")


def _shape_box_factory(index, methods, field_owner, call):
    """Only a vanilla box or a same-class complete literal-operand passthrough."""
    if call[0] != "INVOKESTATIC" or call[-1] != _SHAPE_BOX_CALL:
        raise ValueError("unproved static shape factory")
    owner, method = call[1:3]
    if method in _SHAPE_BOX_NAMES:
        _shape_block_lineage(index, methods, owner, method)
        return call[1:]
    if owner != field_owner:
        raise ValueError("unproved external shape helper")
    body = methods.get((owner, method, _SHAPE_BOX_CALL), [])
    expected = [("STATIC",), *(("LOAD", str(i)) for i in range(0, 12, 2))]
    if (len(body) != len(expected) + 2 or body[:len(expected)] != expected
            or body[-1] != ("ARETURN",) or len(body[-2]) != 4
            or body[-2][0] != "INVOKESTATIC" or body[-2][2] not in _SHAPE_BOX_NAMES
            or body[-2][3] != _SHAPE_BOX_CALL):
        raise ValueError("shape helper does not forward all original operands")
    _shape_block_lineage(index, methods, body[-2][1], body[-2][2])
    return body[-2][1:]


def _shape_literal(index, methods, rule):
    owner, field = rule["field"]
    index.require({owner})
    named = [op for op in methods.get((owner, "<fields>", "-"), ())
             if len(op) == 3 and op[1] == field]
    if named != [("STATIC", field, _SHAPE_VOXEL)]:
        raise ValueError("shape is not a unique static final field")
    store = ("PUTSTATIC", owner, field, _SHAPE_VOXEL)
    code = methods.get((owner, "<clinit>", "()V"), [])
    if not _shape_method_digest(code, rule["initializer"]):
        raise ValueError("review changed static shape initializer")
    body, edges, predecessors = _default_cfg(code, "STATIC")
    if (body.count(store) != 1 or sum(ops.count(store) for _, ops in owner_method_items(methods, owner)) != 1):
        raise ValueError("shape initializer is absent or repeated")
    end = body.index(store)
    start = end - 7
    if (start < 0 or body[end - 1] != ("INVOKESTATIC", *rule["factory"], _SHAPE_BOX_CALL)
            or not _default_unconditional(body, edges, predecessors, start, end)):
        raise ValueError("unproved static block shape initializer")
    operands = body[start:end - 1]
    if len(operands) != 6 or any(len(op) != 2 or op[0] != "DOUBLE" for op in operands):
        raise ValueError("computed or nonliteral box coordinate")
    values = [float(op[1]) for op in operands]
    if (not all(math.isfinite(value) and 0 <= value <= 16 for value in values)
            or any(low >= high for low, high in zip(values[:3], values[3:]))
            or any(low / 16 >= high / 16 for low, high in zip(values[:3], values[3:]))):
        raise ValueError("invalid bounded block shape")
    if rule["encoding"] == "pixels" and not all(value.is_integer() for value in values):
        raise ValueError("fractional box cannot become an integral ShapeBox")
    final_factory = _shape_box_factory(index, methods, owner, body[end - 1])

    consumer_owner, name, digest = rule["consumer"]
    _shape_block_lineage(index, methods, consumer_owner)
    selected = methods.get((consumer_owner, name, _SHAPE_GETTER), [])
    if (not _shape_method_digest(selected, digest) or selected[:1] != [("INSTANCE",)]
            or not 2 <= len(selected) <= 4096 or any("?" in op for op in selected)):
        raise ValueError("review changed released shape consumer")
    consumer = selected[1:]
    route = _saved_control(consumer, value_returns=True, typed_switches=True)
    reachable = _saved_reachable(route, 0)
    if any(target <= pc for pc in reachable for target in route[pc]):
        raise ValueError("loop in released shape consumer")
    get = ("GETSTATIC", owner, field, _SHAPE_VOXEL)
    sites = [i for i, op in enumerate(consumer) if op == get]
    if not sites or any(site not in reachable for site in sites):
        raise ValueError("released shape consumer does not return the selected field")
    for site in sites:
        pc = site + 1
        while pc in reachable and consumer[pc][0] == "GOTO":
            pc, = route[pc]
        if pc not in reachable or consumer[pc] != ("ARETURN",):
            raise ValueError("released shape field is not returned unchanged")
    return dict(field=rule["field"], initializer=rule["initializer"], factory=rule["factory"],
                vanilla_factory=list(final_factory), consumer=rule["consumer"],
                coordinates=values, encoding=rule["encoding"])


def block_shapes_module(jar, policy, expected):
    """Read fixed pixel boxes only, not a shape selector or collision algorithm."""
    from port_factory_receivers import ClassIndex, OWNER

    if (not isinstance(policy, dict) or policy.keys() != {"bindings"}
            or not isinstance(policy["bindings"], dict) or not 1 <= len(policy["bindings"]) <= 48):
        raise ValueError("invalid fixed block shape bindings")
    for key, rule in policy["bindings"].items():
        if (not isinstance(key, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,39}", key)
                or not isinstance(rule, dict)
                or rule.keys() != {"field", "initializer", "factory", "consumer", "encoding"}
                or not isinstance(rule["field"], list) or len(rule["field"]) != 2
                or not isinstance(rule["factory"], list) or len(rule["factory"]) != 2
                or not isinstance(rule["consumer"], list) or len(rule["consumer"]) != 3
                or not all(isinstance(part, str) for part in (*rule["field"], *rule["factory"],
                                                              *rule["consumer"], rule["initializer"]))
                or not all(OWNER.fullmatch(part) for part in (rule["field"][0], rule["factory"][0], rule["consumer"][0]))
                or not re.fullmatch(_JAVA_NAME, rule["field"][1])
                or not re.fullmatch(_JAVA_NAME, rule["factory"][1])
                or rule["consumer"][1] not in _SHAPE_GETTER_NAMES
                or not all(re.fullmatch(r"[0-9a-f]{64}", part) for part in (rule["initializer"], rule["consumer"][2]))
                or not isinstance(rule["encoding"], str) or rule["encoding"] not in {"pixels", "collision"}):
            raise ValueError("invalid fixed block shape binding")
    release = Release.members(jar)
    if release.sha256 != expected:
        raise ValueError("changed block shape release")
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--typed-tables": "<type>"},
                           max_classes=64, max_member=MAX_MEMBER)
        methods = index.tables["--typed-tables"]
        selected = {name: _shape_literal(index, methods, rule)
                    for name, rule in sorted(policy["bindings"].items())}
    kinds = {"ShapeBox" if row["encoding"] == "pixels" else "CollisionBox" for row in selected.values()}
    joined = ", ".join(sorted(kinds))
    imports = joined if len(kinds) == 1 else "{" + joined + "}"
    lines = ["// Generated from released literal block boxes by scripts/port_blocks.py.",
             "use moddedmc_api::content::" + imports + ";", ""]
    for key, row in selected.items():
        pixels = row["encoding"] == "pixels"
        kind = "ShapeBox" if pixels else "CollisionBox"
        values = [str(int(value)) if pixels else repr(value / 16.0) for value in row["coordinates"]]
        lines.extend([f"pub(crate) const {key.upper()}: {kind} = {kind} {{",
                      "    min: [" + ", ".join(values[:3]) + "],",
                      "    max: [" + ", ".join(values[3:]) + "],", "};"])
    return ("\n".join(lines) + "\n").encode(), selected


def placement_main():
    import argparse
    import sys
    from port_jar import safe_path
    parser=argparse.ArgumentParser(description="Generate released placement, analogue, saved-field or simple terrain outputs")
    parser.add_argument("jar", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--placement", type=Path)
    mode.add_argument("--comparator", type=Path)
    mode.add_argument("--full-outline-materials", type=Path, help="emit exact item-backed default outline donors")
    mode.add_argument("--saved-fields", type=Path, help="emit an exact reviewed existing saved-field profile set")
    parser.add_argument("--source-sha256", metavar="SHA256", help="required primary release pin for --saved-fields")
    mode.add_argument("--simple-terrain", metavar="SHA256", help="emit a tag from exact registered plain constructors")
    parser.add_argument("--entityless-rust", action="store_true",
                        help="emit explicit native entityless registration IDs instead of a terrain tag")
    parser.add_argument("--registrate-provider", nargs=2, metavar=("JAR", "SHA256"),
                        help="review a pinned Create JAR beside a terrain add-on")
    parser.add_argument("--check", type=Path, help="compare existing generated output instead of printing it")
    args=parser.parse_args()
    try:
        if args.saved_fields and (not args.source_sha256 or not re.fullmatch("[a-f0-9]{64}", args.source_sha256)):
            raise ValueError("saved-field generation requires an exact primary release SHA-256")
        if not args.saved_fields and args.source_sha256 is not None:
            raise ValueError("--source-sha256 requires --saved-fields")
        if args.entityless_rust and not args.simple_terrain:
            raise ValueError("entityless Rust output requires --simple-terrain")
        if args.registrate_provider and (not args.simple_terrain
                                        or not re.fullmatch("[0-9a-f]{64}", args.registrate_provider[1])):
            raise ValueError("expected an exact sibling Create release pin for terrain")
        if args.simple_terrain:
            if not re.fullmatch("[0-9a-f]{64}", args.simple_terrain):
                raise ValueError("expected an exact simple terrain release pin")
            ids = simple_terrain_ids(args.jar, args.simple_terrain, args.registrate_provider)
            body = simple_terrain_output(ids, args.simple_terrain, entityless_rust=args.entityless_rust)
        else:
            path = args.placement or args.comparator or args.full_outline_materials or args.saved_fields
            policy, _ = decode(safe_path(path).read_bytes(), path)
            if args.saved_fields:
                fields = select_saved_fields(args.jar, policy, expected=args.source_sha256)
                body = saved_module(fields, policy)
            elif args.full_outline_materials:
                body = full_outline_materials(args.jar, policy)
            elif args.comparator:
                if not isinstance(policy, dict) or not re.fullmatch("[0-9a-f]{64}", str(policy.get("source_sha256"))):
                    raise ValueError("expected an exact comparator gameplay release pin")
                body = comparator_module(args.jar, {k: v for k, v in policy.items() if k != "source_sha256"},
                                         policy["source_sha256"])
            else:
                if not isinstance(policy,dict) or set(policy)!={"source_sha256","bindings"}:raise ValueError("invalid placement policy")
                body=placement_module(args.jar,policy["bindings"],policy["source_sha256"])
        if args.check:
            target = safe_path(args.check)
            matches = target.read_bytes() == body if args.saved_fields else target.read_text(encoding="utf8") == body.decode()
            if not matches:
                raise ValueError("native output differs from release")
        else:
            sys.stdout.buffer.write(body)
    except (OSError,ValueError,KeyError,zipfile.BadZipFile) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    placement_main()
