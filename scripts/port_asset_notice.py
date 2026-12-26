"""Verify the source notice in a native mod or its generated client resource ZIP."""

from collections import Counter


def verify(archive, mod_id, expected, *, served):
    """Use the exact namespace and the same collision slots as the serving host."""
    if not expected:
        raise ValueError("empty source notice")
    counts = Counter(archive.namelist())
    prefix = f"assets/{mod_id}/moddedmc/notices/license"
    slot = 0
    while True:
        name = ("LICENSE.md" if not served else
                f"{prefix}.txt" if slot == 0 else f"{prefix}-{slot}.txt")
        if counts[name] == 0:
            raise ValueError(f"missing exact source notice for {mod_id}: {name}")
        if counts[name] != 1:
            raise ValueError(f"duplicate notice: {name}")
        entry = archive.getinfo(name)
        if entry.orig_filename != entry.filename:
            raise ValueError(f"noncanonical notice path: {name}")
        if entry.file_size == len(expected) and archive.read(entry) == expected:
            return name
        if not served:
            raise ValueError(f"wrong source notice bytes: {name}")
        slot += 1
