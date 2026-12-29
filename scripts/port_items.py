"""Read Forge and NeoForge item declarations without running the release."""

import re
import struct
from collections import Counter

import port_registrate
import port_wrappers
from port_classfile import (
    GroupedRegistrationFrames, MethodRows, builder_call, class_members, constructor, dense_array_rows,
    initializers, method_descriptor, read_classes,
)
from port_food import BUILDER, FOOD, food, foods, named_remainder
from port_item_profiles import CONSUMABLE
from port_jar import AMBIGUOUS, identifier, lang

FORGE = "net/minecraftforge/registries/DeferredRegister"
NEO = port_wrappers.NEO
REGISTERS = {FORGE, NEO, NEO + "$Items"}
ITEM = "net/minecraft/world/item/Item"
BOWL = "net/minecraft/world/item/BowlFoodItem"
PROPS = ITEM + "$Properties"
RARITY = "net/minecraft/world/item/Rarity"
MAX_REGISTRATION_BYTES = 64 << 20
# Include group boundaries and the final zero-length terminator. A complete
# single allowed release always fits; avoid one unbounded mixed-pack frame.
MAX_METHOD_BATCH_BYTES = MAX_REGISTRATION_BYTES + 4
MARKERS = (b"/registries/DeferredRegister", b"/world/food/FoodProperties", b"/CreateRegistrate",
           port_wrappers.PUZZLES.encode(), f"(Ljava/lang/String;)L{port_wrappers.LOCATION};".encode())


class Registrations:
    """A bounded visitor for Release. Only pass selected class bytes to the JDK."""

    markers = MARKERS

    def __init__(self):
        self.classes = bytearray()
        self.labels = {}
        self.lang_bytes = 0
        self.models = set()

    def wants_release_member(self, kind, name):
        """Warm Release visits need classes, item models and language keys only."""
        if kind == "class":
            return not name.startswith("META-INF/")
        return kind in {"assets", "mixin"} and (
            re.fullmatch(r"assets/([a-z0-9_.-]+)/lang/en_us\.json", name) is not None
            or re.fullmatch(r"assets/([a-z0-9_.-]+)/models/item/(.+)\.json", name) is not None
        )

    def __call__(self, kind, name, raw):
        if kind == "class":
            if not name.startswith("META-INF/") and any(marker in raw for marker in self.markers):
                if len(self.classes) + 4 + len(raw) > MAX_REGISTRATION_BYTES:
                    raise ValueError("registration classes exceed 64 MiB")
                self.classes.extend(struct.pack(">I", len(raw)))
                self.classes.extend(raw)
        elif match := re.fullmatch(r"assets/([a-z0-9_.-]+)/lang/en_us\.json", name):
            self.labels[match[1]] = lang(raw, name)
            self.lang_bytes += len(raw)
        elif match := re.fullmatch(r"assets/([a-z0-9_.-]+)/models/item/(.+)\.json", name):
            self.models.add(f"{match[1]}:{match[2]}")

    def methods(self):
        return next(method_groups([self]))


def nested_methods(jar, member, owner, *, expected=None, outer=None, outer_sha256=None):
    """Read one named class of a verified embedded release library."""
    return nested_methods_many(jar, member, [owner], expected=expected, outer=outer,
                               outer_sha256=outer_sha256)


