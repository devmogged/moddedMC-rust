"""Fail closed before making a Windows release candidate public."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import zipfile


TAG_PATTERN = re.compile(r"v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?")
SHA256 = re.compile(r"[0-9a-f]{64}")
CHUNK = 1024 * 1024
ROLES = ("server", "agent")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def checked_identity(repo, tag, commit):
    require(re.fullmatch(r"[\w.-]+/[\w.-]+", repo), "Invalid release repository")
    require(TAG_PATTERN.fullmatch(tag), "Invalid release tag")
    require(re.fullmatch(r"[0-9a-f]{40}", commit), "Invalid release commit")


def stream_digest(stream, limit=None):
    digest = hashlib.sha256()
    size = 0
    while block := stream.read(CHUNK):
        size += len(block)
        require(limit is None or size <= limit, "Compressed runtime exceeds declared size")
        digest.update(block)
    return size, digest.hexdigest()


def file_digest(path):
    require(path.is_file(), f"Missing local asset {path.name}")
    with path.open("rb") as stream:
        result = stream_digest(stream)
    require(result[0] > 0, f"Empty local asset {path.name}")
    return result


def load_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def api(endpoint, *arguments, pages=False):
    command = ["gh", "api", endpoint, *arguments]
    if pages:
        command.extend(["--paginate", "--slurp"])
    result = json.loads(subprocess.check_output(command, text=True, encoding="utf-8"))
    return [item for page in result for item in page] if pages else result


def verify_remote_tag(repo, tag, commit):
    target = api(f"repos/{repo}/git/ref/tags/{tag}")["object"]
    for _ in range(8):
        if target["type"] == "commit":
            require(target["sha"] == commit, "Release tag moved since preflight")
            return
        require(target["type"] == "tag", "Release tag does not point to a commit")
        target = api(f"repos/{repo}/git/tags/{target['sha']}")["object"]
    raise ValueError("Release tag has too many annotated-tag levels")


def selected_draft(releases, tag, wanted_id=None):
    matches = [release for release in releases if release["tag_name"] == tag]
    require(len(matches) <= 1, f"Multiple releases for {tag}")
    if not matches:
        require(wanted_id is None, f"Draft {wanted_id} is missing")
        return None
    release = matches[0]
    require(release["draft"] is True, f"{tag} is already published; refusing to replace it")
    require(release["prerelease"] is ("-" in tag), "Draft prerelease status differs from tag")
    require(type(release["id"]) is int and release["id"] > 0, "Invalid release ID")
    require(wanted_id is None or release["id"] == wanted_id, "Draft ID changed")
    return release["id"]


def guard(repo, tag, commit, release_id=None):
    checked_identity(repo, tag, commit)
    verify_remote_tag(repo, tag, commit)
    releases = api(f"repos/{repo}/releases?per_page=100", pages=True)
    return selected_draft(releases, tag, release_id)


def companion_metadata(source, properties):
    expected = load_json(source)
    text = properties.read_text(encoding="utf-8")
    versions = re.findall(r"(?m)^version=([^\r\n]+)$", text)
    require(len(versions) == 1, "Missing or ambiguous Companion version")
    require(expected["version"] == "${version}", "Unexpected Companion version template")
    expected["version"] = versions[0].strip()
    require(expected["id"] == "moddedmc-companion" and expected["environment"] == "client",
            "Source is not the production Companion metadata")
    return expected


def runtime_files(out, repo, tag, expected_companion):
    base = f"https://github.com/{repo}/releases/download/{tag}"
    manifest = load_json(out / "runtime.json")
    require(manifest["version"] == tag, "runtime.json version does not match tag")
    entries = manifest["files"]
    require(len(entries) == 2 and {entry["role"] for entry in entries} == set(ROLES),
            "runtime.json must contain exactly server and agent")
    paths = {"runtime.json": out / "runtime.json",
             "moddedmc-companion.jar": out / "moddedmc-companion.jar"}
    for entry in entries:
        role = entry["role"]
        name = f"moddedmc-{role}-windows-x86_64.exe"
        gz_name = f"{name}.gz"
        require(entry["target"] == "windows-x86_64", f"Wrong runtime target for {role}")
        require(entry["url"] == f"{base}/{name}" and entry["gz_url"] == f"{base}/{gz_name}",
                f"Wrong runtime download URL for {role}")
        path = out / name
        gz_path = out / gz_name
        size, digest = file_digest(path)
        require(entry["size"] == size and entry["sha256"] == digest, f"Runtime mismatch: {name}")
        require(entry["gz_size"] == file_digest(gz_path)[0], f"Compressed size mismatch: {gz_name}")
        with gzip.open(gz_path, "rb") as stream:
            require(stream_digest(stream, limit=size) == (size, digest),
                    f"Compressed runtime does not reproduce {name}")
        paths.update({name: path, gz_name: gz_path})
        patches = entry.get("patches", [])
        require(isinstance(patches, list) and len(patches) <= 1, f"Unexpected patch set for {role}")
        for patch in patches:
            old_hash = patch["from_sha256"]
            require(SHA256.fullmatch(old_hash), f"Invalid previous runtime digest for {role}")
            patch_name = f"{name}.{old_hash[:12]}.zst"
            patch_path = out / patch_name
            require(patch["url"] == f"{base}/{patch_name}", f"Wrong patch URL for {role}")
            require(patch["size"] == file_digest(patch_path)[0], f"Wrong patch size for {role}")
            paths[patch_name] = patch_path

    with zipfile.ZipFile(paths["moddedmc-companion.jar"]) as jar:
        require(jar.namelist().count("fabric.mod.json") == 1, "Companion metadata missing or ambiguous")
        info = jar.getinfo("fabric.mod.json")
        require(info.file_size <= CHUNK, "Companion metadata too large")
        metadata = json.loads(jar.read(info))
        require(metadata["id"] == "moddedmc-companion" and metadata["environment"] == "client",
                "Not the production client Companion")
        # Loom can append nested-JAR declarations; every source field must still match.
        require(all(metadata.get(key) == value for key, value in expected_companion.items()),
                "Packaged Companion metadata differs from the tagged source")
    require({path.name for path in out.iterdir() if path.is_file()} == set(paths),
            "Unexpected or missing staged runtime file")
    return paths


def installer_files(artifacts, latest, tag):
    paths = {path.name: path for path in map(Path, artifacts)}
    require(len(paths) == len(artifacts), "Duplicate installer asset name")
    setup = f"moddedMC_{tag[1:]}_x64-setup.exe"
    archive = f"moddedMC_{tag[1:]}_x64-setup.nsis.zip"
    required = {setup, f"{setup}.sig"}
    require(set(paths) in (required, required | {archive, f"{archive}.sig"}),
            "Unexpected or missing signed NSIS installer assets")
    require(latest.name == "latest.json", "Incorrect updater manifest path")
    paths["latest.json"] = latest
    return paths


def remote_snapshot(assets):
    snapshot = {}
    ids = set()
    for asset in assets:
        name, asset_id = asset["name"], asset["id"]
        require(name not in snapshot and asset_id not in ids, f"Duplicate uploaded asset: {name}")
        require(type(asset_id) is int and asset_id > 0, f"Invalid asset ID: {name}")
        require(asset["state"] == "uploaded", f"Asset is not fully uploaded: {name}")
        require(type(asset["size"]) is int and asset["size"] > 0, f"Empty asset: {name}")
        digest = asset.get("digest")
        require(isinstance(digest, str) and re.fullmatch(r"sha256:[0-9a-f]{64}", digest),
                f"GitHub did not report a SHA-256 digest: {name}")
        snapshot[name] = {"id": asset_id, "size": asset["size"], "digest": digest}
        ids.add(asset_id)
    return snapshot


def verify_updater(latest, paths, snapshot, repo, tag):
    manifest = load_json(latest)
    require(manifest["version"] == tag[1:], "Updater version differs from release tag")
    platforms = manifest["platforms"]
    require(set(platforms) == {"windows-x86_64", "windows-x86_64-nsis"},
            "Updater must advertise only the built Windows x86_64 NSIS target")
    for platform, entry in platforms.items():
        match = False
        for name, path in paths.items():
            if not name.endswith((".exe", ".nsis.zip")) or f"{name}.sig" not in paths:
                continue
            urls = (f"https://api.github.com/repos/{repo}/releases/assets/{snapshot[name]['id']}",
                    f"https://github.com/{repo}/releases/download/{tag}/{name}")
            signature = paths[f"{name}.sig"].read_bytes().decode("utf-8")
            if entry["url"] in urls and signature.strip() and entry["signature"] == signature:
                match = True
                break
        require(match, f"{platform} updater does not match a signed installer in the draft")


def verify_assets(assets, artifacts, latest, out, repo, tag, expected_companion):
    paths = installer_files(artifacts, latest, tag)
    paths.update(runtime_files(out, repo, tag, expected_companion))
    snapshot = remote_snapshot(assets)
    require(set(snapshot) == set(paths), "Uploaded asset set differs from verified local build")
    for name, path in paths.items():
        size, digest = file_digest(path)
        require(snapshot[name]["size"] == size and snapshot[name]["digest"] == f"sha256:{digest}",
                f"Uploaded bytes differ from this build: {name}")
    verify_updater(latest, paths, snapshot, repo, tag)
    return snapshot


def list_assets(repo, release_id):
    return api(f"repos/{repo}/releases/{release_id}/assets?per_page=100", pages=True)


def verify_candidate(repo, tag, commit, release_id, artifacts, latest, out, expected_companion):
    guard(repo, tag, commit, release_id)
    snapshot = verify_assets(list_assets(repo, release_id), artifacts, latest, out, repo, tag, expected_companion)
    return {"repo": repo, "tag": tag, "commit": commit, "id": release_id, "assets": snapshot}


def promote_candidate(repo, tag, commit, release_id, receipt):
    require({key: receipt.get(key) for key in ("repo", "tag", "commit", "id")} ==
            {"repo": repo, "tag": tag, "commit": commit, "id": release_id},
            "Verification receipt is for a different candidate")
    guard(repo, tag, commit, release_id)
    require(remote_snapshot(list_assets(repo, release_id)) == receipt["assets"],
            "Draft assets changed after verification; refusing to publish")
    prerelease = "-" in tag
    published = api(f"repos/{repo}/releases/{release_id}", "--method", "PATCH",
                    "-F", "draft=false", "-F", f"prerelease={str(prerelease).lower()}",
                    "-f", f"make_latest={str(not prerelease).lower()}")
    require(published["id"] == release_id and published["tag_name"] == tag and
            published["draft"] is False and published["prerelease"] is prerelease,
            "Unexpected response from draft promotion; inspect the release before retrying")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("guard", "verify", "promote"))
    parser.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY"))
    parser.add_argument("--tag", default=os.environ.get("TAG"))
    parser.add_argument("--commit", default=os.environ.get("RELEASE_COMMIT"))
    parser.add_argument("--release-id", type=int)
    parser.add_argument("--artifacts", default=os.environ.get("APP_ARTIFACTS"))
    parser.add_argument("--latest", type=Path, default=Path("latest.json"))
    parser.add_argument("--out", type=Path, default=Path("out"))
    parser.add_argument("--companion-source", type=Path,
                        default=Path("companion/src/main/resources/fabric.mod.json"))
    parser.add_argument("--companion-properties", type=Path, default=Path("companion/gradle.properties"))
    parser.add_argument("--receipt", type=Path)
    args = parser.parse_args()
    try:
        if args.phase == "guard":
            guard(args.repo, args.tag, args.commit, args.release_id)
        else:
            require(args.release_id is not None and args.release_id > 0 and args.receipt,
                    "A positive release ID and verification receipt path are required")
            if args.phase == "verify":
                receipt = verify_candidate(args.repo, args.tag, args.commit, args.release_id,
                                           json.loads(args.artifacts), args.latest, args.out,
                                           companion_metadata(args.companion_source, args.companion_properties))
                args.receipt.write_text(json.dumps(receipt, sort_keys=True), encoding="utf-8")
            else:
                promote_candidate(args.repo, args.tag, args.commit, args.release_id, load_json(args.receipt))
        print(f"Release candidate {args.phase} passed")
    except (OSError, ValueError, TypeError, KeyError, subprocess.CalledProcessError, zipfile.BadZipFile) as error:
        raise SystemExit(f"Release candidate {args.phase} failed: {error}") from error


if __name__ == "__main__":
    main()
