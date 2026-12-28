# Quark bare Ancient Tome loot-table readiness

This authored, **unrun** scene supplements the held bare identifier
normalization draft, without changing its production source or the
existing seeded stronghold-library/transaction scene. It does not
assume a historical random outcome on this current engine or a
particular shuffled chest slot.

The private deterministic DATA129.0 fixture defines two entirely new
`minecraft:dot_fixture/` loot-table keys with identical contents. No
vanilla loot table is replaced. Both have one roll in pool zero with a
zero-weight empty entry, and a distinct pool one with one unconditional
positive-weight stick. The config's only positive registration is the
**bare** `dot_fixture/quark_bare_tome,20` identifier; its two qualified
nonpositive entries are ignored as before. Quality zero makes the added
candidate positive independent of ordinary context luck. Its only
transform enchantment choice is Fortune, to witness actual nondefault
config selection as well as the table-specific transform.

The current d06740eb engine parser (3c082d4c) accepts the zero-weight
empty entry and integer weight/quality; generation (8665d6ac) appends
named registered entries to pool zero, filters effective nonpositive
weights, and directly selects a sole positive candidate. The unregistered
control has no positive pool-zero candidate; both tables' separate
stick pool independently proves actual custom table resolution. This
does not infer statistical outcomes from a seed, or measure configured
weight odds. The named load path formats namespace:path (75791c08,
d40c87cb), and the root roll's result transform runs after its loot
selection. The bound-one native Xoroshiro selection returns zero
(91cd94b8), and the current Fortune registry entry is max level three
(b13f82ef). The Quark transform creates a one-count owned tome with the
exact Fortune custom-data field. No existing gameplay or loot logic is changed by this fixture.

Two real Survival chest openings consume the pending deferred tables.
The first chest must contain exactly two distinct saved entries: a
transformed one-count tome with Fortune three and one stick. The second
must contain only its one-stick sentinel, no tome. Read-only conditional
markers check both identities/counts/list lengths and pending-table
state. Raw typed `data get block` reads query by exact item ID, never a
guessed slot. The actual d067 ordinary chest serializes pending
LootTable/seed without unpacking, and serializes nonempty Items only
after the ordinary open's named roll; the block data accessor reads
that saved state. No menu transfer, pickup, anvil cost/transaction or
loose loot custody claim. Both generated chest contents remain for
save and a second cold boot; the scene never reseeds or repopulates
them.

## Future verification (authorized isolated matched runtime only)

Use exact current matched private pack-dev host/bot and Quark package for
the held commit and engine gitlink, a fresh owned run directory with a
private unused game/pack port pair, and an existing supported disabled-
updater/no-outbound test environment. No external media, unrelated
launcher profiles, public relay or weakened platform admissions.
With those exact builds already available, from the repo root:

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-bare-tome-loot.txt -RunDir run/quark-bare-tome-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
python tests/fixtures/quark-bare-tome-loot/verify.py run/quark-bare-tome-proof
```

Use only an actually free port pair. Require the actual independent
scenario PASS (including its conditional identity and list-length
checks), both normal exits, exact host/bot/package SHA custody, complete
log and retained configuration/datapack bytes. The raw verifier requires
both same-package boots, correct ordered marker/save sequence, exact
unsuffixed count/level replies, and byte-identical staged config and
all three authored datapack files. The marker and numeric replies alone
are not a replay of the conditional paths, menu/exit or custody proof.
The separate positive/default real stronghold-loot and transaction scene
remains untouched and must be checked on matching artifacts. Synthetic
tests use only invented log lines. No actual loaded table, roll,
restart or gameplay acceptance has followed from adding this fixture.
