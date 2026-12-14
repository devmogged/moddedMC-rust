"""Read Forge and NeoForge item declarations without running the release."""

import re
import struct

import port_registrate
from port_classfile import read_classes
from port_jar import AMBIGUOUS, lang

FORGE = "net/minecraftforge/registries/DeferredRegister"
NEO = "net/neoforged/neoforge/registries/DeferredRegister"
REGISTERS = {FORGE, NEO, NEO + "$Items"}
ITEM = "net/minecraft/world/item/Item"
PROPS = ITEM + "$Properties"
RARITY = "net/minecraft/world/item/Rarity"
FOOD = "net/minecraft/world/food/FoodProperties"
BUILDER = FOOD + "$Builder"
MAX_REGISTRATION_BYTES = 64 << 20


class Registrations:
    """A bounded visitor for Release. Only pass selected class bytes to the JDK."""

    def __init__(self):
        self.classes = bytearray()
        self.labels = {}
        self.lang_bytes = 0
        self.models = set()

    def __call__(self, kind, name, raw):
        if kind == "class":
            if not name.startswith("META-INF/") and (b"/registries/DeferredRegister" in raw
                                                     or b"/world/food/FoodProperties$Builder" in raw
                                                     or b"/CreateRegistrate" in raw):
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


def method_groups(registries):
    """One bounded reader per batch. Names are only unique inside a release."""
    if not any(reg.classes for reg in registries):
        for _ in registries:
            yield {}
        return
    frames = bytearray(struct.pack(">i", -1)).join(reg.classes for reg in registries)
    try:
        lines = read_classes("ReadRegistrations", frames)
    except ValueError as error:
        # A group can exceed the output limit even when every release fits alone.
        if len(registries) == 1 or "Oversized registration index" not in str(error):
            raise
        middle = len(registries) // 2
        yield from method_groups(registries[:middle])
        yield from method_groups(registries[middle:])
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


def initializers(methods):
    return (code for (_, method, _), code in methods.items() if method == "<clinit>")


def registries(methods, kind):
    """Resolve a reference to a loader registry and a literal namespace."""
    result = {}
    for code in initializers(methods):
        for index, op in enumerate(code):
            if index < 2 or op[0] != "PUTSTATIC" or code[index - 2][0] != "STRING":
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
    return (len(code) == 11 and code[4] == ("ASTORE_2",) and code[5][0] == "GETSTATIC"
            and code[5][3] == "Ljava/util/LinkedHashSet;" and code[6] == ("ALOAD_2",)
            and code[7] == ("INVOKEVIRTUAL", "java/util/LinkedHashSet", "add", "(Ljava/lang/Object;)Z")
            and code[8:] == [("POP",), ("ALOAD_2",), ("ARETURN",)])


def declarations(methods):
    registers = registries(methods, "ITEM")
    static = list(initializers(methods))
    yield from port_registrate.declarations(methods, static)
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


def constructor(owner):
    return [("NEW", owner), ("DUP",), ("INVOKESPECIAL", owner, "<init>", "()V")]


def builder_call(op, owner, names, argument=""):
    return (op[0] == "INVOKEVIRTUAL" and op[1] == owner
            and op[2] in names and op[3] == f"({argument})L{owner};")


def food(code):
    # Mojang names and the corresponding 1.20.1 Forge SRG names.
    if code[:3] != constructor(BUILDER):
        raise ValueError("custom food factory")
    nutrition = modifier = None
    fast = always = False
    i = 3
    while i < len(code):
        op = code[i]
        if op[0] in {"INT", "FLOAT"} and i + 1 < len(code):
            i += 1
            if op[0] == "INT" and builder_call(code[i], BUILDER, {"nutrition", "m_38760_"}, "I"):
                nutrition = int(op[1])
            elif op[0] == "FLOAT" and builder_call(code[i], BUILDER, {"saturationModifier", "m_38758_"}, "F"):
                modifier = float(op[1])
            else:
                raise ValueError("custom food builder")
        elif builder_call(op, BUILDER, {"alwaysEdible", "m_38765_"}):
            always = True
        elif builder_call(op, BUILDER, {"fast", "m_38766_"}):
            fast = True
        elif (op[:2] == ("INVOKEVIRTUAL", BUILDER) and op[2] in {"build", "m_38767_"}
              and op[3] == f"()L{FOOD};" and i == len(code) - 1):
            if nutrition is None or modifier is None or not 0 <= nutrition <= 100 or not 0 <= modifier <= 100:
                raise ValueError("invalid nutrition or saturation modifier")
            # Preserve Java float multiplication before formatting the generated literals.
            def f32(value):
                return struct.unpack(">f", struct.pack(">f", value))[0]

            return {"minecraft:food": {"nutrition": nutrition, "saturation": f32(nutrition * f32(modifier) * 2),
                                       "can_always_eat": always},
                    "minecraft:consumable": {"consume_seconds": 0.8 if fast else 1.6,
                                             "animation": "eat", "has_consume_particles": True}}
        else:
            raise ValueError("food effects or extra properties")
        i += 1
    raise ValueError("incomplete food builder")


