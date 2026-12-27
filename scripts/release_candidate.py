"""Fail closed before making a Windows release candidate public."""
import argparse
import gzip
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import subprocess
import zipfile
from urllib.parse import quote


TAG_PATTERN = re.compile(r"v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?")
SHA256 = re.compile(r"[0-9a-f]{64}")
CHUNK = 1024 * 1024
# Match app/src-tauri/src/runtime.rs::MAX_MANIFEST and agent::body_within.
MAX_RUNTIME_MANIFEST = 64 * 1024
ROLES = ("server", "agent")
RELEASE_BODY = "Run the moddedMC setup .exe below. The app downloads the server files on first launch and keeps everything up to date."


def require(condition, message):
    if not condition:
        raise ValueError(message)


def checked_identity(repo, tag, commit, run_id):
    require(re.fullmatch(r"[\w.-]+/[\w.-]+", repo), "Invalid release repository")
    require(TAG_PATTERN.fullmatch(tag), "Invalid release tag")
    require(re.fullmatch(r"[0-9a-f]{40}", commit), "Invalid release commit")
    require(re.fullmatch(r"[1-9][0-9]*", run_id), "Invalid workflow run ID")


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


def runtime_manifest(path):
    """Reject bytes the installed app cannot decode as its runtime manifest."""
    def unique(fields):
        result = {}
        for key, value in fields:
            require(key not in result, f"Duplicate runtime manifest field: {key}")
            result[key] = value
        return result

    def invalid_constant(token):
        raise ValueError(f"Invalid runtime manifest number: {token}")

    # The app caps the actual received body at 64 KiB, inclusive. Read one
    # byte past that bound instead of allocating an oversized document.
    with path.open("rb") as stream:
        raw = stream.read(MAX_RUNTIME_MANIFEST + 1)
    require(len(raw) <= MAX_RUNTIME_MANIFEST, "Runtime manifest exceeds app body limit")
    return json.loads(raw.decode("utf-8"), object_pairs_hook=unique,
                      parse_constant=invalid_constant)


def runtime_size_matches(value, actual):
    # Manifest, RuntimeFile and Patch in the app use u64 fields. Python's
    # numeric equality alone would also accept a float or boolean.
    return type(value) is int and 0 <= value <= 2**64 - 1 and value == actual


def api(endpoint, *arguments, pages=False):
    command = ["gh", "api", endpoint, *arguments]
    if pages:
        command.extend(["--paginate", "--slurp"])
    output = subprocess.check_output(command, text=True, encoding="utf-8")
    if not output.strip():
        require(not pages, "Missing paginated GitHub response")
        return None
    result = json.loads(output)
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


def owner_marker(commit, run_id):
    return f"<!-- moddedmc-release-candidate:{commit}:{run_id} -->"


def selected_draft(releases, tag, commit, run_id, wanted_id=None):
    matches = [release for release in releases if release["tag_name"] == tag]
    require(len(matches) <= 1, f"Multiple releases for {tag}")
    if not matches:
        require(wanted_id is None, f"Draft {wanted_id} is missing")
        return None
    release = matches[0]
    require(release["draft"] is True, f"{tag} is already published; refusing to replace it")
    require(owner_marker(commit, run_id) in (release.get("body") or "").splitlines(),
            "Existing draft is not owned by this workflow run; inspect it before retrying")
    require(release["prerelease"] is ("-" in tag), "Draft prerelease status differs from tag")
    require(type(release["id"]) is int and release["id"] > 0, "Invalid release ID")
    require(wanted_id is None or release["id"] == wanted_id, "Draft ID changed")
    return release["id"]


def guard(repo, tag, commit, run_id, release_id=None):
    checked_identity(repo, tag, commit, run_id)
    verify_remote_tag(repo, tag, commit)
    releases = api(f"repos/{repo}/releases?per_page=100", pages=True)
    return selected_draft(releases, tag, commit, run_id, release_id)


def prepare_candidate(repo, tag, commit, run_id):
    release_id = guard(repo, tag, commit, run_id)
    if release_id is None:
        release = api(f"repos/{repo}/releases", "--method", "POST", "-f", f"tag_name={tag}",
                      "-f", f"target_commitish={commit}", "-f", f"name=moddedMC {tag}",
                      "-f", f"body={RELEASE_BODY}\n\n{owner_marker(commit, run_id)}",
                      "-F", "draft=true", "-F", f"prerelease={str('-' in tag).lower()}")
        release_id = selected_draft([release], tag, commit, run_id)
        require(release_id is not None, "GitHub created an unexpected draft")
    return guard(repo, tag, commit, run_id, release_id)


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


