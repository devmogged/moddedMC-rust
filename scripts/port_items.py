"""Read Forge and NeoForge item declarations without running the release."""

import re
import struct
from collections import Counter

import port_registrate
import port_wrappers
from port_classfile import builder_call, constructor, initializers, method_descriptor, read_classes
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
        return kind == "assets" and (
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


def nested_methods(jar, member, owner, *, expected=None):
    """Read just one named class of an embedded jar from its pinned outer release."""
    import hashlib
    import io
    import zipfile
    from port_jar import MAX_ENTRIES, MAX_MEMBER
    if not isinstance(member, str) or not re.fullmatch(r"META-INF/jarjar/[\w+.-]+\.jar", member):
        raise ValueError("invalid nested library member name")
    def read(archive, path):
        entries = archive.infolist()
        if len(entries) > MAX_ENTRIES:
            raise ValueError("oversized nested library index")
        found = [entry for entry in entries if entry.filename == path]
        if len(found) != 1 or found[0].file_size > MAX_MEMBER:
            raise ValueError("missing, ambiguous or oversized nested library member")
        return archive.read(found[0])
    with zipfile.ZipFile(jar) as archive:
        if owner + ".class" in archive.NameToInfo:
            raise ValueError("nested class shadowed in outer release: " + owner)
        raw = read(archive, member)
    if expected is not None and hashlib.sha256(raw).hexdigest() != expected:
        raise ValueError("nested library changed; review its contract")
    with zipfile.ZipFile(io.BytesIO(raw)) as archive:
        bytecode = read(archive, owner + ".class")
    reg = Registrations()
    reg.classes.extend(struct.pack(">I", len(bytecode)) + bytecode)
    return next(method_groups([reg], "--tables"))


def method_groups(registries, *options):
    """One bounded reader per batch. Names are only unique inside a release."""
    if not any(reg.classes for reg in registries):
        for _ in registries:
            yield {}
        return
    frames = bytearray(struct.pack(">i", -1)).join(reg.classes for reg in registries)
    try:
        lines = read_classes("ReadRegistrations", frames, *options)
    except ValueError as error:
        # A group can exceed the output limit even when every release fits alone.
        if len(registries) == 1 or "Oversized registration index" not in str(error):
            raise
        middle = len(registries) // 2
        yield from method_groups(registries[:middle], *options)
        yield from method_groups(registries[middle:], *options)
        return
    methods = {}
    for line in lines:
        if line == "=":
            yield methods
            methods = {}
            continue
        owner, name, descriptor, *body = line.split("\t")
        key = (owner, name, descriptor)
        if key in methods:
            raise ValueError(f"duplicate method {key}")
        methods[key] = [tuple(op.split()) for op in body]
    yield methods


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

def property_chain(code, methods, values, *, holders=None):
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
    return property_updates(code[3:], methods, values, holders=holders)


def property_updates(code, methods, values, *, holders=None):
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


def item_components(factory, modifiers, methods, values, holders=None, *, drinks=None):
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
    components, meat, remainder = property_chain(chain, methods, values, holders=holders)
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
    for index in range(int(code[0][1])):
        pos = 2 + index * (6 + width)
        row = code[pos:pos + 6 + width]
        if (row[:4] != [("DUP",), ("INT", str(index)), ("NEW", record), ("DUP",)]
                or row[-2:] != [("INVOKESPECIAL", record, "<init>", descriptor), ("AASTORE",)]):
            raise ValueError("review record constructor or array index")
        yield row[4:-2]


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


def analyze(reg, methods, holders=None, *, drinks=None):
    values = foods(methods, holders)
    generated, skipped = {}, {}
    for ns, path, factory, modifiers in declarations(methods):
        key = f"{ns}:{path}"
        try:
            if key in generated or key in skipped:
                generated.pop(key, None)
                raise ValueError("ambiguous registration")
            if len(key) > 256 or not all(identifier(part) for part in (ns, *path.split("/"))):
                raise ValueError("invalid resource key")
            components, meat, remainder = item_components(factory, modifiers, methods, values, holders, drinks=drinks)
            label = item_label(reg, ns, path)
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