def foods(methods):
    values = {}
    for code in initializers(methods):
        start = 0
        for i, op in enumerate(code):
            if op[0] != "PUTSTATIC":
                continue
            if op[3] == f"L{FOOD};":
                try:
                    values[op[1:]] = food(code[start:i])
                except ValueError:
                    values[op[1:]] = None
            start = i + 1
    return values


def properties(code, methods, values):
    # Inline a static helper only when it has exactly the same property builder body.
    if code and code[-1][0] == "INVOKESTATIC":
        method = code[-1][1:]
        body = methods.get(method, [])
        if body[-1:] == [("ARETURN",)] and body[:3] == constructor(PROPS):
            if len(code) == 1 and method[2] == f"()L{PROPS};":
                code = body[:-1]
            elif (len(code) == 2 and method[2] == f"(L{FOOD};)L{PROPS};"
                  and body[3] == ("ALOAD_0",)):
                code = [*body[:3], code[0], *body[4:-1]]
    if code[:3] != constructor(PROPS):
        raise ValueError("custom item properties")
    components = {}
    i = 3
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
        elif i + 1 < len(code) and op[0] == "GETSTATIC" and builder_call(
                code[i + 1], PROPS, {"food", "m_41489_"}, f"L{FOOD};"):
            value = values.get(op[1:])
            if not value:
                raise ValueError("unresolved food properties")
            components.update(value)
            i += 1
        elif op == ("NEW", BUILDER):
            end = next((j for j in range(i + 3, len(code))
                        if builder_call(code[j], PROPS, {"food", "m_41489_"}, f"L{FOOD};")), None)
            if end is None:
                raise ValueError("custom food properties")
            components.update(food(code[i:end]))
            i = end
        else:
            raise ValueError("custom property chain")
        i += 1
    return components


def item_components(factory, modifiers, methods, values):
    if modifiers is None:
        raise ValueError("custom item builder")
    if factory is None:
        return {}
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
        if code[:2] != [("NEW", ITEM), ("DUP",)]:
            raise ValueError("custom factory " + (code[0][1] if code[0][0] == "NEW" else code[0][0]))
        if modifiers or code[-2:] != [("INVOKESPECIAL", ITEM, "<init>", f"(L{PROPS};)V"), ("ARETURN",)]:
            raise ValueError("custom item constructor")
        chain = code[2:-2]
        if factory[2] == f"(L{PROPS};)L{ITEM};" and chain[:1] == [("ALOAD_0",)]:
            chain = constructor(PROPS) + chain[1:]
        elif factory[2] != f"()L{ITEM};":
            raise ValueError("custom item factory arguments")
    return properties(chain, methods, values)


def analyze(reg, methods):
    values = foods(methods)
    generated, skipped = {}, {}
    for ns, path, factory, modifiers in declarations(methods):
        key = f"{ns}:{path}"
        try:
            if key in generated or key in skipped:
                generated.pop(key, None)
                raise ValueError("ambiguous registration")
            if len(key) > 256 or any(not part or part.endswith(".") for part in (ns, *path.split("/"))):
                raise ValueError("invalid resource key")
            components = item_components(factory, modifiers, methods, values)
            label = reg.labels.get(ns, {}).get(f"item.{ns}.{path.replace('/', '.')}")
            if label is AMBIGUOUS:
                raise ValueError("ambiguous item label")
            if not isinstance(label, str) or not label or len(label) > 256 or not label.isprintable():
                raise ValueError("missing or invalid item label")
            if key not in reg.models:
                raise ValueError("missing item model")
            generated[key] = {"label": label, "model": f"{ns}:item/{path}", "components": components,
                              "factory": list(factory) if factory else None}
            if modifiers:
                generated[key]["modifiers"] = [list(modifier) for modifier in modifiers]
        except ValueError as error:
            skipped[key] = str(error)
    return generated, skipped
