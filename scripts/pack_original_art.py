"""Build every native port with its mod's original art inside the .mmc.

  python scripts/pack_original_art.py [--jars cache/port-jars] [--out target/mods-art] [crate ...]

Needs permission from each mod's rights holder. The releases stay in the ignored cache/ and only
the packages in --out contain their art. Ports with their own release packer use it. After that
every package gets the models, textures and sounds it refers to but does not carry.
Legendary Monsters also needs JDK 25 or later on PATH.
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
CLIENT_1_20 = "minecraft-1.20.1-client.jar"
CLIENT_1_21 = "minecraft-1.21.1-client.jar"
# Extra inputs of the release packers and stagers.
EXTRA = {"alexs-mobs": [CLIENT_1_20], "alexscaves": [CLIENT_1_20], "legendary-monsters": [CLIENT_1_21]}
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
            script("pack-alexs-mobs.ps1", "-ReleaseJar", jar, "-ReleaseSource", cache.parent / "alexs-mobs-1.22.9-src",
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
                   "-ReleaseSource", cache.parent / "smallships-2.0.2-src", *to)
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

        def add(name, data=None):
            if name in carried or name in added or (data is None and name not in art):
                return
            added[name] = art[name].read(name) if data is None else data
            if name.endswith((".json", ".mtl")):
                pending.append((name, added[name]))
            if name.endswith(".png"):
                add(name + ".mcmeta")

        # shortcut: finds paths a library stores whole, not ones it builds at run time; those need a release packer.
        code = b"\0".join(data for name, data in carried.items() if name.endswith((".dll", ".so", ".dylib")))
        named = "\n".join(set(re.findall(r"[a-z0-9_.-]+/[a-z0-9_./-]+", code.decode("latin-1"))))
        for name in art:
            if name.count("/") < 4:  # a pack file, or a name too short to look for
                continue
            _, _, kind, path = name.split("/", 3)
            if kind in {"models", "textures", "sounds"} and path.rsplit(".", 1)[0] in named:
                add(name)
        # Only the events in a port's own catalogue, or players download every recording.
        for catalogue in [name for name in carried if name.endswith("/moddedmc/local_sounds.json")]:
            table = f"assets/{catalogue.split('/')[1]}/sounds.json"
            own = json.loads(carried.get(table, b"{}"))
            released = json.loads(art[table].read(table)) if table in art else {}
            events, wanted = {}, list(json.loads(carried[catalogue]))
            while wanted:
                event = wanted.pop().split(":")[-1]
                definition = own.get(event) or released.get(event)
                if not definition or event in events:
                    continue
                events[event] = definition
                for sound in definition.get("sounds", []):
                    name = sound if isinstance(sound, str) else sound["name"]
                    if isinstance(sound, dict) and sound.get("type") == "event":
                        wanted.append(name)
                    else:
                        namespace, _, path = name.rpartition(":")
                        add(f"assets/{namespace or 'minecraft'}/sounds/{path}.ogg")
            missing = {event: definition for event, definition in events.items() if event not in own}
            if missing:
                encoded = json.dumps({**own, **missing}).encode()
                if len(encoded) > ASSET_LIMIT:
                    raise ValueError(f"{table} exceeds the package asset limit")
                if table in carried:
                    replacements[table] = encoded
                else:
                    add(table, encoded)
        pending += [(name, data) for name, data in carried.items()
                    if name.startswith("assets/") and name.endswith((".json", ".mtl"))]
        while pending:
            name, data = pending.pop()
            for namespace, path in REFERENCE.findall(data.decode("utf-8", "replace")):
                for space in [namespace] if namespace else [name.split("/")[1], "minecraft"]:
                    add(f"assets/{space}/{path}")
                    for kind, suffix in KINDS:
                        add(f"assets/{space}/{kind}/{path}")
                        add(f"assets/{space}/{kind}/{path}{suffix}")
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
    missing = sorted({name for crate in crates for name in JARS.get(crate, []) + EXTRA.get(crate, [])
                      if not (cache / name).is_file()})
    if missing:
        sys.exit(f"Missing in {cache}:\n  " + "\n  ".join(missing))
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
