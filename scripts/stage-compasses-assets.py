"""Stage authorized release art; the native host supplies the compass angle."""
import argparse
import json
from pathlib import Path
from tempfile import NamedTemporaryFile
from zipfile import ZIP_DEFLATED, ZipFile


def stage(nature: Path, explorer: Path, output: Path) -> None:
    if output.resolve() in {nature.resolve(), explorer.resolve()}:
        raise ValueError("Output must differ from the compass input JARs")
    output.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=output.parent, prefix=".compass-stage-", suffix=".tmp",
                            delete=False) as staged:
        temporary = Path(staged.name)
    try:
        write_pack(nature, explorer, temporary)
        temporary.replace(output)
    finally:
        temporary.unlink(missing_ok=True)


def write_pack(nature: Path, explorer: Path, output: Path) -> None:
    with ZipFile(output, "w", ZIP_DEFLATED) as pack:
        for namespace, release in (
            ("naturescompass", nature),
            ("explorerscompass", explorer),
        ):
            prefix = f"assets/{namespace}/"
            with ZipFile(release) as jar:
                original = json.loads(jar.read(f"{prefix}items/{namespace}.json"))["model"]
                entries = original["entries"]
                expected = [
                    f"{namespace}:item/{namespace}_{(step + 16) % 32:02}"
                    for step in range(33)
                ]
                if (
                    original["property"] != f"{namespace}:angle"
                    or original["scale"] != 32
                    or [entry["model"]["model"] for entry in entries] != expected
                    or [entry["threshold"] for entry in entries]
                    != [0] + [step - 0.5 for step in range(1, 33)]
                ):
                    raise ValueError(f"Unexpected compass item definition in {release}")
                for frame in range(32):
                    for path in (
                        f"{prefix}models/item/{namespace}_{frame:02}.json",
                        f"{prefix}textures/item/{namespace}_{frame:02}.png",
                    ):
                        pack.writestr(path, jar.read(path))
                for path in sorted(jar.namelist()):
                    if path.startswith(f"{prefix}lang/") and path.endswith(".json"):
                        pack.writestr(path, jar.read(path))
                def dispatch(target):
                    return {
                        "type": "minecraft:range_dispatch",
                        "property": "minecraft:compass",
                        "target": target,
                        "scale": original["scale"],
                        "entries": entries,
                    }
                descriptor = {"model": {
                    "type": "minecraft:condition",
                    "property": "minecraft:has_component",
                    "component": "minecraft:lodestone_tracker",
                    "on_true": dispatch("lodestone"),
                    "on_false": dispatch("spawn"),
                }}
                pack.writestr(
                    f"{prefix}moddedmc/item_definitions/{namespace}.json",
                    json.dumps(descriptor, separators=(",", ":")),
                )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("nature", type=Path)
    parser.add_argument("explorer", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--authorized", action="store_true", required=True)
    args = parser.parse_args()
    stage(args.nature, args.explorer, args.output)