def verify_delta(patch, old_path, old_hash, expected):
    require(file_digest(old_path)[1] == old_hash, f"Previous executable digest differs: {old_path.name}")
    with subprocess.Popen(["zstd", "-d", f"--patch-from={old_path}", "--long=31", "-c", str(patch)],
                          stdout=subprocess.PIPE) as process:
        try:
            actual = stream_digest(process.stdout, limit=expected[0])
        except BaseException:
            process.kill()
            raise
        finally:
            process.stdout.close()
        require(process.wait() == 0 and actual == expected,
                f"Delta does not reproduce the new executable: {patch.name}")


def runtime_files(out, repo, tag, expected_companion, previous_runtime):
    base = f"https://github.com/{repo}/releases/download/{tag}"
    manifest = runtime_manifest(out / "runtime.json")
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
        require(runtime_size_matches(entry["size"], size) and entry["sha256"] == digest,
                f"Runtime mismatch: {name}")
        require(runtime_size_matches(entry["gz_size"], file_digest(gz_path)[0]),
                f"Compressed size mismatch: {gz_name}")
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
            require(runtime_size_matches(patch["size"], file_digest(patch_path)[0]),
                    f"Wrong patch size for {role}")
            verify_delta(patch_path, previous_runtime / name, old_hash, (size, digest))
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


def verify_assets(assets, artifacts, latest, out, repo, tag, expected_companion, previous_runtime):
    paths = installer_files(artifacts, latest, tag)
    paths.update(runtime_files(out, repo, tag, expected_companion, previous_runtime))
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


def upload_asset(repo, release_id, path, size, digest):
    # Fixed HTTPS host, numeric draft ID and encoded local name; no tag lookup or redirects.
    connection = http.client.HTTPSConnection("uploads.github.com", timeout=300)
    try:
        with path.open("rb") as stream:
            connection.request("POST", f"/repos/{repo}/releases/{release_id}/assets?name={quote(path.name, safe='')}",
                               body=stream, headers={"Authorization": f"Bearer {os.environ['GH_TOKEN']}",
                                                     "Content-Type": "application/octet-stream",
                                                     "Content-Length": str(size), "User-Agent": "moddedmc-release",
                                                     "Accept": "application/vnd.github+json",
                                                     "X-GitHub-Api-Version": "2022-11-28"})
            result = connection.getresponse()
            require(result.status == 201, f"Draft upload failed for {path.name} (HTTP {result.status})")
            asset = json.loads(result.read(CHUNK + 1))
        snapshot = remote_snapshot([asset])
        require(path.name in snapshot and snapshot[path.name]["size"] == size and
                snapshot[path.name]["digest"] == f"sha256:{digest}",
                f"Draft upload acknowledgement differs from local {path.name}")
    finally:
        connection.close()


def stage_runtime(repo, tag, commit, run_id, release_id, out, expected_companion, previous_runtime):
    paths = runtime_files(out, repo, tag, expected_companion, previous_runtime)
    for name, path in sorted(paths.items()):
        size, digest = file_digest(path)
        guard(repo, tag, commit, run_id, release_id)
        existing = [asset for asset in list_assets(repo, release_id) if asset["name"] == name]
        require(len(existing) <= 1, f"Duplicate staged draft asset: {name}")
        if existing:
            asset = existing[0]
            if asset["state"] == "uploaded" and asset["size"] == size and asset.get("digest") == f"sha256:{digest}":
                continue
            require(type(asset["id"]) is int and asset["id"] > 0, "Invalid existing draft asset ID")
            # Only a matching filename in this workflow-owned draft can be replaced.
            guard(repo, tag, commit, run_id, release_id)
            api(f"repos/{repo}/releases/assets/{asset['id']}", "--method", "DELETE")
        guard(repo, tag, commit, run_id, release_id)
        upload_asset(repo, release_id, path, size, digest)


