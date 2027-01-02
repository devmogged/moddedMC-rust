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

## Generate and retain checkpoints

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

## Activate one client template at a time

The [member template](../tests/client/fixtures/recruits-embargo-button/member.txt.in)
and [leader template](../tests/client/fixtures/recruits-embargo-button/leader.txt.in)
are intentionally not selectable by normal client fixture discovery. They are
plain text only. Never use a player world or download an unrelated save.

Only after the matching headless generator and clean stop pass, verify its
saved-data SHA-256 against the retained receipt and copy **only** that generated
file to `tests/client/fixtures/recruits-embargo-inputs/<role>.nbt` in a
disposable scratch checkout. Do not stage or commit the input file or materialized
scenario. From the frozen source root, materialize **only that role**:

```bash
role=member # or leader
case "$role" in member|leader) ;; *) exit 1 ;; esac
# Set expected_saved_sha256 from this role's clean generator receipt, never the other role.
input="tests/client/fixtures/recruits-embargo-inputs/$role.nbt"
scenario="tests/client/recruits-embargo-$role.txt"
test -f "$input" && test ! -L "$input" && test ! -e "$scenario" || exit 1
printf '%s  %s\n' "${expected_saved_sha256:?missing checkpoint receipt}" "$input" |
  sha256sum --check --strict || exit 1
cp "tests/client/fixtures/recruits-embargo-button/$role.txt.in" "$scenario"
```

Use the ordinary [isolated real-client runner](CLIENT-HARNESS.md) with only the
materialized scenario, the same exact Recruits package and verified compatible
server, then start a **fresh** server and graphical session for the other role.
The `world-file` directive stages that role's generated save before startup.
Stop on a wrong/missing input, wrong exact player name, or native leadership
status mismatch. The packet reply check relies on fresh chat history and the
leader script sending no embargo command. Archive the two input digests,
package/client/server identities, reports and screenshots from authorized
synthetic runs only. Keep local copies out of Git.

Both templates prove the actual `TestClient` identity and live blue membership,
open the same red details screen by an exact label, and check its title. The
member expects a present JSON field `button: null` (no matching visible widget).
The leader requires the exact label plus active and clickable flags, dispatches
one click, checks handling, and requires the exact native server message
`Current faction members embargoed` before confirming the faction list reopened.
A disabled, clipped or ambiguous widget, wrong role, wrong screen, unhandled
click or missing response is a failure. The existing graphical smoke test stays
unchanged. These templates have not been activated or run.
