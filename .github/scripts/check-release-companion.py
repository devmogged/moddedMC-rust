"""Check the required packaged Companion entries without extracting or executing the JAR."""

import json
import sys
import zipfile
import zlib


ENTRYPOINT = "dev.moddedmc.companion.Companion"


def read_required(archive, name, limit):
    matches = [member for member in archive.infolist() if member.filename == name]
    if len(matches) != 1 or matches[0].is_dir():
        raise ValueError(f"expected one regular JAR entry: {name}")
    entry = matches[0]
    if not 0 < entry.file_size <= limit:
        raise ValueError(f"invalid JAR entry size: {name}")
    return archive.read(entry)


def check_jar(filename):
    with zipfile.ZipFile(filename) as archive:
        manifest = json.loads(read_required(archive, "fabric.mod.json", 64 * 1024).decode("utf-8"))
        if (not isinstance(manifest, dict)
                or type(manifest.get("schemaVersion")) is not int or manifest["schemaVersion"] != 1
                or manifest.get("id") != "moddedmc-companion"
                or manifest.get("environment") != "client"):
            raise ValueError("expected the Companion Fabric client manifest")
        version = manifest.get("version")
        if not isinstance(version, str) or not version.strip() or version.startswith("${"):
            raise ValueError("expected the built Companion version, not a source template")
        entrypoints = manifest.get("entrypoints")
        clients = entrypoints.get("client") if isinstance(entrypoints, dict) else None
        if not isinstance(clients, list) or ENTRYPOINT not in clients:
            raise ValueError("missing Companion client entrypoint in Fabric manifest")
        entry = ENTRYPOINT.replace(".", "/") + ".class"
        data = read_required(archive, entry, 1024 * 1024)
        if len(data) < 10 or not data.startswith(bytes.fromhex("cafebabe")):
            raise ValueError("invalid Companion client entrypoint class header")


if __name__ == "__main__":
    try:
        check_jar(sys.argv[1])
    except (OSError, ValueError, RuntimeError, NotImplementedError, zipfile.BadZipFile, zlib.error) as error:
        raise SystemExit(str(error)) from None
