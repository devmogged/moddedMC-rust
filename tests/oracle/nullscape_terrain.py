"""Stage the licensed Nullscape pin locally and check successful, retained scenario runs.

    python scripts/port_intake.py kH65SjXk --fetch --out cache/nullscape/pin26-4
    python tests/oracle/nullscape_terrain.py stage
    pwsh scripts/scenario.ps1 -Scenario tests/oracle/nullscape-terrain.txt -Seed 12345 -RunDir run/nullscape-native -Keep -FailFast -NoCache
    python tests/oracle/nullscape_terrain.py check run/nullscape-native [run/nullscape-java]

Use new directories and 26.4.1 on both sides. This reader never launches a server.
Pass a Java reference only after an independently authorized, successful run.
For the wider test, use Anvil/ZLib on native and run nullscape_saved.py
on both stopped worlds. A green probe report does not mean the surrounding
chunks or cross-border decorations match.

For both eastern 5x5 grids, generate an extended fixture before the two runs:
    python tests/oracle/nullscape_terrain.py east-fixture cache/nullscape-east.txt
Use that scenario on both sides, then run nullscape_saved.py --east.
"""
import argparse
import hashlib
import io
import re
import tempfile
import tomllib
import zipfile
from pathlib import Path

from nullscape_seed import SEED

ROOT = Path(__file__).resolve().parents[2]
SHA512 = ("dbd01225f0e5a9430bff4ca9b3271a5cf6a5b6282c8fa68e4888c7cfe003eda1"
          "b5fbab2efe3819c3ccbf57d3a590c06b229ac28ed7c2b0cc609255b92a8616c0")
SITES = ("central", "east", "west", "north")
CUSTOM = ("shadowlands", "infestation", "crystal_peaks", "void_barrens")
BIOMES = ("the_end", "end_highlands", "small_end_islands", *CUSTOM)
HEIGHTS = (32, 64, 96, 128, 160, 224, 288, 320)


def pinned_pack():
    path = ROOT / "cache/port-jars/updates" / f"{SHA512}.zip"
    with path.open("rb") as source:
        data = source.read(256277)
    if len(data) != 256276 or hashlib.sha512(data).hexdigest() != SHA512:
        raise ValueError("not an unmodified kH65SjXk ZIP")
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        return {f.filename: archive.read(f) for f in archive.infolist() if not f.is_dir()}


def verify(folder, pack):
    if folder.is_symlink():
        raise ValueError(f"unexpected link: {folder}")
    files = set()
    for path in folder.rglob("*"):
        name = path.relative_to(folder).as_posix()
        if path.is_symlink():
            raise ValueError(f"unexpected link: {path}")
        if not path.is_dir():
            if name not in pack or path.stat().st_size != len(pack[name]) or path.read_bytes() != pack[name]:
                raise ValueError(f"unexpected or modified pack file: {path}")
            files.add(name)
    if files != pack.keys():
        raise ValueError(f"incomplete pack in {folder}: missing {len(pack) - len(files)} files")


def stage(folder, pack):
    if folder.resolve() != folder:
        raise ValueError(f"refusing linked cache path: {folder}")
    if not folder.exists():
        folder.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=folder.parent) as tmp:
            for name, content in pack.items():
                path = Path(tmp) / "pack" / name
                if not path.resolve().is_relative_to(Path(tmp) / "pack"):
                    raise ValueError(f"invalid archive path: {name}")
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(content)
            (Path(tmp) / "pack").rename(folder)
    verify(folder, pack)


def east_fixture():
    """Add the eastern tickets after the four original sites load on each sampled boot."""
    base = Path(__file__).with_name("nullscape-terrain.txt").read_text(encoding="utf-8")
    lines = []
    inserted = 0
    for line in base.splitlines():
        lines.append(line)
        if line.startswith("await-cmd 180 Test passed && execute in minecraft:the_end if loaded 8 "):
            lines.append("cmd execute in minecraft:the_end run forceload add 1920 -304 1984 -240")
            lines.append("await-cmd 180 Test passed && execute in minecraft:the_end"
                         " if loaded 1920 64 -304 if loaded 1984 64 -304"
                         " if loaded 1920 64 -240 if loaded 1984 64 -240")
            inserted += 1
    if inserted != 2:
        raise ValueError("expected two terrain load checks")
    return "\n".join(lines) + "\n"


def probe_values(lines, scenario):
    values = {}
    for line in lines:
        if not line.startswith("[probe]"):
            continue
        match = re.fullmatch(r"\[probe\] (\w+)=([01])", line)
        if not match or match[1] in values:
            raise ValueError(f"invalid or duplicate probe: {line}")
        values[match[1]] = int(match[2])
    fixture = Path(__file__).with_name(scenario).read_text(encoding="utf-8")
    expected = re.findall(r"^probe (\w+) ", fixture, re.MULTILINE)
    if len(expected) != len(values) or set(expected) != values.keys():
        raise ValueError(f"missing or extra probes: {sorted(set(expected) ^ values.keys())}")
    return values