def nested_methods_many(jar, member, owners, *, expected=None, outer=None, outer_sha256=None):
    """Read a real pinned nested library once and normalize its selected classes as one batch."""
    import hashlib
    import io
    import zipfile

    from port_factory_receivers import MANIFEST_PATH, MAX_MANIFEST, OWNER, versioned_owners
    from port_jar import MAX_ENTRIES, MAX_MEMBER, _release_stamp

    if (not isinstance(member, str) or not re.fullmatch(r"META-INF/jarjar/[\w+.-]+\.jar", member)
            or not isinstance(owners, (list, tuple)) or not 1 <= len(owners) <= 64
            or any(not isinstance(owner, str) or not OWNER.fullmatch(owner) for owner in owners)
            or len(set(owners)) != len(owners)):
        raise ValueError("invalid nested library member or class selection")
    if expected is not None and (not isinstance(expected, str) or not re.fullmatch("[0-9a-f]{64}", expected)):
        raise ValueError("invalid nested library digest")
    if outer is not None:
        if outer_sha256 is not None and outer_sha256 != outer.sha256:
            raise ValueError("conflicting outer nested library release pins")
        outer_sha256 = outer.sha256
    if outer_sha256 is not None and (not isinstance(outer_sha256, str)
                                     or not re.fullmatch("[0-9a-f]{64}", outer_sha256)):
        raise ValueError("invalid outer nested library release pin")

    def entries(archive):
        rows = archive.infolist()
        if len(rows) > MAX_ENTRIES:
            raise ValueError("oversized nested library index")
        selected = {}
        for row in rows:
            if row.is_dir():
                continue
            name = row.orig_filename
            if len(name) > 1024 or "\x00" in name or "\\" in name or name in selected:
                raise ValueError("invalid or duplicate nested library entry")
            selected[name] = row
        return selected

    def read(archive, names, path):
        item = names.get(path)
        if item is None or item.file_size > MAX_MEMBER:
            raise ValueError("missing, ambiguous or oversized nested library member")
        return archive.read(item)

    def versioned(archive, names):
        # No versioned member means no reason to read even its manifest.
        if not any(name.startswith("META-INF/versions/") and name.endswith(".class") for name in names):
            return set()
        # versioned_owners needs only real class-entry names and a verified
        # manifest digest. No unrelated class/model/audio payload is read here.
        hashes = {("class", name): "" for name in names if name.endswith(".class")}
        for name, info in names.items():
            if name.upper() == MANIFEST_PATH:
                hashes["other", name] = (hashlib.sha256(archive.read(info)).hexdigest()
                                          if info.file_size <= MAX_MANIFEST else "")
        return versioned_owners(archive, hashes)

    with open(jar, "rb") as source:
        stamp = _release_stamp(source)
        digest = hashlib.file_digest(source, "sha256").hexdigest()
        if (outer_sha256 is not None and digest != outer_sha256) or _release_stamp(source) != stamp:
            raise ValueError("outer nested library release changed")
        source.seek(0)
        with zipfile.ZipFile(source) as archive:
            names = entries(archive)
            shadowed = versioned_owners(archive, outer.hashes) if outer is not None else versioned(archive, names)
            if any(owner + ".class" in names or owner in shadowed for owner in owners):
                raise ValueError("nested class shadowed in outer release")
            raw = read(archive, names, member)
        if _release_stamp(source) != stamp:
            raise ValueError("outer nested library changed during analysis")
    nested_digest = hashlib.sha256(raw).hexdigest()
    if ((expected is not None and nested_digest != expected)
            or (outer is not None and outer.hashes.get(("nested", member)) != nested_digest)):
        raise ValueError("nested library changed; review its contract")

    with zipfile.ZipFile(io.BytesIO(raw)) as archive:
        names = entries(archive)
        if set(owners) & versioned(archive, names):
            raise ValueError("version-specific nested library class selection")
        reader = Registrations()
        reader.markers = (b"",)
        for owner in owners:
            path = owner + ".class"
            reader("class", path, read(archive, names, path))
    methods = next(method_groups([reader], "--tables"))
    if (any(key[0] not in owners for key in methods)
            or any(not any(key[:2] == (owner, "<type>") for key in methods) for owner in owners)):
        raise ValueError("nested class name differs from its release member")
    return methods


def method_groups(registries, *options):
    """Bound mixed-pack JDK input without splitting a release's method namespace."""
    batch, size = [], 4  # final zero-length frame
    for registry in registries:
        weight = len(registry.classes)
        if weight + 4 > MAX_METHOD_BATCH_BYTES:
            raise ValueError("registration classes exceed method reader input limit")
        needed = weight + (4 if batch else 0)
        if batch and size + needed > MAX_METHOD_BATCH_BYTES:
            yield from _method_batch(batch, *options)
            batch, size = [], 4
            needed = weight
        batch.append(registry)
        size += needed
    if batch:
        yield from _method_batch(batch, *options)


