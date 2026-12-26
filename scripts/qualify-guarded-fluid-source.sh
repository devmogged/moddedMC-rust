#!/usr/bin/env bash
# Temporary paired invariant proof; not a published mod, installer, or fixture asset.
set -euo pipefail
root=$(pwd -P)
host=${1:?exact host}
bot=${2:?exact bot}
test "$(git rev-parse HEAD)" = 37ac70ab77f1e0ab1d1207bbb107f1b109abe925
test "$(git rev-parse HEAD^)" = 2a9b356700ffc2772aff1fd74f6afddc7d85abfe
test "$(git rev-parse HEAD:engine/pumpkin)" = "$(git -C engine/pumpkin rev-parse HEAD)"
test "$(uname -sm)" = 'Linux x86_64'
test -x "$host" && test -x "$bot"
work=$(mktemp -d "$RUNNER_TEMP/guarded-source.XXXXXX")
mkdir "$work/mixed" "$work/both"
export CARGO_TARGET_DIR="$work/fixture-target"
for name in host-mixed-resources host-native-fluids; do
  cargo build --locked --manifest-path "tests/fixtures/$name/Cargo.toml"
  git diff --exit-code -- "tests/fixtures/$name/Cargo.lock"
done
python3 - "$work" <<'PACK'
from pathlib import Path
import hashlib,json,re,shutil,sys,zipfile
work=Path(sys.argv[1])
for name,lib,kind in (("host-mixed-resources","host_mixed_resources_fixture","mixed_resource_probe"),("host-native-fluids","native_fluid_fixture","native_fluid_fixture")):
    data=(work/f"fixture-target/debug/lib{lib}.so").read_bytes()
    assert data.startswith(b"\x7fELF") and len(data)>4096
    packaging=Path(f"tests/fixtures/{name}/pack.ps1").read_text()
    meta,=re.findall(r"GetBytes\('([^'\n]+)'\)",packaging)
    assert json.loads(meta)=={"id":kind,"version":"0.1.0","abi":1}
    output=work/"both"/f"{kind}.mmc"
    with zipfile.ZipFile(output,"x",zipfile.ZIP_DEFLATED) as z:
        z.writestr("mod.json",meta.encode())
        z.writestr("linux-x86_64.so",data)
    with zipfile.ZipFile(output) as z:
        assert z.namelist()==["mod.json","linux-x86_64.so"]
        assert z.read("linux-x86_64.so")==data and z.read("mod.json")==meta.encode()
    if name=="host-mixed-resources":
        shutil.copyfile(output,work/"mixed"/output.name)
    print(kind, "ELF",hashlib.sha256(data).hexdigest(),"mmc",hashlib.sha256(output.read_bytes()).hexdigest())
PACK
sha256sum "$host" "$bot"
failed=0
for case in guarded mixed; do
  if [[ "$case" == guarded ]]; then
    area=both; n=2; port=32081; scenario=guarded-fluid-source-debit
  else
    area=mixed; n=1; port=32085; scenario=host-mixed-resources
  fi
  run="run/ci-source-debit-$case"
  [[ ! -e "$run" && ! -L "$run" ]] || exit 1
  pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "tests/scenarios/$scenario.txt" -RunDir "$run" \
    -Port "$port" -Seed 2081 -ViewDistance 4 -DefaultSimulationDistance 4 -Compression \
    -RequiredMmcCount "$n" -NoCache -Keep -FailFast -Exe "$host" -BotExe "$bot" -ModsDirectory "$work/$area" \
    2>&1 | tee "$work/$case.out" || failed=1
  for archive in "$work/$area"/*.mmc; do
    staged="$run/mods/$(basename "$archive")"
    if cmp -s "$archive" "$staged"; then sha256sum "$staged"; else echo "missing or wrong stage $staged"; failed=1; fi
  done
  if [[ -f "$run/scenario.log" ]]; then sha256sum "$run/scenario.log"; else failed=1; fi
done
exit "$failed"