def verify_candidate(repo, tag, commit, run_id, release_id, artifacts, latest, out,
                     expected_companion, previous_runtime):
    guard(repo, tag, commit, run_id, release_id)
    snapshot = verify_assets(list_assets(repo, release_id), artifacts, latest, out, repo, tag,
                             expected_companion, previous_runtime)
    return {"repo": repo, "tag": tag, "commit": commit, "run_id": run_id, "id": release_id, "assets": snapshot}


def promote_candidate(repo, tag, commit, run_id, release_id, receipt):
    require({key: receipt.get(key) for key in ("repo", "tag", "commit", "run_id", "id")} ==
            {"repo": repo, "tag": tag, "commit": commit, "run_id": run_id, "id": release_id},
            "Verification receipt is for a different candidate")
    guard(repo, tag, commit, run_id, release_id)
    require(remote_snapshot(list_assets(repo, release_id)) == receipt["assets"],
            "Draft assets changed after verification; refusing to publish")
    prerelease = "-" in tag
    published = api(f"repos/{repo}/releases/{release_id}", "--method", "PATCH",
                    "-F", "draft=false", "-F", f"prerelease={str(prerelease).lower()}",
                    "-f", f"make_latest={str(not prerelease).lower()}")

    def published_matches(release):
        return (release["id"] == release_id and release["tag_name"] == tag and
                release["draft"] is False and release["prerelease"] is prerelease and
                owner_marker(commit, run_id) in (release.get("body") or "").splitlines())

    require(published_matches(published), "Unexpected promotion response; inspect release before retrying")
    # REST has no compare-and-swap for release assets. A concurrent external editor falls
    # outside workflow concurrency; detect (but do not undo) any observed drift.
    verify_remote_tag(repo, tag, commit)
    require(published_matches(api(f"repos/{repo}/releases/{release_id}")) and
            remote_snapshot(list_assets(repo, release_id)) == receipt["assets"],
            "Published release changed externally; inspect it before using or retrying")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("prepare", "guard", "stage-runtime", "verify", "promote"))
    parser.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY"))
    parser.add_argument("--tag", default=os.environ.get("TAG"))
    parser.add_argument("--commit", default=os.environ.get("RELEASE_COMMIT"))
    parser.add_argument("--run-id", default=os.environ.get("GITHUB_RUN_ID"))
    parser.add_argument("--release-id", type=int)
    parser.add_argument("--artifacts", default=os.environ.get("APP_ARTIFACTS"))
    parser.add_argument("--latest", type=Path, default=Path("latest.json"))
    parser.add_argument("--out", type=Path, default=Path("out"))
    parser.add_argument("--companion-source", type=Path,
                        default=Path("companion/src/main/resources/fabric.mod.json"))
    parser.add_argument("--companion-properties", type=Path, default=Path("companion/gradle.properties"))
    parser.add_argument("--previous-runtime", type=Path, default=Path("previous-runtime"))
    parser.add_argument("--receipt", type=Path)
    args = parser.parse_args()
    try:
        if args.phase == "prepare":
            release_id = prepare_candidate(args.repo, args.tag, args.commit, args.run_id)
            with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
                print(f"release_id={release_id}", file=output)
        else:
            require(args.release_id is not None and args.release_id > 0, "A positive release ID is required")
            identity = (args.repo, args.tag, args.commit, args.run_id, args.release_id)
            if args.phase == "guard":
                guard(*identity)
            elif args.phase == "stage-runtime":
                stage_runtime(*identity, args.out, companion_metadata(args.companion_source, args.companion_properties),
                              args.previous_runtime)
            else:
                require(args.receipt, "A verification receipt path is required")
                if args.phase == "verify":
                    receipt = verify_candidate(*identity, json.loads(args.artifacts), args.latest, args.out,
                                               companion_metadata(args.companion_source, args.companion_properties),
                                               args.previous_runtime)
                    args.receipt.write_text(json.dumps(receipt, sort_keys=True), encoding="utf-8")
                else:
                    promote_candidate(*identity, load_json(args.receipt))
        print(f"Release candidate {args.phase} passed")
    except (OSError, ValueError, TypeError, KeyError, subprocess.CalledProcessError, zipfile.BadZipFile, http.client.HTTPException) as error:
        raise SystemExit(f"Release candidate {args.phase} failed: {error}") from error


if __name__ == "__main__":
    main()
