# Live recipe selection identity

Build the fixture with the worktree build gate and stage its DLL at
`target/fixtures/abi_recipe_selection.dll`. Supply the native Polymorph
package in `target/mods/polymorph.mmc` to enable the ordinary engine choice
paths; the fixture only reads the effective identity.

`tests/scenarios/abi-recipe-selection.txt` checks the 2x2 and 3x3 menus,
the Crafter, smithing and all three cooking machines, including default,
empty, unsupported, equal-output and persisted choices, then removes the
selected datapack definition while the inventory menu remains open.
