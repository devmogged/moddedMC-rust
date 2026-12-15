"""Link literal NeoForge effect holders to explicitly provided native dependencies."""

from port_items import NEO, Registrations
from port_jar import Release, identifier

HOLDER = "Lnet/minecraft/core/Holder;"
REGISTER = f"L{NEO};"
KEY = "Lnet/minecraft/resources/ResourceKey;"
CREATE = ("INVOKESTATIC", NEO, "create", f"({KEY}Ljava/lang/String;){REGISTER}")
ADD = ("INVOKEVIRTUAL", NEO, "register",
       "(Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder;")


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
    """Only matching Java IDs and explicitly trusted native packages may supply effects."""
    from port_probe import java_ids

    native = {p.stem for p in packages if p.suffix == ".mmc"} - {"minecraft"}
    result, seen, fields, ids = {}, set(), set(), set()
    for path in jars:
        reg = Registrations()
        reg.markers = (b"MOB_EFFECT",)
        release = Release(path, reg, normalize=False)
        matching = java_ids(path) & native
        if not matching:
            raise ValueError(f"{path} requires a matching native --dependency")
        if overlap := seen & matching:
            raise ValueError(f"ambiguous dependency releases for {sorted(overlap)}")
        seen.update(matching)
        for key, effect, factory in declarations(reg.methods(), matching):
            if key in fields or effect in ids:
                raise ValueError(f"ambiguous effect registration {key} or {effect}")
            fields.add(key)
            ids.add(effect)
            if ("class", factory + ".class") not in release.hashes:
                continue
            result[key] = dict(id=effect, owner=key[0], field=key[1], descriptor=key[2],
                               factory=factory, sha256=release.sha256)
    return result


def bindings(providers, release):
    # A class shipped by the consumer can shadow a dependency's registration.
    return {key: row["id"] for key, row in providers.items()
            if ("class", key[0] + ".class") not in release.hashes
            and ("class", row["factory"] + ".class") not in release.hashes}


def used(providers, items):
    effects = {effect["id"] for item in items.values()
               for action in item["components"].get("minecraft:consumable", {}).get("on_consume_effects", ())
               for effect in action["effects"]}
    return [row for _, row in sorted(providers.items()) if row["id"] in effects]
