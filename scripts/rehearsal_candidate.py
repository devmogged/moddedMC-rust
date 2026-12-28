"""Stage the exact local release runtime for an offline fresh-install smoke."""
import argparse
import copy
import hashlib
import gzip
import json
from pathlib import Path

from release_candidate import CHUNK, ROLES, SHA256, TAG_PATTERN, file_digest, require, stream_digest

REPOSITORY = "devmogged/moddedMC-rust"
TARGET = "windows-x86_64"


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"Duplicate runtime manifest key: {key}")
        result[key] = value
    return result


def plain_file(directory, name):
    path = directory / name
    require(path.is_file() and not path.is_symlink() and path.resolve().parent == directory.resolve(),
            f"Missing or linked candidate asset: {name}")
    return path


def checked_size(value, name):
    require(type(value) is int and value > 0, f"Invalid size for {name}")
    return value


def stage_runtime_fixture(source, destination, tag, port, receipt):
    require(isinstance(tag, str) and TAG_PATTERN.fullmatch(tag), "Invalid requested release tag")
    require(type(port) is int and 1024 <= port <= 65535, "Invalid loopback fixture port")
    source = source.resolve(strict=True)
    require(destination.is_dir() and not destination.is_symlink() and
            destination.absolute() == destination.resolve(strict=True) and not any(destination.iterdir()),
            "Fixture destination must be a fresh empty directory")
    destination = destination.resolve(strict=True)
    require(source != destination and source not in destination.parents,
            "Fixture destination must be separate from the source candidate")
    require(not receipt.exists() and not receipt.is_symlink() and receipt.resolve().parent == destination.parent,
            "Receipt must be a new file beside the fixture directory")

    manifest_path = plain_file(source, "runtime.json")
    require(manifest_path.stat().st_size <= CHUNK, "Candidate manifest exceeds 1 MiB")
    with manifest_path.open('rb') as stream:
        original_bytes = stream.read(CHUNK + 1)
    require(len(original_bytes) <= CHUNK, "Candidate manifest exceeds 1 MiB")
    original = json.loads(original_bytes, object_pairs_hook=unique_object)
    require(isinstance(original, dict) and set(original) == {"version", "files"} and original["version"] == tag,
            "Candidate runtime manifest does not match the requested tag/schema")
    entries = original["files"]
    require(isinstance(entries, list) and len(entries) == len(ROLES) and
            all(isinstance(entry, dict) for entry in entries) and
            {entry["role"] for entry in entries} == set(ROLES),
            "Candidate must contain exactly server and agent")
    manifest = copy.deepcopy(original)
    original_base = f"https://github.com/{REPOSITORY}/releases/download/{tag}"
    local_base = f"http://127.0.0.1:{port}"
    assets = []

    def verify_asset(name, size, expected_digest=None):
        path = plain_file(source, name)
        require(path.stat().st_size == checked_size(size, name), f"Candidate size mismatch: {name}")
        with path.open('rb') as stream:
            actual_size, digest = stream_digest(stream, limit=size)
        require(actual_size == size, f"Candidate size changed: {name}")
        require(expected_digest is None or digest == expected_digest, f"Candidate digest mismatch: {name}")
        assets.append({"file": name, "size": size, "sha256": digest})
        return path

    for entry in manifest["files"]:
        name = f"moddedmc-{entry['role']}-{TARGET}.exe"
        gz_name = f"{name}.gz"
        required = {"role", "target", "url", "sha256", "size", "gz_url", "gz_size"}
        require(set(entry) in (required, required | {"patches"}), f"Unsupported runtime fields: {name}")
        require(entry["target"] == TARGET, f"Wrong candidate runtime target: {name}")
        require(isinstance(entry["sha256"], str) and SHA256.fullmatch(entry["sha256"]),
                f"Invalid candidate runtime digest: {name}")
        require(entry["url"] == f"{original_base}/{name}" and entry["gz_url"] == f"{original_base}/{gz_name}",
                f"Unexpected candidate download URL: {name}")
        verify_asset(name, entry["size"], entry["sha256"])
        gz = verify_asset(gz_name, entry["gz_size"])
        with gzip.open(gz, "rb") as stream:
            require(stream_digest(stream, limit=entry["size"]) == (entry["size"], entry["sha256"]),
                    f"Candidate gzip does not reproduce executable: {gz_name}")
        entry["url"] = f"{local_base}/{name}"
        entry["gz_url"] = f"{local_base}/{gz_name}"

        patches = entry.get("patches", [])
        require(isinstance(patches, list) and len(patches) <= 1, f"Unexpected candidate delta set: {name}")
        for patch in patches:
            require(isinstance(patch, dict) and set(patch) == {"from_sha256", "url", "size"},
                    f"Unsupported delta fields: {name}")
            baseline = patch["from_sha256"]
            require(isinstance(baseline, str) and SHA256.fullmatch(baseline),
                    f"Invalid candidate delta baseline: {name}")
            patch_name = f"{name}.{baseline[:12]}.zst"
            require(patch["url"] == f"{original_base}/{patch_name}", f"Unexpected delta URL: {patch_name}")
            # A fresh install cannot exercise a delta without an installed old baseline.
            # Copy and hash the supplied delta bytes; do not claim reconstruction here.
            verify_asset(patch_name, patch["size"])
            patch["url"] = f"{local_base}/{patch_name}"

    # Validate everything before any fixture write. Copy unchanged bytes and verify again
    # to detect an input changing between validation and copying.
    for asset in assets:
        path = destination / asset["file"]
        with plain_file(source, asset["file"]).open("rb") as src, path.open("xb") as dst:
            remaining = asset["size"]
            while remaining:
                block = src.read(min(CHUNK, remaining))
                require(block, f"Candidate bytes changed while staging: {asset['file']}")
                dst.write(block)
                remaining -= len(block)
            require(not src.read(1), f"Candidate bytes changed while staging: {asset['file']}")
        require(file_digest(path) == (asset["size"], asset["sha256"]),
                f"Candidate bytes changed while staging: {asset['file']}")
    rewritten_bytes = json.dumps(manifest, indent=2, ensure_ascii=False).encode("utf-8")
    with (destination / "runtime.json").open("xb") as output:
        output.write(rewritten_bytes)
    result = {
        "scope": "offline runtime transport fixture; no installer/update/restore or remote release proof",
        "tag": tag,
        "source_manifest_sha256": hashlib.sha256(original_bytes).hexdigest(),
        "loopback_manifest_sha256": hashlib.sha256(rewritten_bytes).hexdigest(),
        "assets": assets,
        "delta_reconstruction_tested": False,
    }
    with receipt.open("x", encoding="utf-8") as output:
        json.dump(result, output, indent=2)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--destination", required=True, type=Path)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--port", default=25601, type=int)
    parser.add_argument("--receipt", required=True, type=Path)
    args = parser.parse_args()
    try:
        receipt = stage_runtime_fixture(args.source, args.destination, args.tag, args.port, args.receipt)
        print(f"Staged {len(receipt['assets'])} verified local runtime assets for {receipt['tag']}")
    except (OSError, ValueError, KeyError, TypeError, EOFError) as error:
        raise SystemExit(f"Runtime fixture refused: {error}") from error


if __name__ == "__main__":
    main()
