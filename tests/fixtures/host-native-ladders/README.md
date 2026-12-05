# Native ladder capacity fixture (#338)

This fixture supplies eleven native ladder registrations so the three Create
ladders can exercise both dedicated and shared wire states. It is test-only.
The default build has synthetic colored models; the `quark-release` feature
uses the eleven exact Quark 4.1-489 ladder IDs and released model references.
It deliberately does not supply Quark recipes, fuel or material-specific sounds.
Never install this fixture with a Quark build that already registers those IDs.

Use the worker's existing target and build gate:

```powershell
& <build-gate> cargo build --manifest-path=tests/fixtures/host-native-ladders/Cargo.toml --package=zz_ladder_fixture --locked --offline
& tests/fixtures/host-native-ladders/pack.ps1 -Library "$env:CARGO_TARGET_DIR\debug\zz_ladder_fixture.dll" -OutDir target/mods
```

Run `tests/scenarios/host-native-ladders.txt` with Create and the fixture,
and `tests/client/host-native-ladders.txt` with those two packages staged
in an isolated subject directory.

For the release test, build with `--features=quark-release` and pack with
`-OutDir target/mods/release-ladders -QuarkRelease`. Stage the current Quark
package (without ladder registrations) as `target/mods/release-ladders/quark.mmc`.
Set `MODDEDMC_ASSET_JARS` to the local Create 6.0.10 and Quark 4.1-489 jars,
separated by the platform path separator. Run
`tests/scenarios/host-native-ladders-quark.txt` and the corresponding
`tests/client/host-native-ladders-quark.txt` with Create, Quark and the
release fixture in the isolated subject directory. No release assets are
committed.

For #2029 build the fixture with `--features=mixed-sound` instead of
`quark-release`. It registers the released iron ladder's metal break/place/hit
and ladder step/fall profile, a ladder-sound profile on a shared carrier, and
a solid fall probe with the same ladder fall event so that landing is testable.
Run `tests/client/host-mixed-block-sounds.txt` against the three staged packages.
