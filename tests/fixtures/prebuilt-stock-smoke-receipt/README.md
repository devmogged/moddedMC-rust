# Stock prebuilt smoke receipt (#3115)

This is a **readiness validator**, not a passed graphical run or another game
scenario. The normal stock `tests/client/harness-smoke.txt` remains unchanged.
#5010 shipped the prebuilt producer/startup checks and demonstrated the actual
source-free offline runtime classpath, but did not execute the game. The
#5090 launcher correction fixes the default C1 Gradle argv before the JVM;
its four-mode argv regression did not establish a client join.

Use the existing [prebuilt client preparation and isolated harness guide](../../../docs/CLIENT-HARNESS.md)
on a separately authorized compatible machine. Verify the exact matching
host/bot/harness, ordinary already-built mod archive and current
#5090-inclusive launcher source. The two project-owned JARs and their
independently pinned bundle SHA and full source commits do not replace the
approved complete stock offline Java25/Gradle9.9.1/runtime cache, graphical
slot, fresh profile/token, or build/disk checks. No new downloads, actual
client launch or producer invocation are part of this fixture.

After an actual fresh **single** stock harness smoke run finishes, retain
the original owned run directory (not only its summary). Supply the **actual
independent** original producer archive digest and Companion/testkit
commits, not values copied back from the runtime receipt:

```text
python scripts/check_prebuilt_stock_smoke.py <owned-run-directory> --bundle-sha256 <producer-sha256> --companion-commit <40-hex> --testkit-commit <40-hex>
```

The checker requires:

- Exact source-step line/command PASS receipts, actual same-client
  join/disconnect/reconnect and monotonically later client ticks, real
  diamond model and capture report, actual command-owned persisted leather
  chestplate and both server console artifacts.
- Runtime `client/client-bundle.json` origin/schema and requested independent
  three pins, complete fingerprints/JAR identities and stock runtime
  versions. `client/companion-build.json` must identify the same staged
  Companion JAR/input/source/version and prebuilt-bundle origin, not a local
  cache or Gradle build. The retained actual launcher verification line
  must match that exact independently supplied archive hash.
- Actual `client/game/logs/latest.log` with **two** Companion protocol-1
  configuration-answer epochs and verified hashed-manifest materialization
  in each. The hashed bit must be set and ZIP-only bit clear; the HTTP/game
  verified receipt must agree with that epoch's game-transport capability.
  A repeated first-epoch success cannot replace a missing second epoch.
  HTTP or same-connection hashed delivery both qualify; any explicit
  timeout/fallback ZIP receipt refuses qualification. Require the same full
  SHA-256 manifest on both unchanged-pack stock connections.
- Initial renamed `server/console-1.log` and restarted `server/console.log`
  must each show one real native boot, positive loaded mod count and served
  pack SHA-1 with unchanged count/ZIP hash. Hash the corresponding actual
  generated `server/cache/moddedmc/resource-pack-manifest-<digest>.json`
  metadata file and require its bytes equal the verified client manifest
  digest. Record its `pack_version` (server ZIP SHA-256 identifier) and
  catalog entry count. This reads metadata, not the ZIP, its textures or
  audio. The screenshot is checked for retention; the actual native
  harness already checked successful nonblank capture, and this validator
  does not inspect or render images.

This uses only fixed bounded local paths below the retained owned run,
rejects linked/reparse artifacts and malformed or incomplete receipts. A
classpath-only old receipt or synthetic PASS is not a real game result. The ordinary
synthetic tests use invented logs and receipt metadata to check wrong
origins, stale/missing/reordered epochs, fallback, hash/pack mismatch,
missing smoke steps and artifact path guards. They are not a game result
or a cryptographic proof of log authenticity. The existing ordinary Scripts
sparse checkout omits `tests/client`; its synthetic scene is exact stock
source with a local Git tree identity check (no omitted blob retrieval).
Full checkout tests compare directly with the actual file, and normal
receipt validation always reads the checked-in scenario. Independent artifact
provenance and the actual graphical/harness run remain prerequisites;
missing/incomplete evidence is unqualified, not a reason to bypass them.
Keep #3115 open until that actual acceptance.