def _method_batch(registries, *options):
    if not any(reg.classes for reg in registries):
        for _ in registries:
            yield MethodRows()
        return
    frames = GroupedRegistrationFrames(reg.classes for reg in registries)
    try:
        lines = read_classes("ReadRegistrations", frames, *options)
    except ValueError as error:
        # A bounded input batch can still exceed the reader's normalized
        # output cap even when each release fits alone.
        if len(registries) == 1 or "Oversized registration index" not in str(error):
            raise
        middle = len(registries) // 2
        yield from _method_batch(registries[:middle], *options)
        yield from _method_batch(registries[middle:], *options)
        return
    # The existing JDK protocol emits exactly one separator per intervening
    # release, including empty groups. Never assign rows across a lost fence.
    if lines.count("=") != len(registries) - 1:
        raise ValueError("wrong number of registration reader release boundaries")
    tables, methods = [], MethodRows()
    for line in lines:
        if line == "=":
            tables.append(methods)
            methods = MethodRows()
            continue
        _method_row(methods, line)
    tables.append(methods)
    yield from tables


def _method_row(methods, line):
    owner, name, descriptor, *body = line.split("\t")
    key = (owner, name, descriptor)
    if key in methods:
        raise ValueError(f"duplicate method {key}")
    methods[key] = [tuple(op.split()) for op in body]


# Keep precisely the existing independent ClassIndex views. These options
# do not alter class selection, include private members, or emit source pins.
MULTI_CLASS_VIEWS = frozenset({"--tables", "--typed-tables", "--factory-services",
                               "--factory-receivers", "--settings-facades"})


def method_views(registries, modes):
    """One pinned class per group, one normalized parse, distinct view authorities."""
    modes = tuple(modes)
    if (not 2 <= len(modes) <= len(MULTI_CLASS_VIEWS) or len(set(modes)) != len(modes)
            or not set(modes) <= MULTI_CLASS_VIEWS):
        raise ValueError("invalid registration index views")
    batch, size = [], 4
    for registry in registries:
        weight = len(registry.classes)
        if (weight < 5 or weight + 4 > MAX_METHOD_BATCH_BYTES
                or struct.unpack_from(">I", registry.classes)[0] != weight - 4):
            raise ValueError("registration index view requires one bounded class frame")
        needed = weight + (4 if batch else 0)
        if batch and size + needed > MAX_METHOD_BATCH_BYTES:
            yield from _view_batch(batch, modes)
            batch, size = [], 4
            needed = weight
        batch.append(registry)
        size += needed
    if batch:
        yield from _view_batch(batch, modes)


def _view_batch(registries, modes):
    frames = GroupedRegistrationFrames(reg.classes for reg in registries)
    try:
        lines = read_classes("ReadRegistrations", frames, "--index-views", *modes)
    except ValueError as error:
        if "Oversized registration index" not in str(error):
            raise
        if len(registries) == 1:
            # The combined output cap is not a smaller per-class authority.
            # Each unchanged reader still enforces its own original output cap.
            yield tuple(next(method_groups(registries, mode)) for mode in modes)
        else:
            middle = len(registries) // 2
            yield from _view_batch(registries[:middle], modes)
            yield from _view_batch(registries[middle:], modes)
        return
    if lines.count("=") != len(registries) - 1:
        raise ValueError("wrong number of registration index class boundaries")
    result, views = [], []
    for line in lines:
        if line == "=":
            if len(views) != len(modes):
                raise ValueError("missing registration index view")
            result.append(tuple(views))
            views = []
        elif line.startswith("@view:"):
            if line != f"@view:{len(views)}" or len(views) == len(modes):
                raise ValueError("wrong registration index view boundary")
            views.append(MethodRows())
        elif not views:
            raise ValueError("method outside a registration index view")
        else:
            _method_row(views[-1], line)
    if len(views) != len(modes):
        raise ValueError("missing registration index view")
    result.append(tuple(views))
    yield from result


