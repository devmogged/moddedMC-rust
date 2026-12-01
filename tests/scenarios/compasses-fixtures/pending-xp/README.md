# Paid-search acceptance (verified on current host)

The shared host now exposes a combined exact-stack data/tracker replacement and
XP-level debit, and Compass uses it when starting a search. The acceptance cases
are available through `run-compass.ps1 -Case xp-nature` and `-Case xp-explorer`.
Both scripts passed on 2026-12-01 with the 441121-byte debug package
(`7124A223B180D9666C71710723651933DA6803BE6365CD79A7CE55B4162AE9C9`).
The corrected fixtures verify persisted levels, tracker and wear after a
clean server restart. Explorer's first run failed an order-sensitive
message assertion; reopening the dialog checks the actual saved wear
instead of depending on arrival order.
The host operation provides an in-memory atomic admission transaction; crash
consistency across an interrupted disk save is a separate concern.

The runner stages config files under `config/compasses/` in a new seed-42 world,
and stages `weighted-group` for Explorer. The insufficient-funds response
contains `Not enough XP levels`, with no state, wear or level mutation.

Nature checks insufficient funds before and after a result, successful
per-target debit, replay resistance, stale same-ID replacement, creative
exemption and a zero-cost override at zero levels. Explorer checks group
cost versus actual-member find-next cost, a paid exhausted search with no
extra wear, insufficient funds, and free navigation/reset. Every XP assertion
queries the authoritative server rather than assuming a client update.
