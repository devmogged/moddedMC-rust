# Explicit Creative catalog visibility fixture

This synthetic native owner registers two ordinary model-backed items. With the
optional `moddedmc:items` v1 suffix it hides exactly one, rejects duplicate,
missing, vanilla and previously registered foreign owner IDs. With an older
host it deliberately preserves both registrations and lets both list entries
pass. The same exact fixture library is intended for the paired comparison.

The fixture package must have ID `abi_creative_visibility`, version `0.1.0`,
ABI 1, dependency `alexs-mobs` and the native library for the tested host.
Copy the checked-in `resources/assets/` tree into its archive. For the paired
test only, add `alex-creative.json` as
`assets/alexsmobs/moddedmc/creative.json` to a fresh copy of the matching
normal Alex's Mobs package. Refuse if the destination entry already exists.
This is a deliberately supplied synthetic catalog, not the released Alex's
Mobs creative tab or an original-art claim.

Run `tests/scenarios/host-item-creative-visibility.txt` with those exact packages
on separate fresh hosts, then compare their actual served resource-pack ZIPs
with `scripts/creative_visibility_receipt.py OLD.zip NEW.zip`. The client fixture
`tests/client/host-item-creative-visibility.txt` is a separate current
Companion graphical gate.
