# Authoring isolated Recruits embargo-button checkpoints

The [ordinary-member](../tests/scenarios/recruits-embargo-button-checkpoint-member.txt)
and [leader](../tests/scenarios/recruits-embargo-button-checkpoint-leader.txt)
scenarios create the same two factions in two **fresh** isolated worlds using
normal headless player commands. Both create a real blue member named
`TestClient` and a red target faction; only the leader scenario has `PeerBlue`
promote that member. They check the issued command responses, save normally,
cold-restart, and require that the same exact-case `TestClient` resolves the
blue membership and the expected leader. They do not test or invoke an embargo
and do not import a save or other player data. The existing faction embargo
gameplay scenario remains the separate behavior test.

## Identity prerequisite

Use the exact local offline Java harness, bound to loopback with
`online_mode = false`, no proxy/player forwarding, and no outside players. Use
a fresh run directory so its generated server configuration applies. The bot's
random UUID in the login packet is not the chosen identity: both the draft
Pumpkin `3e897675` and compatible-base Pumpkin `e9605e87` derive the server's
offline identity using UUID v3/MD5 of `OfflinePlayer:` plus the **case-sensitive**
profile name. The graphical launcher defaults to the exact same `TestClient`
name; its offline UUID is `a8e3b8cb-f791-306a-8dca-ff3caf568ea1`. Do not use
an account, real player name, online authentication or a forwarded UUID.
Only the headless PowerShell runner allows a bot to claim this synthetic
name; the graphical runner reserves it for its own client.

## Generate and retain checkpoints (not yet run)

Use a verified host/bot pair, freshly built Recruits archive from the chosen
server/API composition and a writable isolated checkout. Record source, package,
binaries, wrappers and shared steps digests, both raw logs and the two saved
data digests. Run serially from the repository root with distinct **unused**
run directory and port for each input:

```bash
for role in member leader; do
  case "$role" in member) port=26257 ;; leader) port=26258 ;; esac
  pwsh -NoProfile -File scripts/scenario.ps1 \
    -Scenario "tests/scenarios/recruits-embargo-button-checkpoint-$role.txt" \
    -Exe /local/verified-host/pack-dev -BotExe /local/verified-host/moddedmc-bot \
    -ModsDirectory /local/verified-recruits-mods \
    -RunDir "run/recruits-embargo-button-$role" -Port "$port" \
    -Seed 12345 -DefaultSimulationDistance 4 -Compression -NoCache -Keep -FailFast ||
    exit 1
done
```

Only use a checkpoint after all assertions and the final normal stop succeed.
The generated file is `world/moddedmc/saved_data.nbt` in that isolated run.
Do not stage the full world, account/player data, or any existing user save.
The fixture source is text only; no generated binary belongs in the PR.

For a later isolated graphical test, place one generated synthetic file at a
time under its scratch checkout's `tests/` and use the existing
`world-file <source-under-tests> moddedmc/saved_data.nbt` directive in a
graphical fixture. Confirm `/recruits-faction status` in the real
`TestClient` before opening the same `red` detail screen. Confirm
`Embargo current members` is absent in the ordinary case; in the leader
case require the exact widget's active and clickable states, click it once,
and assert the actual server chat reply `Current faction members embargoed`.
The older graphical smoke test only opens the faction screen. The two
checkpoint generators do not establish any UI, callback or rendered result.
