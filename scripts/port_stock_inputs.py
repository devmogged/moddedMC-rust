"""Verify the stock client's pinned 26.3 Loom files without starting Gradle."""

import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

from port_jar import safe_path

LOOM = Path("caches/fabric-loom")
CLIENT = ("26.3/minecraft-client.jar", 41483720, "e877b6a07acd633fb3bb475002175cec036e7b87")
INDEX = ("assets/indexes/26.3-34.json", 597235, "0b9be8fc031e484f62c8f5604f7cb04b61e48cbd")
DIST = Path("wrapper/dists/gradle-9.9.1-bin/3ls9ph24bttoftw55f7whsyo0")


def inspect(home, destination=None):
    """Only the trusted index determines object paths. Never traverse a user's Gradle tree."""
    source = safe_path(home.absolute(), directory=True) / LOOM
    missing, changed = [], []

    def check(name, size, digest):
        path = safe_path(source / name)
        if not path.exists():
            missing.append(name)
            return
        if path.stat().st_size != size:
            changed.append(name)
            return
        with path.open("rb") as stream:
            data = stream.read(size + 1)
        if len(data) != size or hashlib.sha1(data).hexdigest() != digest:
            changed.append(name)
            return
        if destination:
            target = destination / LOOM / name
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as stream:
                stream.write(data)
        return data

    index = check(*INDEX)
    client = check(*CLIENT) is not None
    verified, expected = 0, None
    if index is not None:
        objects = {entry["hash"]: entry["size"] for entry in json.loads(index)["objects"].values()}
        expected = len(objects)
        for digest, size in objects.items():
            if not re.fullmatch("[0-9a-f]{40}", digest):
                raise ValueError("invalid stock object digest")
            if check(f"assets/objects/{digest[:2]}/{digest}", size, digest) is not None:
                verified += 1
    return dict(client_verified=client, index_verified=index is not None,
                objects_verified=verified, objects_expected=expected,
                missing=len(missing), changed=len(changed), missing_sample=missing[:3], changed_sample=changed[:3])


def verify(home):
    report = inspect(home)
    if report["missing"] or report["changed"]:
        raise ValueError(f"stock game inputs incomplete ({report['missing']} missing, {report['changed']} changed). "
                         "Run mmc_port.py stock-inputs --gradle-home HOME before building.")
    return report


def stage(home, output):
    """Publish only verified game files to a fresh private staging directory."""
    output = safe_path(output.absolute(), directory=True)
    if output.exists() or output.is_relative_to(home.resolve()):
        raise ValueError("choose a new private directory outside the source Gradle home")
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        target = Path(tmp)
        if any((parent / ".git").exists() for parent in output.parents):
            # A rule for the final directory alone leaves the temporary copy visible to git add.
            for path in (output, target):
                ignored = subprocess.run(["git", "-C", str(output.parent), "check-ignore", "-q", "--", path.name + "/"])
                if ignored.returncode:
                    raise ValueError("choose a parent under ignored storage or outside a checkout")
        report = inspect(home, target)
        if report["missing"] or report["changed"]:
            raise ValueError("stock game inputs incomplete, no files published")
        target.rename(output)
    return report


def wrapper_present(home):
    return all(safe_path(home / DIST / name).is_file() for name in (
        "gradle-9.9.1-bin.zip.ok", "gradle-9.9.1/lib/gradle-launcher-9.9.1.jar"))
