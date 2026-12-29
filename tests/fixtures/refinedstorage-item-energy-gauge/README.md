# Opt-in Refined Storage wireless long-gauge observations (#2075)

**Authored inputs and assertions only. Neither scene has been run.** The native
consumer registration was merged as #5125; the generic long-gauge capability
and its numerical tests are #5012. The existing paid Grid and Monitor scenes
`tests/client/refinedstorage/wireless-item-energy.txt` (`40cd7c8d`) and
`wireless-monitor-energy.txt` (`79c67c1f`) are unchanged. They retain their
separate opening/debit/task/reconnect controls and are not qualified by this
new fixture.

Use explicitly matching, independently verified 26.4.1 host/bot/harness,
Companion and testkit on engine `8619917b0f2ba9c49119889b81b03e6a001c09d1` and
one exact ordinary Refined Storage package. Require the existing isolated
stock profile and machine-wide graphical slot, independently checked build
provenance, separate fresh owned run roots and loopback ports. No personal
launcher/profile, external addon, source asset JAR or public server. These
scenes are outside automatic `tests/client` discovery. With separate future
authorization, the existing harness accepts:

```text
moddedmc-harness client tests/fixtures/refinedstorage-item-energy-gauge/enabled.txt --subject <matching-pack-dev> --bot <matching-bot> --subject-mods <isolated-exact-pack-dir> --client-launcher <matching-isolated-launcher> --run-root <new-owned-enabled-root> --port <unused-game-port>
moddedmc-harness client tests/fixtures/refinedstorage-item-energy-gauge/disabled.txt --subject <matching-pack-dev> --bot <matching-bot> --subject-mods <isolated-exact-pack-dir> --client-launcher <matching-isolated-launcher> --run-root <different-new-owned-disabled-root> --port <different-unused-game-port>
```

Do not reuse one run directory for the other startup. Use the same exact
artifact hashes and stock English locale/ordinary tooltips for both. The
authored `config-file` inputs differ only in `requireEnergy`; both set
Grid capacity 9,000,000,000 and Monitor capacity 9,223,372,036,854,775,807.
Confirm the actual staged config bytes and selected package, native boot and
verified Companion resource delivery for each connection. A config parse
fallback, an unavailable interface, unexpected replacements or old cached
catalog do not qualify.

## Exact current scope

- In the enabled run, console-authored ordinary Grid and Monitor items
  independently witness absent, zero Long, half capacity, full capacity and
  an invalid Int tag. Exact server inventory predicates precede each client
  observation. The separate creative items have valid marked Long preimages
  but no gauge registration. No actual item energy is paid or charged by these
  synthetic inputs.
- Actual `read_screen` on the stock inventory must return its actual vanilla
  Compass carrier and the exact logical item model, count one,
  visible/width/color, and complete plain tooltip string list. The stock
  wire projects the native item to its carrier and preserves its registry
  key in `ITEM_MODEL` (pinned engine `23a80e12`, `vanilla_stack`); the actual
  Testkit `include_item_properties` returns that model and the Companion
  gauge selector reads it. The preceding server predicates still require
  the actual logical item ID. The current testkit calls the actual `ItemStack` gauge getters and
  `Screen.getTooltipFromItem`; the existing generic
  `tests/client/host-item-energy-gauge.txt` (`9201c712`) exercises this exact
  assertion grammar. Zero is red and visible, half is yellow width seven,
  full is green width thirteen. The Monitor's Long.MAX tooltip uses ∞;
  the authored half value 4,611,686,018,427,387,904 is an exactly retained Long
  with the existing floating display percentage. Wrong-type, creative and
  disabled cases must show no extra bar and no gauge tooltip.
- The enabled run uses one normal cold restart after both ordinary half
  values are marked in independent slots. Seeing the same exact typed Long
  and marker on reconnect, without another replacement command, and the same
  observed bar/tooltip are required. The disabled scene is a **different
  fresh startup**, not a live edit to the immutable settings.
- Preserve both complete raw server/client/harness reports, all unique
  `RSG_...` receipts in order, exact observations, successful normal stops
  and verified resource delivery. The deferred log guard scans every owned
  boot including the previous stopped console and rejects known pinned native
  map/chunk/entity/region save errors even if the wrapper exits normally.
  The static source test checks authored
  controls, not a run. A failed assertion, a package receipt alone, or an
  old generic capture is not acceptance.

The testkit returns computed native ItemStack bar/tooltip output, not raster
pixels or tooltip component styling. The original issue still requires real
matched observations, default and actual charge/debit/return/restart controls
using the existing paid scenes, and any independently requested graphical
style/pixel checks. Do not infer payment, item custody, actual charging
(in particular the separate provider's i32 limit for oversized capacities),
or full #2075/#46 release parity from this fixture.
