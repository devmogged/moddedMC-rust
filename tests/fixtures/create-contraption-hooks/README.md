# Independent contraption hook consumer

Build from the repository root, with the isolated worktree target and the
machine-wide build gate. The fixture is a separate DLL, with a manifest
dependency on Create, not a crate linked into Create's tests.

```powershell
cargo build --locked --manifest-path tests/fixtures/create-contraption-hooks/Cargo.toml --target-dir target/fixtures/contraption-606
& tests/fixtures/create-contraption-hooks/pack.ps1 -Library target/fixtures/contraption-606/debug/create_contraption_hooks_fixture.dll -OutDir target/mods
```

Use a freshly packaged Create with the 6.0.10 release assets. Run
`tests/scenarios/create-addon-contraption-hooks.txt` with both packs; for the
real-client scenario, stage only `create.mmc` and `contraption_probe.mmc` in an
isolated subject mods directory and run `tests/client/create-addon-contraption-hooks.txt`.

The server scenario checks moved-removal notifications, foreign-state and
malformed-compound rejection without partial placement, restart while captured,
complete reciprocal restoration before either settlement callback, and restart
after settlement. The client scenario checks the rotated block models and
captures the stationary, moving and settled body for framebuffer inspection.
