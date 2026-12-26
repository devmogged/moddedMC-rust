"""Check the generated/served metadata from the same fixture on the old and new hosts."""
import argparse
import hashlib
import json
from pathlib import Path
from zipfile import ZipFile

LEGACY = "assets/moddedmc/moddedmc/item_gauges.json"
ENERGY = "assets/moddedmc/moddedmc/item_energy_gauges.json"
PREFIX = "abi_item_energy:"
KEY = PREFIX + "charge"
MAX_ENTRY = 1_048_576
MODELS = [f"assets/abi_item_energy/items/{name}.json"
          for name in ("long", "max", "legacy", "disabled")]


def read_exact(archive, name, *, optional=False):
    selected = [row for row in archive.infolist() if row.filename == name]
    if optional and not selected:
        return None
    if len(selected) != 1 or not 0 < selected[0].file_size <= MAX_ENTRY:
        raise ValueError(f"invalid or duplicate pack member: {name}")
    with archive.open(selected[0]) as reader:
        value = reader.read(MAX_ENTRY + 1)
    if len(value) != selected[0].file_size:
        raise ValueError(f"invalid member size: {name}")
    return value


def pairs(rows):
    result = {}
    for key, value in rows:
        if key in result:
            raise ValueError(f"duplicate JSON key: {key}")
        result[key] = value
    return result


def catalog(raw):
    return json.loads(raw, object_pairs_hook=pairs)


def check(old, new):
    expected_legacy = {PREFIX + "legacy": {
        "data_key": KEY, "capacity": 100, "bar_color": 0x123456,
        "text_color": 0xffffff, "unit": "FE",
    }}
    expected_energy = {
        PREFIX + "long": {"data_key": KEY, "capacity": 9_000_000_000, "tooltip_key": ""},
        PREFIX + "max": {"data_key": KEY, "capacity": 9_223_372_036_854_775_807, "tooltip_key": ""},
    }
    with ZipFile(old) as before, ZipFile(new) as after:
        a = read_exact(before, LEGACY)
        b = read_exact(after, LEGACY)
        if a != b or catalog(b) != expected_legacy:
            raise ValueError("the preexisting compact gauge changed")
        if read_exact(before, ENERGY, optional=True) is not None:
            raise ValueError("old host unexpectedly published the new catalog")
        raw = read_exact(after, ENERGY)
        if catalog(raw) != expected_energy:
            raise ValueError("new long-capacity profile or absence control differs")
        if any(type(row["capacity"]) is not int for row in catalog(raw).values()):
            raise ValueError("capacity lost its exact integral precision")
        for model in MODELS:
            if read_exact(before, model) != read_exact(after, model):
                raise ValueError(f"preexisting item model changed: {model}")
    print("Exact compact metadata unchanged; two integral long profiles; disabled absent; four unchanged item models")
    for pack in (old, new):
        with pack.open("rb") as source:
            print(f"{pack.name}: {pack.stat().st_size} bytes sha256={hashlib.file_digest(source, 'sha256').hexdigest()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    args = parser.parse_args()
    check(args.old, args.new)


if __name__ == "__main__":
    main()
