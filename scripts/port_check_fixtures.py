"""Build the independent native helpers used by reviewed server scenarios."""

import json
import os
import platform
import shutil
import subprocess
import zipfile
from pathlib import Path

import port_jar
import port_probe
import port_trial


# Published ID -> checked-in fixture directory and native dependencies. The
# directory, crate name and published ID can all differ. Never resolve a path
# or build instruction from a release, scenario argument or retry report.
HELPERS = {
    "abi_content_replacement": ("abi-content-replacement", []),
    "abi_tooltip": ("abi-block-tooltips", ["create"]),
    "contraption_probe": ("create-contraption-hooks", ["create"]),
    "createaddition_fluid_fixture": ("createaddition-fluid-handler", ["createaddition"]),
    "createaddition_motor_energy_fixture": ("createaddition-motor-energy", ["createaddition"]),
    "farmersdelight-food-components-fixture": ("farmersdelight-food-components", []),
    "kinetic_fixture": ("create-kinetics", ["create"]),
    "lootr_team_fixture": ("lootr-team-resolver", ["lootr"]),
    "schedule_probe": ("train-schedule-condition", ["create", "createaddition"]),
    "storage-fluid-routing-probe": ("sophisticated-storage-fluids", ["sophisticated-storage"]),
    "zz_ladder_fixture": ("host-native-ladders", []),
}


def source(name):
    root = port_trial.ROOT / "tests/fixtures"
    folder = root / HELPERS[name][0]
    for path in (folder / "Cargo.toml", folder / "Cargo.lock", folder / "pack.ps1",
                 folder / "src/lib.rs", root / "pack-profile.toml"):
        if not port_jar.safe_path(path).is_file():
            raise ValueError(f"missing fixture input {path}")
    if (port_trial.ROOT / "mods" / name).exists():
        raise ValueError(f"fixture {name} conflicts with a workspace port")
    return folder


def library(folder, log):
    manifest = folder / "Cargo.toml"
    crate = port_probe.package_name(folder)
    command = ["cargo", "rustc", "--locked", "--profile", "pack", "-p", crate,
               "--config", folder.parent / "pack-profile.toml", "--manifest-path", manifest,
               "--message-format=json-render-diagnostics", "--lib", "--", f"-Cmetadata={manifest}"]
    with log.open("wb") as output:
        result = subprocess.run(command, cwd=port_trial.ROOT, stdout=output, stderr=subprocess.STDOUT)
    if result.returncode:
        raise RuntimeError(f"fixture build failed for {crate}. See {log}")
    return artifact_path(manifest, log)


def artifact_path(manifest, log):
    """Use Cargo's exact output for this manifest, including when the library is fresh."""
    libraries = []
    with log.open(encoding="utf-8", errors="replace") as stream:
        for line in stream:
            if not line.startswith("{"):
                continue
            artifact = json.loads(line)
            if (isinstance(artifact, dict) and artifact.get("reason") == "compiler-artifact"
                    and Path(artifact.get("manifest_path", "")) == manifest
                    and "cdylib" in artifact.get("target", {}).get("kind", [])):
                libraries.extend(Path(p) for p in artifact.get("filenames", []) if p.endswith(".dll"))
    if len(libraries) != 1 or not libraries[0].is_file():
        raise ValueError(f"expected one fixture library for {manifest}. See {log}")
    return libraries[0]


def build(directory, names):
    failures = {}
    shell = shutil.which("pwsh") or shutil.which("powershell")
    for name in sorted(names):
        try:
            if os.name != "nt" or platform.machine().lower() not in {"amd64", "x86_64"} or not shell:
                raise ValueError("fixture packers require Windows x64 with PowerShell")
            folder = source(name)
            dll = library(folder, directory / f"{name}.build.log")
            mods = directory / "mods"
            port_trial.run_script(shell, folder / "pack.ps1", ["-Library", dll, "-OutDir", mods],
                                  directory / f"{name}.log", os.environ.copy())
            manifest = port_jar.native_manifest(mods / f"{name}.mmc")
            if manifest.get("dependencies", []) != HELPERS[name][1]:
                raise ValueError(f"review changed fixture dependencies for {name}")
        except (OSError, RuntimeError, ValueError, zipfile.BadZipFile) as error:
            failures[name] = str(error)
    return failures
