"""Build every native port with its mod's original art inside the .mmc.

  python scripts/pack_original_art.py [--jars cache/port-jars] [--out target/mods-art] [crate ...]

Needs permission from each mod's rights holder. The releases stay in the ignored cache/ and only
the packages in --out contain their art. Ports with their own release packer use it. After that
every package gets the models, textures and sounds it refers to but does not carry.
Alex's Mobs and Small Ships need alexs-mobs-1.22.9-src and smallships-2.0.2-src checkouts
beside the JAR directory. Legendary Monsters also needs JDK 25 or later on PATH.
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parent.parent
ASSET_LIMIT = 8 << 20  # pack-mod.ps1 and the server
CREATE = "create-1.21.1-6.0.10.jar"
# The release first, then the mods whose art its models borrow.
JARS = {
    "alexs-mobs": ["alexsmobs-1.22.9.jar"],
    "alexscaves": ["alexscaves-2.0.2.jar"],
    "compasses": ["NaturesCompass-26.3-3.3.1-neoforge.jar", "ExplorersCompass-26.3-3.3.2-neoforge.jar"],
    "corpse": ["corpse-neoforge-1.1.22+26.3.jar"],
    "create": [CREATE],
    "create-central-kitchen": ["create-central-kitchen-2.6.2b.jar", "FarmersDelight-1.21.1-1.3.4.jar", CREATE],
    "create-copper-zinc": ["create_copper_and_zinc-2.0.0-neoforge-1.21.1.jar", CREATE],
    "create-enchantment-industry": ["create-enchantment-industry-fabric-1.20.1-2.5.4.jar", CREATE],
    "create-more-recipes": [CREATE],  # cooler flame OBJ and spout models come from the dependency
    "create-new-age": ["create-new-age-1.2.0+neoforge-mc1.21.1.jar", CREATE],
    "create-ultimate-factory": ["create_ultimate_factory-2.2.4-fabric-26.2.jar", CREATE],
    "createaddition": ["createaddition-1.7.2.jar", CREATE],
    "curios": ["curios-neoforge-17.0.2+26.3.jar"],
    "easy-villagers": ["easy-villagers-neoforge-1.1.49+26.3.jar"],
    "epic-knights": ["epic-knights-26.3-neoforge-10.18.jar"],
    "farmersdelight": ["FarmersDelight-1.21.1-1.3.4.jar"],
    "legendary-monsters": ["legendary_monsters-2.2.4 MC 1.21.1.jar"],
    "lootr": ["lootr-fabric-26.4-1.26.43.126.jar"],
    "musketmod": ["musketmod-1.21.1-neoforge-1.5.4.jar"],
    "polymorph": ["polymorph-neoforge-1.1.0+1.21.1.jar"],
    "quark": ["Quark-4.1-490.jar"],
    "railways": ["Steam_Rails-1.7.3+forge-mc1.20.1.jar", CREATE],
    "recruits": ["recruits-1.21.1-1.15.2.jar"],
    "refinedstorage": ["refinedstorage-fabric-3.2.1.jar"],
    "saints-dragons": ["saintsdragons-0.9.88+fabric-1.20.1.jar"],
    "siege-weapons": ["siegeweapons-1.20.1-0.2.5.jar"],
    "small-ships": ["smallships-2.0.2-fabric-1.20.1.jar"],
    "sophisticated-backpacks": ["sophisticatedbackpacks-26.3-3.26.23.2266.jar"],
    "sophisticated-storage": ["sophisticatedstorage-26.3-1.5.137.2257.jar"],
    "storagenetwork": ["storagenetwork-26.1.2-1.13.2.jar"],
}
CREATE_NOTICE = ("LICENSE.md_create-1.21.1", "assets/create/moddedmc/notices/create-1.21.1-6.0.10.txt")
CLIENT_1_20 = "minecraft-1.20.1-client.jar"
CLIENT_1_21 = "minecraft-1.21.1-client.jar"
# Extra inputs of the release packers and stagers.
EXTRA = {"alexs-mobs": [CLIENT_1_20], "alexscaves": [CLIENT_1_20], "legendary-monsters": [CLIENT_1_21]}
SOURCES = {"alexs-mobs": "alexs-mobs-1.22.9-src", "small-ships": "smallships-2.0.2-src"}
KINDS = (("models", ".json"), ("textures", ".png"), ("sounds", ".ogg"), ("models", ".obj"), ("models", ".mtl"))
REFERENCE = re.compile(r'"#?(?:([a-z0-9_.-]+):)?([a-z0-9_./-]+)"')


def run(*command):
    subprocess.run([str(part) for part in command], check=True, cwd=ROOT)


def script(name, *arguments):
    run("powershell" if os.name == "nt" else "pwsh", "-NoProfile", "-ExecutionPolicy", "Bypass",
        "-File", ROOT / "scripts" / name, *arguments)


def build(crate, jars, cache, out):
    """Pack one crate, through its release packer when it has one."""
    to = ("-OutDir", out)
    jar = cache / jars[0] if jars else None
    match crate:
        case "alexs-mobs":
            script("pack-alexs-mobs.ps1", "-ReleaseJar", jar, "-ReleaseSource", cache.parent / SOURCES[crate],
                   "-LegacyClient", cache / CLIENT_1_20, *to)
        case "compasses":
            script("pack-compasses.ps1", "-NatureJar", jar, "-ExplorerJar", cache / jars[1], "-Authorized", *to)
        case "easy-villagers":
            script("pack-easy-villagers.ps1", "-Jar", jar, *to)
        case "legendary-monsters":
            script("pack-legendary-monsters-release.ps1", "-ReleaseJar", jar, "-ClientJar", cache / CLIENT_1_21, *to)
        case "lootr":
            script("pack-lootr.ps1", "-ReleaseJar", jar, "-Authorized", *to)
        case "musketmod":
            script("pack-musketmod.ps1", "-ReleaseJar", jar, *to)
        case "saints-dragons":
            script("pack-saints-dragons.ps1", "-Jar", jar, *to)
        case "small-ships":
            script("pack-small-ships-release.ps1", "-ReleaseJar", jar,
                   "-ReleaseSource", cache.parent / SOURCES[crate], *to)
        case "sophisticated-backpacks":
            script("pack-sophisticated-backpacks-release.ps1", "-ReleaseJar", jar, *to)
        case "alexscaves" | "siege-weapons" | "storagenetwork":
            (ROOT / "cache").mkdir(exist_ok=True)  # port_art.py writes nowhere else
            with tempfile.TemporaryDirectory(dir=ROOT / "cache") as folder:
                staged = Path(folder, "art.zip")
                extra = ()
                if crate == "alexscaves":
                    run(sys.executable, "-B", "scripts/stage-alexscaves-release-assets.py", jar, cache / CLIENT_1_20, staged)
                elif crate == "siege-weapons":
                    run(sys.executable, "-B", "scripts/stage-siege-weapons-assets.py", jar, staged, "--authorized", "--client-art")
                    extra = ("-ReplaceSoundDefinitions", "assets/siegeweapons/sounds.json")
                else:  # its taller screen is tiled from the release's texture
                    run(sys.executable, "-B", "scripts/port_art.py", jar, "--port", "mods/storagenetwork", "--screens", "--out", staged)
                script("pack-mod.ps1", "-Crate", crate, "-AssetPack", staged, *extra, *to)
        case _:
            script("pack-mod.ps1", "-Crate", crate, *to)


def fill(package, jars, vanilla=frozenset()):
    """Add the original art that a package names but does not carry. Returns the added paths."""
    with ZipFile(package) as archive:
        carried = {name: archive.read(name) for name in archive.namelist()}
    archives = [ZipFile(jar) for jar in jars]
    try:
        art = {}
        for archive in archives:
            for info in archive.infolist():
                name = info.filename
                if (name.startswith("assets/") and not info.is_dir() and name not in vanilla
                        and info.file_size <= ASSET_LIMIT):
                    art.setdefault(name, archive)
        added, replacements, pending = {}, {}, []
        contributing = set()

        def add(name, data=None):
            if name in carried or name in added or (data is None and name not in art):
                return
            if data is None:
                contributing.add(art[name])
                data = art[name].read(name)
            added[name] = data
            if name.endswith((".json", ".mtl", ".obj")):
                pending.append((name, added[name]))
            if name.endswith(".png"):
                add(name + ".mcmeta")

        # shortcut: finds paths a library stores whole, not ones it builds at run time; those need a release packer.
        code = b"\0".join(data for name, data in carried.items() if name.endswith((".dll", ".so", ".dylib")))
        named = set(re.findall(r"(?:[a-z0-9_.-]+:)?[a-z0-9_.-]+/[a-z0-9_./-]+", code.decode("latin-1")))
        for name in art:
            if name.count("/") < 4:
                continue
            _, namespace, kind, path = name.split("/", 3)
            if kind not in {"models", "textures", "sounds"}:
                continue
            stem = path.rsplit(".", 1)[0]
            aliases = (path, stem, f"{kind}/{path}", f"{kind}/{stem}")
            if name in named or any(alias in named or f"{namespace}:{alias}" in named for alias in aliases):
                add(name)

        # Sound references are typed: events refer to another sounds.json entry;
        # recordings refer to an OGG, never a same-named texture or model.
        own, released, selected, wanted = {}, {}, {}, []
        for name, data in carried.items():
            parts = name.split("/")
            if len(parts) == 3 and parts[0] == "assets" and parts[2] == "sounds.json":
                space = parts[1]
                own[space] = json.loads(data)
                wanted.extend((space, event) for event in own[space])
            elif len(parts) == 4 and parts[0] == "assets" and parts[2:] == ["moddedmc", "local_sounds.json"]:
                for event in json.loads(data):
                    space, sep, key = event.partition(":")
                    wanted.append((space, key) if sep else (parts[1], event))
        seen = set()
        while wanted:
            space, event = wanted.pop()
            if (space, event) in seen:
                continue
            seen.add((space, event))
            definition = own.get(space, {}).get(event)
            if definition is None:
                table = f"assets/{space}/sounds.json"
                if space not in released:
                    released[space] = json.loads(art[table].read(table)) if table in art else {}
                definition = released[space].get(event)
                if definition is None:
                    continue
                contributing.add(art[table])  # the definition itself is upstream content
                selected.setdefault(space, {})[event] = definition
            for sound in definition.get("sounds", []):
                value = sound if isinstance(sound, str) else sound["name"]
                namespace, _, path = value.rpartition(":")
                if isinstance(sound, dict) and sound.get("type") == "event":
                    wanted.append((namespace or "minecraft", path))
                else:
                    add(f"assets/{namespace or 'minecraft'}/sounds/{path}.ogg")
        for space, missing in selected.items():
            table = f"assets/{space}/sounds.json"
            encoded = json.dumps({**own.get(space, {}), **missing}).encode()
            if len(encoded) > ASSET_LIMIT:
                raise ValueError(f"{table} exceeds the package asset limit")
            if table in carried:
                replacements[table] = encoded
            else:
                add(table, encoded)
        pending += [(name, data) for name, data in carried.items()
                    if name.startswith("assets/") and name.endswith((".json", ".mtl", ".obj"))]
        while pending:
            name, data = pending.pop()
            if re.fullmatch(r"assets/[^/]+/(?:sounds\.json|moddedmc/local_sounds\.json)", name):
                continue
            if name.endswith(".obj"):
                # OBJ material libraries are relative to the model, not Minecraft resource IDs.
                for line in data.decode("utf-8", "replace").splitlines():
                    words = line.partition("#")[0].split()
                    if words[:1] == ["mtllib"]:
                        for material in words[1:]:
                            if re.fullmatch(r"(?:[a-z0-9_-]+/)*[a-z0-9_.-]+\.mtl", material):
                                add(name.rsplit("/", 1)[0] + "/" + material)
                continue
            for namespace, path in REFERENCE.findall(data.decode("utf-8", "replace")):
                for space in [namespace] if namespace else [name.split("/")[1], "minecraft"]:
                    add(f"assets/{space}/{path}")
                    for kind, suffix in KINDS:
                        add(f"assets/{space}/{kind}/{path}")
                        add(f"assets/{space}/{kind}/{path}{suffix}")
        # This upstream explicitly distinguishes its code license from its asset rights.
        # Bundle that exact release's notice with any bytes borrowed from it.
        for source in contributing:
            if Path(source.filename).name == CREATE:
                origin, target = CREATE_NOTICE
                if origin not in source.namelist() or not 0 < source.getinfo(origin).file_size <= ASSET_LIMIT:
                    raise ValueError(f"missing or oversized Create asset license: {origin}")
                notice = source.read(origin)
                if target in carried and carried[target] != notice:
                    raise ValueError(f"conflicting bundled Create asset license: {target}")
                add(target, notice)
    finally:
        for archive in archives:
            archive.close()
    if replacements:
        # ZIP append cannot replace an entry. Rewrite to a sibling file and publish atomically
        # so clients see one sound table, and an interrupted rewrite leaves the old package intact.
        with tempfile.TemporaryDirectory(dir=Path(package).parent) as staging:
            candidate = Path(staging, "merged.mmc")
            with ZipFile(package) as source, ZipFile(candidate, "w", ZIP_DEFLATED) as target:
                target.comment = source.comment
                for info in source.infolist():
                    data = replacements[info.filename] if info.filename in replacements else source.read(info)
                    target.writestr(info, data)
                for name in sorted(added):
                    target.writestr(name, added[name])
            shutil.copymode(package, candidate)
            os.replace(candidate, package)
    elif added:
        with ZipFile(package, "a", ZIP_DEFLATED) as target:
            for name in sorted(added):
                target.writestr(name, added[name])
    return sorted(added)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("crates", nargs="*", help="default: every port in mods/")
    parser.add_argument("--jars", type=Path, default=ROOT / "cache/port-jars", help="folder with the original releases")
    parser.add_argument("--out", type=Path, default=ROOT / "target/mods-art")
    args = parser.parse_args()
    cache, out = args.jars.resolve(), args.out.resolve()
    crates = args.crates or sorted(
        tomllib.loads(path.read_text(encoding="utf-8"))["package"]["name"] for path in (ROOT / "mods").glob("*/Cargo.toml"))
    missing = {cache / name for crate in crates for name in JARS.get(crate, []) + EXTRA.get(crate, [])
               if not (cache / name).is_file()}
    missing.update(cache.parent / SOURCES[crate] for crate in crates
                   if crate in SOURCES and not (cache.parent / SOURCES[crate]).is_dir())
    if missing:
        sys.exit("Missing packer inputs:\n  " + "\n  ".join(str(path) for path in sorted(missing)))
    vanilla = set()
    for client in cache.glob("minecraft-*-client.jar"):
        with ZipFile(client) as archive:
            vanilla.update(archive.namelist())
    failed = []
    for crate in crates:
        jars = JARS.get(crate, [])
        try:
            build(crate, jars, cache, out)
        except subprocess.CalledProcessError as error:
            failed.append(f"{crate} ({error.returncode})")
            continue
        added = fill(out / f"{crate}.mmc", [cache / name for name in jars], vanilla)
        print(f"{crate}: {len(added)} more original files", flush=True)
    if failed:
        sys.exit("Failed: " + ", ".join(failed))


if __name__ == "__main__":
    main()
