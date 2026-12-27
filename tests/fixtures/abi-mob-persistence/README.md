# Mob persistence ABI fixture

Exercise the actual SDK and host functions on vanilla husks, a registered logical husk, a real player
and an armor stand. The test distinguishes the native saved flag from a custom
name, checks both values across an ordinary stop/start, and witnesses distance
despawn without changing chunks. The legacy `make_persistent` call remains a
separate true-only control.

On an isolated Linux x86_64 test machine, build with the project toolchain
and the matching host and bot. Package only the resulting fixture library
and its minimal manifest (no game or third-party mod assets):

```bash
cargo build --locked --manifest-path tests/fixtures/abi-mob-persistence/Cargo.toml
fixture=tests/fixtures/abi-mob-persistence/target/debug/libabi_mob_persistence_fixture.so
mods="$(mktemp -d)"
python3 - "$fixture" "$mods" <<'PY'
import json
from pathlib import Path
import sys
import zipfile

library, mods = (Path(arg) for arg in sys.argv[1:])
with zipfile.ZipFile(mods / "abi_mob_persistence.mmc", "x") as archive:
    archive.writestr("mod.json", json.dumps({
        "id": "abi_mob_persistence", "version": "0.1.0", "abi": 1
    }))
    archive.write(library, "linux-x86_64.so")
PY
pwsh -NoProfile -File scripts/scenario.ps1 \
  -Scenario tests/scenarios/abi-mob-persistence.txt \
  -RunDir run/mob-persistence-new -Port 31091 -Seed 23410 \
  -ViewDistance 4 -DefaultSimulationDistance 4 -Compression \
  -RequiredMmcCount 1 -NoCache -FailFast \
  -Exe "$PWD/engine/target/debug/pack-dev" \
  -BotExe "$PWD/engine/target/debug/moddedmc-bot" -ModsDirectory "$mods"
```

Use a new run directory, an isolated port, and a fresh disposable world. If
`CARGO_TARGET_DIR` is already set, take the library from that directory instead.
This is a native headless behavior test, not a graphical or original mod
comparison.
