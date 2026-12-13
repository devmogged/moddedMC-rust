"""Prepare the pinned, local-only 26.1.2 NeoForge oracle for the Windows client harness."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from urllib.request import urlopen


PROJECT = Path(__file__).resolve().parent
ROOT = PROJECT.parents[1]
CACHE = ROOT / "cache/ek-reference"
VERSION = "26.1.2.130"
INSTALLER_SHA256 = "69f726f2cb88755cb2a3d1dfb1cd36639594e511af00e5e242ed79122a29723f"


def verify(data, expected, name):
    if hashlib.sha256(data).hexdigest() != expected:
        raise SystemExit(f"Unexpected SHA-256 for {name}")


def download(path, url, expected):
    if path.exists():
        verify(path.read_bytes(), expected, path)
        return
    with urlopen(url, timeout=120) as response:
        data = response.read()
    verify(data, expected, path)
    path.write_bytes(data)


def prepare_mods(release):
    mods = CACHE / "mods"
    mods.mkdir(parents=True, exist_ok=True)
    manifest = json.loads((PROJECT / "epic-knights.json").read_bytes())
    for mod_id, entry in manifest.items():
        path = mods / entry["file"]
        if mod_id == "magistuarmory":
            data = release.read_bytes()
            verify(data, entry["sha256"], release)
            if release.resolve() != path.resolve():
                path.write_bytes(data)
        else:
            url = f"https://cdn.modrinth.com/data/{entry['modrinth']}/{path.name}"
            download(path, url, entry["sha256"])
    # Absolute paths avoid directory symlinks, which require special Windows privileges.
    return ";".join(f"{key}%%{(mods / value['file']).as_posix()}" for key, value in manifest.items())


def prepare_server(java, mod_paths):
    server = CACHE / "server-install"
    server.mkdir(exist_ok=True)
    installer = CACHE / f"neoforge-{VERSION}-installer.jar"
    url = f"https://maven.neoforged.net/releases/net/neoforged/neoforge/{VERSION}/{installer.name}"
    download(installer, url, INSTALLER_SHA256)
    subprocess.run([java, "-Djava.awt.headless=true", "-jar", installer, "--installServer", server],
                   cwd=server, check=True)
    libs = server / "libraries"
    source = libs / f"net/neoforged/neoforge/{VERSION}/win_args.txt"
    args = CACHE / "dedicated.txt"
    lines = []
    for line in source.read_text(encoding="utf-8").splitlines():
        if line == "-DlibraryDirectory=libraries":
            line = f'"-DlibraryDirectory={libs.as_posix()}"'
        elif line.startswith("libraries/"):
            line = '"' + line.replace("libraries/", libs.as_posix() + "/") + '"'
        lines.append(line)
    args.write_text("\n".join(lines) + "\n", encoding="utf-8")
    descriptor = {"minecraft": "26.1.2", "java": java.as_posix(),
                  "args": ["-Xmx2G", "-Dfml.modFolders=" + mod_paths, "@" + args.as_posix()]}
    (CACHE / "oracle.json").write_text(json.dumps(descriptor, indent=2), encoding="utf-8")


def prepare_scenes():
    """Use identical commands and timing, translating only the platform-specific checks."""
    tests = CACHE / "tests"
    tests.mkdir(exist_ok=True)
    # 10.18 logs these seven distinct asset warnings before or during login.
    # Compare the full set on the original. The native tests still require none.
    warnings = [
        "Missing sprite: antiquelegacy:textures/entity/bronze_republic_scutum_pattern.png",
        "Missing sprite: antiquelegacy:textures/entity/bronze_republic_scutum_nopattern.png",
        "Missing textures in model magistuarmory:item/dark_plackart_decoration: magistuarmoryaddon:item/dark_plackart_decoration",
        "Missing texture references in model magistuarmory:item/club: particle",
        "Missing texture references in model magistuarmory:item/standard: particle",
        "Missing texture references in model magistuarmory:item/barbedclub: particle",
        "Missing item model for location magistuarmory:cat_ears_decoration",
    ]
    (tests / "mobs_equipment.json5").write_text(json.dumps({"equipments": [
        "minecraft:zombie minecraft:overworld 1.0 magistuarmory:armet magistuarmory:iron_pike"
    ]}) + "\n", encoding="utf-8")
    for scene in ("shield-profile", "shield-response", "equipment-presentation", "lance-presentation", "mob-equipment",
                  "pavise-presentation", "ranged-presentation", "inventory-presentation"):
        source = ROOT / "tests/client" / f"epic-knights-{scene}.txt"
        lines = []
        for line in source.read_text(encoding="utf-8").splitlines():
            if line.startswith(("client wait_resource_pack ", "client assert_item_context ")):
                # The original registers actual items and doesn't need a server pack or carrier models.
                continue
            if line == "config-file fixtures/epic-knights/mobs_equipment.txt epic-knights/mobs_equipment.txt":
                line = "config-file mobs_equipment.json5 epicknights/mobs_equipment.json5"
            if 'minecraft:custom_data={"magistuarmory:armor_decoration":' in line:
                line = line.replace('minecraft:custom_data={"magistuarmory:armor_decoration":',
                                    'magistuarmory:armor_decoration=').replace('}]}}]', '}]}]')
            if scene == "lance-presentation":
                line = line.replace('"minecraft:custom_model_data".flags[0]', '"magistuarmory:raised"')
                line = line.replace('expect following entity data: 1b$', 'expect following entity data: 1$')
            if line == "client assert_no_render_errors":
                line = "client assert_render_diagnostics " + json.dumps({"warnings": warnings})
            lines.append(line)
            if scene == "equipment-presentation" and line == "client join":
                lines.append('client item_catalog {"namespace":"magistuarmory"}')
                lines.append('client assert_result {"pointer":"/count","equals":461}')
        (tests / source.name).write_text("\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: python prepare-epic-knights.py <epic-knights-26.1.2-neoforge-10.18.jar>")
    java = Path(os.environ["JAVA_HOME"]) / "bin/java.exe"
    prepare_server(java, prepare_mods(Path(sys.argv[1])))
    prepare_scenes()
    subprocess.run([java, "-classpath", ROOT / "companion/gradle/wrapper/gradle-wrapper.jar",
                    "org.gradle.wrapper.GradleWrapperMain", "-p", PROJECT, "--project-cache-dir",
                    ROOT / "cache/neo-26.1-testkit/project-cache", "--no-daemon", "--console=plain",
                    "--max-workers", "4", "classes", "prepareClientRun"], cwd=ROOT, check=True)
    print("Prepared", CACHE / "oracle.json")