def registries(methods, kind):
    """Resolve a literal loader namespace only for a uniquely stored holder in the observed initializers."""
    result = {}
    static = list(initializers(methods))
    writes = Counter(op[1:] for code in static for op in code if op[0] == "PUTSTATIC")
    for code in static:
        for index, op in enumerate(code):
            if (index < 2 or op[0] != "PUTSTATIC" or writes[op[1:]] != 1
                    or code[index - 2][0] != "STRING"):
                continue
            call = code[index - 1]
            if call[0] != "INVOKESTATIC" or call[1] not in REGISTERS:
                continue
            if call[2] == f"create{kind.title()}s" and call[1] == NEO:
                pass
            elif call[2] == "create" and index >= 3 and code[index - 3][:3] in {
                ("GETSTATIC", "net/minecraft/core/registries/Registries", kind),
                ("GETSTATIC", "net/minecraftforge/registries/ForgeRegistries", kind + "S"),
                ("GETSTATIC", "net/neoforged/neoforge/registries/NeoForgeRegistries", kind + "S"),
            }:
                pass
            else:
                continue
            ns = code[index - 2][1]
            if ns != "minecraft" and re.fullmatch(r"[a-z0-9_.-]+", ns):
                result[op[1:]] = ns
    return result


def registration_helper(code):
    if (len(code) < 5 or code[1:3] != [("ALOAD_0",), ("ALOAD_1",)]
            or code[3][0] != "INVOKEVIRTUAL" or code[3][1] not in REGISTERS or code[3][2] != "register"):
        return False
    if code[4:] == [("ARETURN",)]:
        return True
    # Farmer's Delight also puts the returned holder into its creative tab collection.
    return port_wrappers.creative_set(code[4:])


def declarations(methods):
    registers = registries(methods, "ITEM")
    static = list(initializers(methods))
    yield from port_registrate.declarations(methods, static)
    yield from port_wrappers.puzzles_items(methods)
    yield from port_wrappers.tab_items(methods, registers)
    for ns, path, factory, _ in port_wrappers.locations(methods, registers):
        yield ns, path, factory, []
    for code in static:
        for i, op in enumerate(code):
            if i < 2:
                continue
            if op[0] == "INVOKESTATIC" and code[i - 1][0] == "SUPPLIER":
                wrapper = methods.get(op[1:], [])
                if not registration_helper(wrapper):
                    continue
                holder, key, factory = wrapper[0], code[i - 2], code[i - 1][1:]
            elif op[0] != "INVOKEVIRTUAL" or op[1] not in REGISTERS:
                continue
            elif op[2] == "register" and i >= 3 and code[i - 1][0] == "SUPPLIER":
                holder, key, factory = code[i - 3:i]
                factory = factory[1:]
            elif (op[1] == NEO + "$Items" and op[2] == "registerItem" and i >= 3
                  and op[3] == "(Ljava/lang/String;Ljava/util/function/Function;)Lnet/neoforged/neoforge/registries/DeferredItem;"
                  and code[i - 1][0] == "FACTORY"):
                holder, key, factory = code[i - 3:i]
                factory = factory[1:]
            elif op[2] == "registerSimpleItem" and op[3].startswith("(Ljava/lang/String;)"):
                holder, key = code[i - 2:i]
                factory = None
            else:
                continue
            if holder[0] != "GETSTATIC" or key[0] != "STRING":
                continue
            ns = registers.get(holder[1:])
            if ns and re.fullmatch(r"[a-z0-9_./-]+", key[1]):
                yield ns, key[1], factory, []



