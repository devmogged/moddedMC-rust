# Configured combat acceptance (Saint's Dragons 0.9.88)

These opt-in synthetic scenarios use the stock Rust module, with no original asset overlay. Package the exact draft and use a source-compatible server and matching bot. Run each in a different **new** disposable run directory; do not run these on a player save or alongside another server occupying the same port.

| Scenario | Independent control | Native outcome checked |
|---|---|---|
| `saints-dragons-configured-melee` | Same-file helmet armor 23; real sword attack damages an ordinary Ravager | A zero configured Dragonlord multiplier leaves a native armor-zero Ignivorus at 450 HP. |
| `saints-dragons-worldroot-startup-config` | Same-file armor, vanilla Diamond Sword and untouched Worldroot Pickaxe agree with their defaults | Worldroot Sword equipped in main hand reads damage 22.5 and speed 2.75; offhand-only leaves the base values 1 and 4. |
| `saints-dragons-worldroot-tag-replacement` | After enabling a test datapack and restarting normally, count-only `clear ... 0` witnesses effective item membership and presence | The included Pickaxe still applies the zero bonus; the removed Sword deals ordinary melee damage to the same armor-zero Ignivorus. |

From repository root, after safely staging a loopback-only offline server config in the chosen run directory, pass the matching paths and unused game port to the normal harness. Set `$server`, `$bot`, and `$mods` to those paths. Example:

```powershell
pwsh -NoProfile -File scripts/scenario.ps1 -Scenario tests/scenarios/saints-dragons-worldroot-tag-replacement.txt -RunDir run/saints-worldroot-tag-check -Port 26924 -Compression -RequiredMmcCount 1 -Exe $server -BotExe $bot -ModsDirectory $mods -NoCache -Keep -FailFast
```

Use the documented test config controls for the launcher you select. These cases stage only the mod's TOML and, for tag replacement, a one-tag synthetic datapack. They do not configure server network/authentication/updater defaults for you. Do not use `-Fresh` on a pre-staged isolated server config.

The gameplay actions and fixture bytes come from retained live baseline/fix evidence. These wrappers use the harness's `config-file` directive instead of pre-staging the same TOML, require distinct post-hit console fences and exact attributes, and inspect the full teardown log. The wrappers themselves have been checked statically but not run. The tag case preserves the positive Pickaxe, the independently observed Sword exclusion and the actual hit; it does not verify foreign/vanilla tag additions, multipart targeting, dynamic item-attribute reload, or full-release parity.
