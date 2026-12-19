"""Link item behavior and literal effect holders to explicitly trusted dependencies."""

from collections import Counter

import port_item_profiles
from port_classfile import constructor
from port_items import NEO, PROPS, Registrations, method_groups
from port_jar import Release, identifier

HOLDER = "Lnet/minecraft/core/Holder;"
REGISTER = f"L{NEO};"
KEY = "Lnet/minecraft/resources/ResourceKey;"
CREATE = ("INVOKESTATIC", NEO, "create", f"({KEY}Ljava/lang/String;){REGISTER}")
ADD = ("INVOKEVIRTUAL", NEO, "register",
       "(Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder;")


def property_class_names(release):
    """A version-specific class can shadow the base class on another JVM."""
    for kind, name in release.hashes:
        if kind == "class":
            parts = name.split("/", 3)
            yield parts[3] if len(parts) == 4 and parts[:2] == ["META-INF", "versions"] else name


class Providers(dict):
    """Effect fields retain their mapping interface; verified class profiles are separate."""

    def __init__(self):
        super().__init__()
        self.drinks = {}
        self.plain_properties = {}


def declarations(methods, namespaces):
    """Accept a complete static initializer for one registry with direct constructor references."""
    for (owner, method, desc), code in methods.items():
        if (method != "<clinit>" or desc != "()V" or len(code) < 10 or len(code) % 5
                or code[-1] != ("RETURN",) or owner.startswith("net/minecraft/")
                or code[0] != ("GETSTATIC", "net/minecraft/core/registries/Registries", "MOB_EFFECT", KEY)
                or code[1][0] != "STRING" or code[1][1] not in namespaces or code[2] != CREATE
                or code[3][:2] != ("PUTSTATIC", owner) or code[3][3] != REGISTER
                or (owner, "<constant>", code[3][2]) not in methods):
            continue
        namespace = code[1][1]
        found = []
        for i in range(4, len(code) - 1, 5):
            load, name, factory, call, store = code[i:i + 5]
            if (load != ("GETSTATIC", *code[3][1:]) or name[0] != "STRING"
                    or len(namespace) + 1 + len(name[1]) > 256 or not all(map(identifier, name[1].split("/")))
                    or factory[0] != "NEW_SUPPLIER" or factory[1] == "?" or call != ADD
                    or store[:2] != ("PUTSTATIC", owner) or store[3] != HOLDER
                    or (owner, "<constant>", store[2]) not in methods):
                break
            found.append((store[1:], f"{namespace}:{name[1]}", factory[1]))
        else:
            yield from found


def providers(jars, packages):
    """Only matching Java IDs and explicitly trusted packages may supply evidence."""
    from port_probe import java_ids

    native = {p.stem for p in packages if p.suffix == ".mmc"} - {"minecraft"}
    result, seen, fields, ids = Providers(), set(), set(), set()
    classes, property_classes = Counter(), Counter()
    for path in jars:
        reg = Registrations()
        reg.markers = (b"MOB_EFFECT",)
        candidates = port_item_profiles.Candidates()
        props = Registrations()
        props.markers = (f"()L{PROPS};".encode(),)

        def visit(kind, name, raw):
            reg(kind, name, raw)
            candidates(kind, name, raw)
            props(kind, name, raw)

        release = Release(path, visit, normalize=False)
        matching = java_ids(path) & native
        if not matching:
            raise ValueError(f"{path} requires a matching native --dependency")
        if overlap := seen & matching:
            raise ValueError(f"ambiguous dependency releases for {sorted(overlap)}")
        seen.update(matching)
        classes.update(name for kind, name in release.hashes if kind == "class")
        property_classes.update(property_class_names(release))
        if candidates.classes and release.hashes.get(
                ("class", port_item_profiles.CONSUMABLE + ".class")) == port_item_profiles.REVIEWED_PARENT:
            methods, = method_groups([candidates], "--tables")
            profiles = port_item_profiles.reviewed(methods, release.hashes)
            if conflict := result.drinks.keys() & profiles.keys():
                raise ValueError(f"ambiguous dependency item class {min(conflict)}")
            result.drinks.update(profiles)
        prop_methods, = method_groups([props], "--plain-properties")
        for method, code in prop_methods.items():
            class_hash = release.hashes.get(("class", method[0] + ".class"))
            if (class_hash and method[2] == f"()L{PROPS};" and
                    code == [("STATIC",), *constructor(PROPS), ("ARETURN",)]):
                result.plain_properties[method] = dict(jar_sha256=release.sha256, class_sha256=class_hash)
        for key, effect, factory in declarations(reg.methods(), matching):
            if key in fields or effect in ids:
                raise ValueError(f"ambiguous effect registration {key} or {effect}")
            fields.add(key)
            ids.add(effect)
            if ("class", factory + ".class") not in release.hashes:
                continue
            result[key] = dict(id=effect, owner=key[0], field=key[1], descriptor=key[2],
                               factory=factory, sha256=release.sha256)
    # A second trusted JAR can still shadow a supported class or its parent.
    result.plain_properties = {method: proof for method, proof in result.plain_properties.items()
                               if property_classes[method[0] + ".class"] == 1}
    if classes[port_item_profiles.CONSUMABLE + ".class"] != 1:
        result.drinks.clear()
    else:
        result.drinks = {name: profile for name, profile in result.drinks.items()
                         if classes[name + ".class"] == 1}
    return result


def bindings(providers, release):
    # A class shipped by the consumer can shadow a dependency's registration.
    return {key: row["id"] for key, row in providers.items()
            if ("class", key[0] + ".class") not in release.hashes
            and ("class", row["factory"] + ".class") not in release.hashes}


def drink_bindings(providers, release):
    if ("class", port_item_profiles.CONSUMABLE + ".class") in release.hashes:
        return {}
    return {name: profile for name, profile in getattr(providers, "drinks", {}).items()
            if ("class", name + ".class") not in release.hashes}


def used(providers, items):
    effects = {effect["id"] for item in items.values()
               for action in item["components"].get("minecraft:consumable", {}).get("on_consume_effects", ())
               for effect in action["effects"]}
    return [row for _, row in sorted(providers.items()) if row["id"] in effects]


def plain_property_bindings(providers, release):
    """Never substitute a dependency for a class also supplied by the consumer."""
    methods = getattr(providers, "plain_properties", {})
    if not methods:
        return {}
    shadowed = set(property_class_names(release))
    return {method: proof for method, proof in methods.items() if method[0] + ".class" not in shadowed}