def direct_factory_type(methods, factory):
    """Return the allocated type of an unbranched constructor/reference, not its declared return type."""
    if not factory:
        return None
    owner, name, descriptor = factory
    parsed = method_descriptor(descriptor)
    if parsed is None:
        return None
    if name == "<init>":
        return owner if parsed[1] == "V" and methods.get(factory, [])[:1] == [("INSTANCE",)] else None
    code = methods.get(factory, [])
    if not 5 <= len(code) <= 64 or code[0] != ("STATIC",) or code[1][0] != "NEW":
        return None
    owner = code[1][1]
    if (code[2] != ("DUP",) or code[-1] != ("ARETURN",)
            or code[-2][:3] != ("INVOKESPECIAL", owner, "<init>")):
        return None
    # Track the number of argument values above the fresh receiver. Calls
    # construct only arguments; none can consume the allocated item.
    count = 0
    for op in code[3:-2]:
        kind = op[0]
        if kind in {"LOAD", "GETSTATIC", "STRING", "INT", "FLOAT", "ACONST_NULL"}:
            takes, produces = 0, 1
        elif kind == "DUP":
            takes, produces = 1, 2
        elif kind == "POP":
            takes, produces = 1, 0
        elif kind in {"GETFIELD", "CHECKCAST"}:
            takes, produces = 1, 1
        elif kind in {"LAMBDA", "INVOKESTATIC", "INVOKEVIRTUAL", "INVOKEINTERFACE"}:
            sig = op[2] if kind == "LAMBDA" else op[3]
            call = method_descriptor(sig)
            if call is None:
                return None
            fields, result = call
            # This is a value count, not the JVM local slot count.
            takes = len(fields) + int(kind in {"INVOKEVIRTUAL", "INVOKEINTERFACE"})
            produces = int(result != "V")
        else:
            return None
        if count < takes:
            return None
        count += produces - takes
    constructor = method_descriptor(code[-2][3])
    return owner if constructor is not None and constructor[1] == "V" and count == len(constructor[0]) else None


BOOLEAN_VALUE = "net/neoforged/neoforge/common/ModConfigSpec$BooleanValue"


def nesting_contract(methods, owner):
    """Recognize the concrete override, keeping startup-configured behavior distinct."""
    code = methods.get((owner, "canFitInsideContainerItems", "()Z"), [])
    if code == [("INSTANCE",), ("INT", "0"), ("IRETURN",)]:
        return False
    if (len(code) != 7 or code[0] != ("INSTANCE",)
            or code[1][0] != "GETSTATIC" or code[2][0] != "GETFIELD"
            or code[1][3] != f"L{code[2][1]};" or code[2][3] != f"L{BOOLEAN_VALUE};"
            or code[3:] != [("INVOKEVIRTUAL", BOOLEAN_VALUE, "get", "()Ljava/lang/Object;"),
                            ("CHECKCAST", "java/lang/Boolean"),
                            ("INVOKEVIRTUAL", "java/lang/Boolean", "booleanValue", "()Z"),
                            ("IRETURN",)]):
        return None
    field_owner, field, field_type = code[2][1:]
    writes = [body[i - 3:i] for (klass, name, _), body in methods.items()
              for i, op in enumerate(body)
              if klass == field_owner and name == "<init>" and i >= 3
              and op == ("PUTFIELD", field_owner, field, field_type)]
    if len(writes) == 1:
        name, initial, setter = writes[0]
        if (name[0] == "STRING" and initial in {("INT", "0"), ("INT", "1")}
                and setter == ("INVOKEVIRTUAL", "net/neoforged/neoforge/common/ModConfigSpec$Builder",
                               "define", f"(Ljava/lang/String;Z)L{BOOLEAN_VALUE};")):
            return name[1], bool(int(initial[1]))
    return None


def compact_registrations(methods):
    """Share declaration matching with the compact reader, without sacrificing typed factory bodies."""
    def compact(op):
        if op[0] == "LAMBDA":
            if op[1] == "apply":
                return ("FACTORY", *op[4:])
            if op[1:3] == ("get", "()Ljava/util/function/Supplier;"):
                return ("SUPPLIER", *op[4:])
        if op[0] == "CHECKCAST":
            return ("CHECKCAST",)
        if op[0] == "LOAD" and int(op[1]) <= 3:
            return (f"ALOAD_{op[1]}",)
        return op
    return {key: [compact(op) for op in body[1:]] for key, body in methods.items()}

