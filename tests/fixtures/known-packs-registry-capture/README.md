# Known-packs registry packet receipts (future engine #622)

This is an opt-in observer in `moddedmc-bot`, not an executed scenario or a new
engine qualification. Keep the app's pinned engine unchanged. A later paired
runtime test requires a separately qualified engine including
[mmc-engine #622](https://github.com/devmogged/mmc-engine/pull/622) and an exact
matching bot. No fixture downloads or original assets are required.

For an isolated future stock 26.3 protocol run, opt in with
`MODDEDMC_BOT_CAPTURE=1` and exactly one
`MODDEDMC_BOT_REGISTRY_CAPTURE=empty` or
`MODDEDMC_BOT_REGISTRY_CAPTURE=advertised-core`.
Without the latter, the historical bot remains unchanged: an empty known-packs
answer, no configuration capture, and play tag updates omitted from the ordinary
capture.

* `empty` keeps the normal empty known-packs answer while recording the actual
  advertisement.
* `advertised-core` selects only the single actual offered tuple whose namespace
  is `minecraft`, ID is `core`, and version is the bot's pinned
  `CURRENT_MC_VERSION` string. The offer must decode exactly. Missing,
  malformed, duplicate and trailing-byte offers fail closed. This is a protocol
  emulation of the server's known-core selection branch; the bot does **not**
  load vanilla core registry resources and it does not represent an unaided
  stock Java client acknowledging a pack.

Use a fresh owned run/current working directory and distinct stock player names
for every connection. On configuration finish, after the bot sends the normal
finish acknowledgement, the observer exclusively creates
`bot-NAME.empty.config.packets` or
`bot-NAME.advertised-core.config.packets`. The phase and selected mode are
separate from the existing play capture. A successful play join is still
required; an incomplete/error run is not acceptance. The file holds only
received configuration Known Packs, Registry Data, Update Tags and Finish
Configuration frames, in that order, with the same big-endian framing as the
existing play capture: signed i32 packet ID, u32 payload length, exact payload
bytes. The observer bounds the total to 32 MiB and registry headers to 128
distinct IDs; it rejects missing/duplicate/out-of-order phases, duplicate
registry IDs, malformed offer and header counts, or a nonempty finish payload.
It intentionally captures opaque registry/tag bodies rather than claiming full
NBT or tag semantics. A future independent verifier must decode the complete
received bodies, with no ambiguous matching by substring or packet length.

In either opt-in mode, play `UPDATE_TAGS` is retained in the normal
`bot-NAME.packets` fence windows, using the existing 32 MiB budget. All other
ordinary play capture exclusions remain. As before, a normal fence flushes the
play window; the configuration file is never overwritten automatically.

Future acceptance (not yet run):

1. Fresh 26.3 no-mod world, two distinct successful peers per answer mode,
   same datapack version. Decode the exact current configuration registry and
   tag semantic tables. Compare genuinely equivalent peers semantically, not
   assumed cache-hit timing or incidental wire order.
2. Enable a higher-priority synthetic ordinary datapack that changes a known
   noncombat registry entry and named item/block/mob-effect tag membership.
   Verify server reload acknowledgement and actual changed state, two
   subsequent new peers in each mode, the live play effect-tag update for
   already-connected 26.3 peers, and unchanged unrelated controls. Do not
   infer client registry changes from server commands or packet lengths alone.
3. Cold clean restart with the revised pack still active; repeat complete
   received-table checks. The known-core protocol-emulated response is
   distinct from a real Java client resource-loading proof. Older client
   protocol translation and actual cache-hit performance remain separate.

Synthetic tests exercise the pinned protocol writers, exact offer selection,
phase filtering and raw framing, malformed/duplicate/overflow refusal, play
tag retention and exclusive evidence file creation. They do not start a
server or establish any future live cache behavior.