def parse(lines):
    values = probe_values(lines, "nullscape-terrain.txt")
    custom = False
    terrain = False
    for site in SITES:
        found = [b for b in BIOMES if values[f"{site}_biome_{b}"]]
        if len(found) != 1:
            raise ValueError(f"{site}: expected exactly one biome, got {found}")
        custom |= found[0] in CUSTOM
        if not values[f"{site}_air_320"]:
            raise ValueError(f"{site}: missing high-air control in the 384-block End")
        if values[f"{site}_air_64"] != values[f"{site}_restart_air_64"]:
            raise ValueError(f"{site}: air check changed on restart at Y=64")
        for y in (64, 96):
            if values[f"{site}_stone_{y}"] and values[f"{site}_air_{y}"]:
                raise ValueError(f"{site}: End Stone and air at Y={y}")
        terrain |= any(not values[f"{site}_air_{y}"] for y in HEIGHTS)
    if not custom or not terrain:
        raise ValueError("inconclusive: need a Nullscape biome and a non-air sample")
    return values


def check_phases(lines, *, java):
    """Require the actual list response on both observed boots, not a path in a warning."""
    version = (r"Starting minecraft server version 26\.4\.1$" if java else
               r"Starting Pumpkin \S+\+26\.4\.1-\S+ Java Minecraft \(Protocol 779\)")
    enabled = ({"[vanilla (built-in)], [file/nullscape (world)]"} if java else
               {"[vanilla], [file/nullscape]", "[vanilla], [pumpkin-unit-test], [file/nullscape]"})
    boots = 0
    lists = []
    for line in lines:
        # Pumpkin can regenerate a chunk after a read failure and answer the same probes.
        if not java and re.search(r"Failed to load chunk \(-?\d+, -?\d+\) from disk", line):
            raise ValueError(f"cannot verify saved terrain: {line}")
        if re.search(version, line):
            boots += 1
        match = re.search(r"There are (\d+) data pack\(s\) enabled: (.+)$", line)
        if match:
            if match[2] not in enabled or int(match[1]) != len(match[2].split(", ")):
                raise ValueError(f"unexpected enabled data packs: {line}")
            lists.append(boots)
        if line.startswith("[probe] "):
            expected = 3 if "_restart_" in line else 2
            if boots != expected or lists != list(range(2, expected + 1)):
                raise ValueError(f"unverified Nullscape activation before {line}")
    if boots != 3 or lists != [2, 3]:
        raise ValueError("expected three 26.4.1 starts with Nullscape enabled on both sampled boots")


def read_run(run, pack, *, java, parse_probes=parse):
    packs = run / "world/datapacks"
    if {p.name for p in packs.iterdir()} != {"nullscape"} or any((run / "mods").glob("*")):
        raise ValueError(f"{run}: expected only Nullscape")
    verify(packs / "nullscape", pack)
    native_config = run / "pumpkin.toml"
    java_config = run / "server.properties"
    if java:
        seeds = re.findall(r"^level-seed=(.*)$", java_config.read_text(encoding="utf-8-sig"), re.MULTILINE)
        valid = not native_config.exists() and seeds == [str(SEED)]
    else:
        config = tomllib.loads(native_config.read_text(encoding="utf-8-sig"))
        valid = not java_config.exists() and str(config.get("seed")) == str(SEED)
    if not valid:
        raise ValueError(f"{run}: ambiguous server or wrong seed")
    lines = (run / "scenario.log").read_text(encoding="utf-8-sig").splitlines()
    check_phases(lines, java=java)
    return parse_probes(lines)


def compare(native, java):
    mismatches = [f"{k}: native={v}, java={java[k]}" for k, v in native.items() if v != java[k]]
    if mismatches:
        raise ValueError("differing probes:\n" + "\n".join(mismatches))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    actions = parser.add_subparsers(required=True, dest="action")
    actions.add_parser("stage")
    actions.add_parser("east-fixture").add_argument("output", type=Path)
    check = actions.add_parser("check")
    check.add_argument("native", type=Path)
    check.add_argument("java", type=Path, nargs="?")
    args = parser.parse_args()
    if args.action == "east-fixture":
        fixture = east_fixture()
        with args.output.open("x", encoding="utf-8", newline="\n") as out:
            out.write(fixture)
        return
    pack = pinned_pack()
    if args.action == "stage":
        stage(ROOT / "cache/nullscape/pack-26-4", pack)
        print(f"Verified {len(pack)} files against Nullscape kH65SjXk")
        return
    values = read_run(args.native, pack, java=False)
    if args.java is None:
        print(f"Validated {len(values)} native probes; no Java comparison")
        return
    compare(values, read_run(args.java, pack, java=True))
    print(f"All {len(values)} sampled observations match Java; not whole-world parity")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as exc:
        raise SystemExit(str(exc)) from exc