def property_chain(code, methods, values, *, holders=None, food_fields=None):
    # Follow only a leading chain of no-argument property factories. The
    # resulting body still has to construct a fresh builder at its start.
    for _ in range(4):
        if not code or code[0][0] != "INVOKESTATIC" or code[0][3] != f"()L{PROPS};":
            break
        body = methods.get(code[0][1:], [])
        if body[-1:] != [("ARETURN",)]:
            raise ValueError("custom item properties")
        code = body[:-1] + code[1:]
    if code and code[-1][0] == "INVOKESTATIC":
        method = code[-1][1:]
        body = methods.get(method, [])
        if (body[-1:] == [("ARETURN",)] and body[:3] == constructor(PROPS)
                and len(code) == 2 and method[2] == f"(L{FOOD};)L{PROPS};" and body[3] == ("ALOAD_0",)):
            code = [*body[:3], code[0], *body[4:-1]]
    if code[:3] != constructor(PROPS):
        raise ValueError("custom item properties")
    return property_updates(code[3:], methods, values, holders=holders, food_fields=food_fields)


def property_updates(code, methods, values, *, holders=None, food_fields=None):
    """Mutations on the exact properties object established by the caller."""
    components = {}
    meat = False
    remainder = None
    i = 0
    while i < len(code):
        op = code[i]
        if builder_call(op, PROPS, {"fireResistant", "m_41486_"}):
            components["minecraft:damage_resistant"] = {"types": "#minecraft:is_fire"}
        elif (i + 1 < len(code) and op[:2] == ("GETSTATIC", RARITY)
              and op[2] in {"COMMON", "UNCOMMON", "RARE", "EPIC"} and op[3] == f"L{RARITY};"
              and builder_call(code[i + 1], PROPS, {"rarity", "m_41497_"}, f"L{RARITY};")):
            components["minecraft:rarity"] = op[2].lower()
            i += 1
        elif i + 1 < len(code) and op[0] == "INT" and builder_call(
                code[i + 1], PROPS, {"stacksTo", "m_41487_"}, "I"):
            if not 1 <= int(op[1]) <= 99:
                raise ValueError("invalid stack limit")
            components["minecraft:max_stack_size"] = int(op[1])
            i += 1
        elif (i + 1 < len(code) and (target := named_remainder(op))
              and builder_call(code[i + 1], PROPS, {"craftRemainder", "m_41495_"}, f"L{ITEM};")):
            if remainder is not None:
                raise ValueError("repeated crafting remainder")
            remainder = target
            i += 1
        elif i + 1 < len(code) and op[0] == "GETSTATIC" and builder_call(
                code[i + 1], PROPS, {"food", "m_41489_"}, f"L{FOOD};"):
            value = values.get(op[1:])
            if not value:
                raise ValueError("unresolved food properties")
            if food_fields is not None:
                food_fields.append(op[1:])
            profile, meat = value
            components.pop("minecraft:use_remainder", None)
            components.update(profile)
            i += 1
        elif op in {("NEW", BUILDER), ("NEW", FOOD)}:
            end = next((j for j in range(i + 3, len(code))
                        if builder_call(code[j], PROPS, {"food", "m_41489_"}, f"L{FOOD};")), None)
            if end is None:
                raise ValueError("custom food properties")
            profile, meat = food(code[i:end], methods, holders)
            components.pop("minecraft:use_remainder", None)
            components.update(profile)
            i = end
        else:
            raise ValueError("custom property chain")
        i += 1
    return components, meat, remainder


def properties(code, methods, values, *, holders=None):
    """Read properties for callers that cannot register a crafting remainder."""
    components, meat, remainder = property_chain(code, methods, values, holders=holders)
    if remainder is not None:
        raise ValueError("review crafting remainder on custom factory")
    return components, meat


