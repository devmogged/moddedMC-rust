# Reserved dry leaf carrier fixture

This fixture uses the existing content and block-predicate interfaces. It registers one
plain opaque cube using the built-in stone model and two differently qualified states
with a shared built-in dirt model. No external assets are needed.

Run the isolated native console scenario `tests/scenarios/host-opaque-leaf-carriers.txt`.
Then use `scripts/check_opaque_leaf_catalog.py RUN_DIR` to validate the **actual generated
resource pack** against the allocator's persisted carrier assignments. Only the opaque
stone wire should be listed. The conflicting dirt wire, ordinary leaf replacements
(distance 7), and waterlogged variants must not inherit it.
The checker also requires one matching pack offer before native readiness in each of
the scenario's two independently successful normal-stop epochs. One warm/cold offer
or two offers in one boot cannot qualify the generated pack after restart.

The separate `tests/client/opaque-reserved-leaves.txt` scenario requires the matching
real Minecraft Companion and testkit. It compares the isolated and adjoining cubes,
stock stone, ordinary leaves, conflicting states and carpet across a restart. The
console/catalog proof does not substitute for that graphical check.
