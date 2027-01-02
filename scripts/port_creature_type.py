"""Report a registered creature's direct release class independently from its native carrier."""

import argparse
import json
import zipfile
from pathlib import Path

import port_entities as entities
from port_crop_interactions import versioned_classes
from port_entity_age_geometry import method_access, registry_for
from port_factory_receivers import ClassIndex
from port_jar import Release
from port_mob_bucket_sources import source_tables

KIND = entities.ENTITY + "MobType"
METHOD = "getMobType"
DESC = f"()L{KIND};"
FIELDS = {"UNDEFINED", "UNDEAD", "ARTHROPOD", "ILLAGER", "WATER"}
# A declared return value is not the entity's native carrier or an inferred inherited default.
ROOTS = frozenset(entities.DEFAULT_BOUNDS)
PLATFORM = (ROOTS | set(entities.HOLDERS) | set(entities.HOLDERS.values()) | entities.EVENTS | {
    KIND, entities.TYPE, entities.BUILDER, entities.FACTORY, entities.CATEGORY, entities.JAVA_SUPPLIER,
    entities.ENTITY + "LivingEntity", entities.ENTITY + "Entity", "net/minecraft/world/level/Level",
    "net/minecraft/core/registries/Registries", "net/minecraft/core/registries/BuiltInRegistries",
    "net/minecraftforge/registries/ForgeRegistries", "net/minecraft/resources/ResourceKey",
    "net/minecraftforge/registries/IForgeRegistry", "net/minecraft/core/Registry",
    "net/minecraft/core/DefaultedRegistry", entities.SUPPLIER, entities.ATTR_BUILDER,
    entities.ATTR + "Attribute", entities.ATTR + "Attributes",
})


def literal_kind(code):
    """Only a direct return of a known platform field, never a branch, helper, or default."""
    if (len(code) == 3 and code[0] == ("INSTANCE",) and code[2] == ("ARETURN",)
            and len(code[1]) == 4 and code[1][:2] == ("GETSTATIC", KIND)
            and code[1][2] in FIELDS and code[1][3] == f"L{KIND};"):
        return code[1][2].lower()


def report(release, methods):
    shadows = versioned_classes(release.hashes)
    if shadows & PLATFORM or any(("class", c + ".class") in release.hashes for c in PLATFORM):
        return {}
    methods = {key: row for key, row in methods.items() if key[0] not in shadows}
    catalog = entities.catalog(methods)["supported"]
    if not catalog or len({row["class"] for row in catalog.values()}) > 128:
        return {}
    declarations = {key: (field, supplier) for key, field, supplier in entities.declarations(methods)}
    found = {}
    with zipfile.ZipFile(release.source_path) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"}, max_classes=128)
        index.add(row["class"] for row in catalog.values())
        tables = index.tables["--tables"]
        for key, row in sorted(catalog.items()):
            owner = row["class"]
            frame = (owner, METHOD, DESC)
            parents = [p for c, n, p in tables if c == owner and n == "<type>"]
            value = literal_kind(tables.get(frame, []))
            if not value or len(parents) != 1 or parents[0] not in ROOTS:
                continue
            field, supplier = declarations[key]
            registry = registry_for(key, field, supplier, methods)
            if not registry:
                continue
            owners = {owner, field[0], supplier[1], registry[0]}
            if shadows & owners or any(("class", c + ".class") not in release.hashes for c in owners):
                continue
            raw = index.read_class(owner)
            try:
                public = raw is not None and method_access(raw, METHOD, DESC) == "public"
            except (KeyError, ValueError):
                public = False
            if not public:
                continue
            found[key] = dict(source_kind=value, method=frame, direct_parent=parents[0], holder=field,
                              type_registry=registry, factory=supplier[1:],
                              class_sources={c: release.hashes["class", c + ".class"] for c in sorted(owners)},
                              status="source_only", runtime="not_verified", native_behavior="not_generated")
    return found


def scan(path):
    reader = entities.EntityMethods()
    release = Release(path, reader, normalize=False)
    methods = source_tables(reader, "--entities", release.hashes)
    return dict(archive_sha256=release.sha256, declared_creature_types=report(release, methods))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    args = parser.parse_args(argv)
    try:
        print(json.dumps(scan(args.jar), indent=2, sort_keys=True))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.exit(2, f"{error}\n")


if __name__ == "__main__":
    main()
