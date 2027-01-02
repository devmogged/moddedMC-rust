"""Convert the three 2.2.4 templates with ordinary custom mob spawners."""

from contextlib import contextmanager
import gzip
import hashlib
import json
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from port_jar import Release


# Only these exact templates in the verified release have custom SpawnData.
# No custom SpawnPotentials entries are present. The pyramid's two Husk
# spawners and unrelated occurrences of each entity ID must remain untouched.
TARGETS = {
    "data/legendary_monsters/structure/ancient_stronghold.nbt": ("spiky_bug", 3),
    "data/legendary_monsters/structure/ancient_tower_remains.nbt": ("chorusling", 3),
    "data/legendary_monsters/structure/ruined_pyramid.nbt": ("bomber", 2),
}


def native_spawners(raw, kind, carrier, count):
    """Match a complete typed SpawnData compound, including both end tags."""
    def text(value):
        encoded = value.encode("ascii")
        return struct.pack(">H", len(encoded)) + encoded

    target = b"\x0a" + text("SpawnData") + b"\x0a" + text("entity") + b"\x08" + text("id")
    before = target + text(kind) + b"\0\0"
    after = target + text(carrier) + b"\x08" + text("pumpkin:custom_spawn_kind") + text(kind) + b"\0\0"
    nbt = gzip.decompress(raw)
    if nbt.count(before) != count:
        raise ValueError(f"Unexpected 2.2.4 SpawnData count for {kind}")
    return gzip.compress(nbt.replace(before, after), mtime=0)


def checked_carriers(port, digest):
    lock = json.loads((port / "module-lock.json").read_bytes())
    module = lock["modules"]["entity"]
    rules = (port / "entity-rules.json").read_bytes()
    if (lock["sha256"] != digest
            or hashlib.sha256(rules).hexdigest() != module["rules"]["entity-rules.json"]
            or hashlib.sha256((port / "src/release_entities.rs").read_bytes()).hexdigest() != module["sha256"]):
        raise ValueError("Legendary Monsters carrier registrations differ from the pinned release")
    return {kind: row["carrier"] for kind, row in json.loads(rules).items()}


@contextmanager
def native_structure_data(source, port, parent):
    """Admit and package the same converted data through the normal structure checks."""
    if not any(("other", name) in source.hashes for name in TARGETS):
        yield source
        return

    carriers = checked_carriers(port, source.sha256)
    with TemporaryDirectory(prefix=".legendary-data-", dir=parent) as temp:
        data = Path(temp) / "data.zip"
        # Preserve original data overrides for the importer's dependency checks.
        # Keep the release receipt separate from this private derived data pack.
        with source.source_path.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != source.sha256:
                raise ValueError("Release changed before structure conversion")
            stream.seek(0)
            with ZipFile(stream) as archive, ZipFile(data, "x") as output:
                for entry in archive.infolist():
                    name = entry.filename
                    if not name.startswith("data/") or entry.is_dir():
                        continue
                    raw = archive.read(entry)
                    if name in TARGETS:
                        mob, count = TARGETS[name]
                        kind = "legendary_monsters:" + mob
                        raw = native_spawners(raw, kind, carriers[kind], count)
                    output.writestr(name, raw)
            stream.seek(0)
            if hashlib.file_digest(stream, "sha256").hexdigest() != source.sha256:
                raise ValueError("Release changed during structure conversion")
        yield Release(data, normalize=False)
