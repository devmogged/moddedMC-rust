"""Compare the exact paired 26.3 Creative visibility fixture pack receipts.

Decode the untrusted stack framing and the ItemModel (component 10) using the
pinned engine's item_stack_seralizer.rs and generated data_component.rs. Other
component payloads stay opaque; surviving full stack bytes must be identical.
This is a pack/wire receipt, not a physical Creative screen observation.
"""
from __future__ import annotations

import argparse
import io
import re
import zipfile
from pathlib import Path

CATALOG = "assets/moddedmc/moddedmc/creative-v1.bin"
MAX_BYTES = 512 * 1024
MAX_ENTRIES = 4096
ITEM_MODEL = 10
CUSTOM_DATA = 0

SYNTHETIC = "abi_creative_visibility:"
ALEX = "alexsmobs:"
ALEX_HIDDEN = [
    *(f"dimensional_carver_shard_{index}" for index in range(11)),
    "falconry_glove_inventory",
    "falconry_glove_hand",
    "tab_icon",
]
HIDDEN = {SYNTHETIC + "hidden", *(ALEX + name for name in ALEX_HIDDEN)}
EXPECTED_OLD = [
    (SYNTHETIC + "visible", False),
    (SYNTHETIC + "hidden", False),
    (SYNTHETIC + "hidden", True),
    (SYNTHETIC + "visible", True),
    (ALEX + "dimensional_carver", False),
    *((ALEX + name, False) for name in ALEX_HIDDEN),
    (ALEX + ALEX_HIDDEN[0], True),
    (ALEX + "falconry_glove", False),
    (ALEX + "animal_dictionary", False),
    (ALEX + "falconry_glove", True),
]
EXPECTED_NEW = [entry for entry in EXPECTED_OLD if entry[0] not in HIDDEN]
ITEM_MODELS = {model for model, _ in EXPECTED_OLD}


def exact(stream: io.BytesIO, length: int) -> bytes:
    value = stream.read(length)
    if len(value) != length:
        raise ValueError("truncated Creative catalog")
    return value


def varint(stream: io.BytesIO) -> int:
    value = 0
    for index in range(5):
        byte = exact(stream, 1)[0]
        if index == 4 and byte > 7:
            raise ValueError("invalid nonnegative signed VarInt")
        value |= (byte & 127) << (index * 7)
        if not byte & 128:
            if index and byte == 0:
                raise ValueError("noncanonical VarInt")
            return value
    raise ValueError("unterminated VarInt")


def model_component(components: dict[int, bytes]) -> str:
    if ITEM_MODEL not in components:
        raise ValueError("missing logical item model")
    stream = io.BytesIO(components[ITEM_MODEL])
    length = varint(stream)
    model = exact(stream, length).decode("utf-8")
    if stream.read(1) or not re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", model):
        raise ValueError("invalid logical item model")
    return model


def read_stack(payload: bytes) -> tuple[str, bool, bytes]:
    stream = io.BytesIO(payload)
    count, carrier = varint(stream), varint(stream)
    added, removed = varint(stream), varint(stream)
    if count != 1 or not carrier or added + removed > 256:
        raise ValueError("invalid Creative item stack header")
    components: dict[int, bytes] = {}
    for _ in range(added):
        component = varint(stream)
        length = varint(stream)
        if component > 255 or component in components or length > MAX_BYTES:
            raise ValueError("invalid or duplicate component")
        components[component] = exact(stream, length)
    removals = set()
    for _ in range(removed):
        component = varint(stream)
        if component > 255 or component in components or component in removals:
            raise ValueError("conflicting component removal")
        removals.add(component)
    if ITEM_MODEL in removals or stream.read(1):
        raise ValueError("invalid Creative stack boundary")
    return model_component(components), CUSTOM_DATA in components, payload


def decode(data: bytes) -> list[tuple[str, bool, bytes]]:
    if len(data) > MAX_BYTES:
        raise ValueError("oversized Creative catalog")
    stream = io.BytesIO(data)
    count = varint(stream)
    if not 1 <= count <= MAX_ENTRIES:
        raise ValueError("invalid Creative catalog count")
    entries = []
    for _ in range(count):
        length = varint(stream)
        if not 1 <= length <= MAX_BYTES:
            raise ValueError("invalid Creative catalog entry length")
        entries.append(read_stack(exact(stream, length)))
    if stream.read(1):
        raise ValueError("trailing Creative catalog bytes")
    return entries


def selected_bytes(pack: zipfile.ZipFile, path: str, bound: int) -> bytes:
    info = pack.getinfo(path)
    if info.file_size > bound or info.is_dir():
        raise ValueError(f"invalid bounded pack member: {path}")
    with pack.open(info) as member:
        data = member.read(bound + 1)
    if len(data) != info.file_size or len(data) > bound:
        raise ValueError(f"changed pack member: {path}")
    return data


def read_pack(path: Path) -> tuple[list[tuple[str, bool, bytes]], dict[str, bytes]]:
    with zipfile.ZipFile(path) as pack:
        names = pack.namelist()
        if len(names) != len(set(names)):
            raise ValueError("duplicate resource-pack members")
        entries = decode(selected_bytes(pack, CATALOG, MAX_BYTES))
        models = {}
        for item in sorted(ITEM_MODELS):
            namespace, path = item.split(":", 1)
            name = f"assets/{namespace}/items/{path}.json"
            models[item] = selected_bytes(pack, name, 1024 * 1024)
        return entries, models


def verify_pair(old: Path, new: Path) -> None:
    old_entries, old_models = read_pack(old)
    new_entries, new_models = read_pack(new)
    if [(model, variant) for model, variant, _ in old_entries] != EXPECTED_OLD:
        raise ValueError("legacy catalog did not contain the exact deliberately listed controls")
    if [(model, variant) for model, variant, _ in new_entries] != EXPECTED_NEW:
        raise ValueError("new catalog did not retain exactly the visible controls")
    if [entry for entry in old_entries if entry[0] not in HIDDEN] != new_entries:
        raise ValueError("a surviving visible stack changed on the wire")
    if old_models != new_models:
        raise ValueError("registered item model bytes changed")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    args = parser.parse_args()
    verify_pair(args.old, args.new)
    print(
        f"Creative visibility: {len(EXPECTED_OLD)} -> {len(EXPECTED_NEW)} entries, "
        f"{len(HIDDEN)} hidden IDs, {len(ITEM_MODELS)} retained item models"
    )


if __name__ == "__main__":
    main()