def item_components(factory, modifiers, methods, values, holders=None, *, drinks=None, food_fields=None):
    if modifiers is None:
        raise ValueError("custom item builder")
    if factory is None:
        return {}, False, None
    owner = ITEM
    drink = None
    if factory[1] == "<init>":
        if factory != (ITEM, "<init>", f"(L{PROPS};)V"):
            raise ValueError("custom factory " + factory[0])
        chain = constructor(PROPS)
        for modifier in modifiers:
            body = methods.get(modifier, [])
            if (modifier[2] != f"(L{PROPS};)L{PROPS};" or body[:1] != [("ALOAD_0",)]
                    or body[-1:] != [("ARETURN",)]):
                raise ValueError("custom item modifier")
            chain.extend(body[1:-1])
    else:
        code = methods.get(factory, [])
        if not code:
            result = factory[2].partition(")")[2]
            if result.startswith("L") and result.endswith(";") and result != f"L{ITEM};":
                raise ValueError("custom factory " + result[1:-1])
            raise ValueError("unresolved supplier")
        owner = code[0][1] if code[0][0] == "NEW" else code[0][0]
        drink = (drinks or {}).get(owner)
        if ((owner not in {ITEM, BOWL, CONSUMABLE} and drink is None)
                or code[:2] != [("NEW", owner), ("DUP",)]):
            raise ValueError("custom factory " + owner)
        flags = ""
        if (owner == CONSUMABLE or drink is not None) and len(code) >= 5 and code[-2][:3] == (
                "INVOKESPECIAL", owner, "<init>"):
            if code[-2][3] == f"(L{PROPS};ZZ)V":
                if code[-3] != ("INT", "0"):
                    raise ValueError("custom consumable tooltip")
                flags = "ZZ"
            elif code[-2][3] == f"(L{PROPS};Z)V":
                flags = "Z"
            if flags and code[-2 - len(flags)] not in {("INT", "0"), ("INT", "1")}:
                raise ValueError("custom consumable tooltip")
        if modifiers or code[-2:] != [("INVOKESPECIAL", owner, "<init>", f"(L{PROPS};{flags})V"), ("ARETURN",)]:
            raise ValueError("custom item constructor")
        if drink is not None and code[-2][3] not in drink.constructors:
            raise ValueError("unreviewed drink constructor")
        chain = code[2:-2 - len(flags)]
        if factory[2] == f"(L{PROPS};)L{ITEM};" and chain[:1] == [("ALOAD_0",)]:
            chain = constructor(PROPS) + chain[1:]
        elif factory[2] not in {f"()L{ITEM};", f"()L{owner};"}:
            raise ValueError("custom item factory arguments")
    components, meat, remainder = property_chain(chain, methods, values, holders=holders, food_fields=food_fields)
    if owner != ITEM and "minecraft:use_remainder" in components:
        raise ValueError("review food conversion on custom consumption factory")
    if owner == BOWL:
        if components.get("minecraft:max_stack_size") != 1 or "minecraft:food" not in components:
            raise ValueError("custom bowl food")
        components["minecraft:use_remainder"] = {"id": "minecraft:bowl", "count": 1}
    if owner == CONSUMABLE or drink is not None:
        if "minecraft:food" not in components:
            raise ValueError("non-food consumable")
        if remainder:
            # The reviewed parent returns the crafting container after consumption.
            components["minecraft:use_remainder"] = {"id": remainder, "count": 1}
        if drink is not None:
            # Keep the food record and its effects; the verified subclass only
            # replaces use duration and presentation.
            components["minecraft:consumable"] = dict(
                components["minecraft:consumable"], consume_seconds=drink.ticks / 20.0,
                animation="drink", has_consume_particles=False, sound="minecraft:entity.generic.drink")
    return components, meat, remainder


def literal_setters(methods, owner, name):
    """Read a reviewed (String, int) fluent setter on a freshly constructed item."""
    def operands(code):
        if len(code) != 2 or code[0][0] != "STRING" or code[1][0] != "INT":
            raise ValueError("review factory or nonliteral setter")
        return [code[0][1], int(code[1][1])]

    return fluent_setters(methods, owner, name, f"(Ljava/lang/String;I)L{owner};", operands)


def record_array(code, record, descriptor, width):
    """Split javac's inline varargs array into ordered, freshly constructed records."""
    if (len(code) < 2 or code[0][0] != "INT" or code[1] != ("ANEWARRAY", record)
            or not 1 <= int(code[0][1]) <= 64 or len(code) != 2 + int(code[0][1]) * (6 + width)):
        raise ValueError("review computed or empty record array")
    selected = dense_array_rows(code, 2, int(code[0][1]), 2 + width,
                                [("INVOKESPECIAL", record, "<init>", descriptor), ("AASTORE",)])
    if selected is None:
        raise ValueError("review record constructor or array index")
    rows, _ = selected
    for row in rows:
        if row[:2] != [("NEW", record), ("DUP",)]:
            raise ValueError("review record constructor or array index")
        yield row[2:]


