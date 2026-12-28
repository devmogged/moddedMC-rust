# Isolated wiki reminder record controls (#201, #5719)

**Authored synthetic inputs and offline receipt checks only. None of the four
runs has been executed.** No actual player, notification, URL visit, user
save or current gameplay result is asserted.

The product draft #5719 changes only malformed *present* native reminder JSON
admission. The existing missing/valid/duplicate behavior and write-before-chat
order remain unchanged. Native `write` is in-memory admission; normal stopping
and exact stopped bytes are distinct custody checks.

## Required future paired observations

Use separately built, verified old product (`wiki_reminder.rs` blob
50ab4e54) and candidate product (exact #5719 product blob 5b266ec9). Both must
use the same exact current 26.4.1 host, bot, testkit/launcher and engine
`d06740ebd2739f98afb125ea2f076abf1cb89037`, same seed, same config, and one
independently matched ordinary Saints package; no additional mods/assets,
personal launcher/profile, public relay or public server. Retain source and
artifact hashes and build receipts separately. Each arm gets an independently
fresh owned run root and unused loopback game port; avoid automatic pruning
by using four distinct roots. Future authorized execution only:

```text
moddedmc-harness client tests/fixtures/saints-wiki-reminder-record/malformed.txt --subject <matching-host> --bot <matching-bot> --subject-mods <exact-old-package-dir> --client-launcher <matching-isolated-launcher> --run-root <fresh-old-mal-root> --port <unused-port>
moddedmc-harness client tests/fixtures/saints-wiki-reminder-record/malformed.txt --subject <matching-host> --bot <matching-bot> --subject-mods <exact-candidate-package-dir> --client-launcher <matching-isolated-launcher> --run-root <fresh-candidate-mal-root> --port <different-unused-port>
moddedmc-harness client tests/fixtures/saints-wiki-reminder-record/valid.txt --subject <matching-host> --bot <matching-bot> --subject-mods <exact-old-package-dir> --client-launcher <matching-isolated-launcher> --run-root <fresh-old-valid-root> --port <different-unused-port>
moddedmc-harness client tests/fixtures/saints-wiki-reminder-record/valid.txt --subject <matching-host> --bot <matching-bot> --subject-mods <exact-candidate-package-dir> --client-launcher <matching-isolated-launcher> --run-root <fresh-candidate-valid-root> --port <different-unused-port>
```

The existing graphical harness is used only because its opt-in `world-file`
fixture copies to a fresh owned world before boot (scenario.rs 1fe2f724,
process.rs 6a5cae3b L418–432). Its launcher starts but no graphical player joins
and no GUI is observed. These scenes are outside automatic client discovery.

- Both malformed arms use the same **161-byte synthetic NBT** preimage
  `malformed-input.nbt`, never a real save. Host saved_data.rs 92b7f1cf
  L665–688 and L753–792 use one flat NBT compound of byte-array records;
  the actual mod's exported `saints-dragons` ID plus key gives
  `saints-dragons:wiki_reminders`. It contains one valid 16-byte UUID entry
  followed by a malformed 15-byte entry in JSON, and the separate inert
  `fixture:wiki_sentinel` byte array. Before each launch retain hashes of
  this exact tracked synthetic input, config and scene; confirm the exact
  fixture staging and matching build provenance. Old arm should issue one
  wiki reminder and replace the key with the singleton exact new UUID.
  Candidate should issue no wiki reminder and preserve the exact entire
  malformed key bytes. Both must preserve the inert sentinel. We compare
  those exact keys only, not a whole archive that can legitimately contain
  other mod records.
- In each separate pristine valid arm, WikiValid first join should yield one
  reminder, then a **normal cold server restart** and same exact UUID should
  yield none. A new named WikiOther after that restart should yield one.
  No fixture seeds a valid record and no action replaces it. Final stopped
  record must encode exactly the two generated UUIDs in the existing sorted
  JSON set. The source gate stages the same explicit true wiki setting in all
  four arms. No other player is permitted to join; no real link is opened.
- Each peer identity is established by the authored offline UUID condition
  and its unique console receipt, not merely the peer name. Pinned d067
  login_start.rs 325c14a6 / net/mod.rs 0e0b2708 use offline MD5 name UUIDs.
  The actual server awaits the join callback after enqueueing initial position
  and before progressing incoming play packets (world.rs 49316d9f L8722,
  L8947 and core lib.rs 21d63123 L254–259). Current Bot::join (harness
  runner.rs 9605302d L507–522) waits for the ordered initial acknowledgement.
  Each separate `tellraw` chat fence follows that acknowledged join, then
  the existing bot `physics manual` path fences with a second acknowledged
  sequence before its local action. The actual owned process log reader is
  joined through normal stop/restart (process.rs 6a5cae3b L208–224).
  The current bot pump (main.rs 324cbb6a L650–651/1181–1187) prints ASCII
  system chat payload runs. Require exact joined/ack1/unique delivered chat
  fence/ack2/local action order and the positive wiki translation+URL metadata
  in one line before ack1 for the expected positive observations. Never open
  or retrieve that URL.
- Preserve complete report, raw per-boot server and per-peer logs and stopped
  archive for all arms. The authored terminal console rejection is deferred
  through normal stop; any missing/truncated/extra marker or nonpassing
  receipt fails. Do not substitute a successful package load or pure test for
  an actual observed run. A complete positive baseline on malformed input
  and both normal positive/negative controls in each product are mandatory.

The offline checker consumes the four **owned stopped** run directories (the
actual generated directories containing report.json, not their parents):

```text
python3 scripts/saints_wiki_reminder_receipt.py --baseline-malformed <old-mal-dir> --candidate-malformed <candidate-mal-dir> --baseline-valid <old-valid-dir> --candidate-valid <candidate-valid-dir>
```

It checks the exact authored steps/statuses, retained raw identity/fence and
notification observations, staged config, normal-stop log checks, and exact
owned-key/sentinel values. It only reads known bounded regular files. Source
tests use explicitly synthetic reports/logs/archives; they are **not a run**.
A passing checker alone is not proof of matching product, preboot artifact
custody, full transport delivery, cold durability across crashes, unrelated
archive contents, rendering/click behavior or a general repair mechanism.
Those boundaries, actual A/B artifacts and complete normal stopped receipts
remain required. Keep #5719 draft until real matched qualification.
