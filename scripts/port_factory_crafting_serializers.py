"""Link exact released special crafting resources to their Java constructor sites."""

from collections import Counter, defaultdict
import hashlib
import re
import zipfile

from port_factory_named_sources import deferred_holders, registrations, sealed_initializer
from port_factory_crafting_remainders import review as remainder_review
from port_factory_crafting_results import dependencies as result_dependencies, result_sites, review as result_review
from port_factory_receivers import ClassIndex, MAX_RECEIVER_CLASS
from port_factory_variants import holders
from port_jar import identifier
from port_wrappers import NEO

SERIALIZER = "net/minecraft/world/item/crafting/SimpleCraftingRecipeSerializer"
BASE = "Lnet/minecraft/world/item/crafting/RecipeSerializer;"
FACTORY = f"L{SERIALIZER}$Factory;"
CATEGORY = "Lnet/minecraft/world/item/crafting/CraftingBookCategory;"
RECIPE = "Lnet/minecraft/world/item/crafting/CraftingRecipe;"
PROPERTIES = f"({CATEGORY})"
ROOT = ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries",
        "RECIPE_SERIALIZER", "Lnet/minecraft/core/Registry;")
CHAMELEON = "com/texelsaurus/minecraft/chameleon/registry/ChameleonRegistry"
SERVICE = ("GETSTATIC", "com/texelsaurus/minecraft/chameleon/ChameleonServices", "REGISTRY",
           "Lcom/texelsaurus/minecraft/chameleon/service/ChameleonRegistries;")
GET = "Ljava/util/function/Supplier;"
REGISTER = (CHAMELEON, "register",
            f"(Ljava/lang/String;{GET})Lcom/texelsaurus/minecraft/chameleon/registry/RegistryEntry;")


def factory_constructor(body, sites):
    if (len(body) != 6 or body[:3] != [("STATIC",), ("NEW", SERIALIZER), ("DUP",)]
            or body[-2:] != [("INVOKESPECIAL", SERIALIZER, "<init>", f"({FACTORY})V"), ("ARETURN",)]):
        return None
    handle = body[3]
    if (len(handle) != 7 or handle[:4] != ("LAMBDA", "create", "()" + FACTORY, "CONSTRUCTOR")
            or handle[5:] != ("<init>", PROPERTIES + "V")):
        return None
    constructor_owner = handle[4]
    if ("SAM", "2", PROPERTIES + RECIPE, f"{PROPERTIES}L{constructor_owner};") not in sites:
        return None
    return handle[4:]


def key_sites(tables, sites):
    """Bound known literal starts independently of complete supplier/holder decodes."""
    for caller in tables:
        if caller[1:] != ("<clinit>", "()V"):
            continue
        body, fields = sealed_initializer(tables, sites, caller)
        registry = {field: (at, ns, True) for at, field, ns in deferred_holders(body, fields, ROOT)}
        for at, field, ns in holders(body, fields, ROOT):
            if field[2] == f"L{CHAMELEON};":
                registry[field] = (at, ns, at >= 4 and body[at - 4] == SERVICE)
        for i, (read, literal) in enumerate(zip(body, body[1:])):
            if read[0] != "GETSTATIC" or read[1:] not in registry or literal[0] != "STRING":
                continue
            start, ns, verified_root = registry[read[1:]]
            if i > start and all(identifier(part) for part in literal[1].split("/")):
                yield (caller, i + 1, f"{ns}:{literal[1]}", read[3]), verified_root


def row_candidates(tables, sites, rows):
    anchors = dict(key_sites(tables, sites))
    duplicate = Counter(key for _, _, key, _ in anchors)
    for deferred, result, registry, kind in (
        (True, f"()L{SERIALIZER};", f"L{NEO};", "neoforge"),
        (False, "()" + BASE, f"L{CHAMELEON};", "chameleon"),
    ):
        for raw, i, name, field in registrations(tables, sites, rows, ROOT, result, deferred=deferred):
            anchor = (raw["caller"], i, name, registry)
            if ((not deferred and raw["register"] != REGISTER) or duplicate[name] != 1 or not anchors.get(anchor)):
                continue
            factory = raw["factory"]
            if ("SAM", str(i), "()Ljava/lang/Object;", factory[2]) not in sites.get(raw["caller"], ()):
                continue
            if constructor := factory_constructor(tables.get(factory, []), sites.get(factory, [])):
                yield name, kind, factory, field, constructor


def recipe_sites(release):
    result = defaultdict(list)
    for path, (value, raw) in sorted(release.data.items()):
        parts = path.split("/", 2)
        if len(parts) != 3 or parts[1] != "recipe":
            continue
        namespace, _, tail = parts
        if (path not in release.issues
                and namespace != "minecraft" and identifier(namespace)
                and tail.endswith(".json") and isinstance(value, dict) and isinstance(value.get("type"), str)
                and value["type"].startswith(namespace + ":")
                and all(identifier(slot) for slot in value["type"].split(":", 1)[1].split("/"))):
            result[value["type"]].append(dict(path=path, sha256=hashlib.sha256(raw).hexdigest()))
    return result


def resolve(release):
    from port_factories import discover

    uses = recipe_sites(release)
    if not uses:
        return []
    shadows = {v[1] for kind, path in release.hashes if kind == "class"
               and (v := re.fullmatch(r"META-INF/versions/[0-9]+/(.+)\.class", path))}
    with zipfile.ZipFile(release.source_path) as archive:
        owners = set()
        for member in archive.infolist():
            path = member.filename
            if not path.endswith(".class") or path.startswith("META-INF/") or member.file_size > MAX_RECEIVER_CLASS:
                continue
            raw = archive.read(member)
            if b"RECIPE_SERIALIZER" not in raw or not any(k.encode() in raw for k in (NEO, CHAMELEON)):
                continue
            if release.hashes.get(("class", path)) != hashlib.sha256(raw).hexdigest():
                raise ValueError("release changed during recipe factory analysis")
            owners.add(path[:-6])
        if not owners or len(owners) > 16 or owners & shadows:
            return []
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>", "--factory-services": "<factory-service>"})
        index.add(owners)
        tables, sites = index.tables["--tables"], index.tables["--factory-services"]
        candidates = [(name, loader, factory, field, target)
                      for name, loader, factory, field, target in row_candidates(tables, sites, list(discover(tables)))
                      if name in uses and target[0] not in shadows]
        index.add([target[0] for *_, target in candidates])
        result_proofs = {}
        for _, _, _, _, target in candidates:
            if proof := result_sites(target[0], tables, sites):
                result_proofs[target[0]] = proof
        index.add({name for proof in result_proofs.values() for name in result_dependencies(proof)} - shadows)
        result = []
        for name, loader, factory, field, target in candidates:
            if not tables.get(target) or tables[target][0] != ("INSTANCE",):
                continue
            site = f"{factory[0]}.class"
            target_path = f"{target[0]}.class"
            row = dict(id=name, loader=loader, factory=factory, registry_field=field,
                       constructor=target, resources=uses[name],
                       registration_source=release.hashes["class", site],
                       constructor_source=release.hashes["class", target_path],
                       status="source_only")
            if remainder := remainder_review(target[0], tables, sites, release.hashes, shadows):
                row["retained_remainder"] = remainder
            if stateful := result_review(target[0], result_proofs.get(target[0]), tables, sites, release.hashes, shadows):
                row["stateful_crafting_result"] = stateful
            result.append(row)
        return sorted(result, key=lambda row: row["id"])