def fluent_setters(methods, owner, name, descriptor, operands):
    """Read one reviewed call. The operand reader must consume its entire argument list."""
    call = ("INVOKEVIRTUAL", owner, name, descriptor)
    init = ("INVOKESPECIAL", owner, "<init>", f"(L{PROPS};)V")
    found, skipped, seen = {}, {}, set()
    for ns, path, factory, modifiers in declarations(methods):
        key = f"{ns}:{path}"
        code = methods.get(factory, ())
        matches = any(op[:3] == call[:3] for op in code)
        if key in seen and (key in found or matches):
            found.pop(key, None)
            skipped[key] = "ambiguous registration"
            continue
        seen.add(key)
        if not matches:
            continue
        if (modifiers != [] or factory[2] not in {f"()L{ITEM};", f"()L{owner};"}
                or code[:2] != [("NEW", owner), ("DUP",)] or init not in code
                or code[-2:] != [call, ("ARETURN",)]):
            skipped[key] = "review factory or nonliteral setter"
            continue
        try:
            start = code.index(init)
            components, _ = properties(code[2:start], methods, {})
            arguments = operands(code[start + 1:-2])
        except ValueError as error:
            skipped[key] = str(error)
            continue
        found[key] = dict(factory=factory, setter=call[1:], arguments=arguments, components=components)
    return found, skipped


def item_label(reg, ns, path):
    label = reg.labels.get(ns, {}).get(f"item.{ns}.{path.replace('/', '.')}")
    if label is AMBIGUOUS:
        raise ValueError("ambiguous item label")
    if not isinstance(label, str) or not label or len(label) > 256 or not label.isprintable():
        raise ValueError("missing or invalid item label")
    if f"{ns}:{path}" not in reg.models:
        raise ValueError("missing item model")
    return label


def analyze(reg, methods, holders=None, *, drinks=None, hashes=None):
    values = foods(methods, holders)
    shadowed = class_members(hashes).numeric_shadows if hashes is not None else ()
    generated, skipped = {}, {}
    for ns, path, factory, modifiers in declarations(methods):
        key = f"{ns}:{path}"
        try:
            if key in generated or key in skipped:
                generated.pop(key, None)
                raise ValueError("ambiguous registration")
            if len(key) > 256 or not all(identifier(part) for part in (ns, *path.split("/"))):
                raise ValueError("invalid resource key")
            food_fields = []
            components, meat, remainder = item_components(factory, modifiers, methods, values, holders,
                                                          drinks=drinks, food_fields=food_fields)
            label = item_label(reg, ns, path)
            # Only consider direct base callable bodies actually used by
            # item_components. A plain Item constructor has no release body.
            direct = []
            if factory is not None:
                if factory[1] != "<init>":
                    direct.append(("supplier", factory))
                direct.extend(("modifier", modifier) for modifier in modifiers)
            ambiguous = [f"{role} {owner}.{name}{desc}" for role, (owner, name, desc) in direct
                         if owner in shadowed]
            if ambiguous:
                raise ValueError("versioned shadow of direct item callable: " + ", ".join(ambiguous))
            ambiguous_food = sorted({f"{owner}.{field}:{desc}" for owner, field, desc in food_fields
                                     if owner in shadowed})
            if ambiguous_food:
                raise ValueError("versioned shadow of direct food field: " + ", ".join(ambiguous_food))
            generated[key] = {"label": label, "model": f"{ns}:item/{path}", "components": components,
                              "factory": list(factory) if factory else None}
            if meat:
                generated[key]["meat"] = True
            if remainder:
                generated[key]["crafting_remainder"] = remainder
            if modifiers:
                generated[key]["modifiers"] = [list(modifier) for modifier in modifiers]
        except ValueError as error:
            skipped[key] = str(error)
    return generated, skipped
