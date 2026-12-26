# Native mob environment consumer (#2488)

The fixture registers three ordinary iron-golem-carried logical kinds:
standing-only, current-push-disabled only, and both with a separate armed
synthetic buoyancy callback. It exercises the already published environment
ABI using its Rust SDK, actual loaded fluid blocks and native movement.
The standing policy alone does not promise automatic submerged rise; that
part of the test deliberately uses the caller's live water-contact and
motion callback, with normal native movement.

Run against a matching disposable Linux x86_64 host/bot. Build only this
standalone native fixture (no original resources):

```bash
cargo build --locked --manifest-path tests/fixtures/abi-mob-fluid/Cargo.toml
fixture=tests/fixtures/abi-mob-fluid/target/debug/libabi_mob_fluid_fixture.so
mods="$(mktemp -d)"
python3 - "$fixture" "$mods" <<'PY'
import json
from pathlib import Path
import sys
import zipfile

library, mods = (Path(arg) for arg in sys.argv[1:])
with zipfile.ZipFile(mods / "abi_mob_fluid.mmc", "x") as archive:
    archive.writestr("mod.json", json.dumps({
        "id": "abi_mob_fluid", "version": "0.1.0", "abi": 1
    }))
    archive.write(library, "linux-x86_64.so")
PY
pwsh -NoProfile -File scripts/scenario.ps1 \
  -Scenario tests/scenarios/abi-mob-fluid.txt \
  -RunDir run/native-mob-fluid-new -Port 31095 -Seed 602 \
  -ViewDistance 4 -DefaultSimulationDistance 4 -Compression \
  -RequiredMmcCount 1 -NoCache -FailFast \
  -Exe "$PWD/engine/target/debug/pack-dev" \
  -BotExe "$PWD/engine/target/debug/moddedmc-bot" -ModsDirectory "$mods"
```

Use a new run directory, unused loopback port and exact host/SDK ABI. If
`CARGO_TARGET_DIR` is set, use its debug library directory. This fixture
uses actual native movement/physics from a fixed velocity, not a claim
about every navigator, graphical model or an original mod's private
behavior.
