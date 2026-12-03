# Global catalog acceptance

The Compass crate now has `global_catalog::GlobalCatalog`, a pure complete-
snapshot validator with explicit generating-dimension eligibility, duplicate
and invalid metadata rejection, live visibility filtering, and pre-debit
search authorization. The menu now reads the authoritative global registry
snapshot and independently checks the active world's locatable targets.
Existing local Explorer search admission also rejects an authoritative empty
structure-placement list (including groups with no placement entries) before
any XP charge. A generator placement lookup failure remains unavailable.

This pack has two registered structures but no structure sets or placements.
`aaa_compass_test:unplaced` is eligible by the stronghold biome holder set;
`aaa_compass_test:never_eligible` uses a deliberately empty biome tag. The
fixture is exercised by `tests/scenarios/compasses-global-catalog.txt`.
The scenario checks both tooltips after restart and verifies that neither
target starts a search, alters the tracker or spends XP. Run with the paid
Explorer config described in the scenario for the nonzero-cost assertion.
Do not substitute local placement enumeration for the global registry.

Acceptance coverage:

1. In the Overworld, the global biome catalog contains `minecraft:birch_forest`
   and `minecraft:basalt_deltas`; metadata identifies the Overworld and Nether
   respectively. Search for birch succeeds at (-287, 6), while a request for
   basalt deltas must be rejected without starting a job or clearing the
   previous result. If the UI makes unavailable choices informational rather
   than actionable, assert the absence of an executable action instead.
2. In the Nether, the same global registry is present, but generation metadata
   and current-dimension search authorization distinguish the two biomes.
   Preserve the previous Overworld tracker and reject stale actions created
   before the dimension transfer. No search or charge occurs on denial.
3. Enable `catalog-only` and restart. Both custom structure IDs must be present
   in the Explorer global catalog. `unplaced` has a nonempty Overworld biome
   intersection but no locatable placement; `never_eligible` has a known-empty
   generating-dimension list. Neither may masquerade as a valid current-world
   placement. Compare metadata with registry/biome holders, not locator sets.
4. Hide the custom IDs through a nested `c:hidden_from_locator_selection`
   tag, reload, and verify stale page/pick rejection. Restore the tag and
   verify they are visible again. Registry additions/removals themselves
   require a coherent generator reload or restart, not merely tag reload.
5. Unit-test a successful empty global snapshot separately from an unavailable
   snapshot. Never advertise a partial world-by-world union as authoritative.

The exact dialog representation and executable scenario assertions depend on
the generic snapshot API and the final stock-client UI. This is fixture data
and acceptance intent, not evidence of completed catalog support.
