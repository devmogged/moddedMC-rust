# Check release download links offline

The desktop updater, developer documentation and server messages must not
promise an asset which the selected stable GitHub release does not contain.
The release candidate workflow separately verifies the exact draft upload
set before publishing. This read-only check covers links in a source checkout
against a supplied release metadata snapshot; it does not run or change
that workflow.

From a trusted complete checkout, save the GitHub repository's latest-release
**metadata** (not any of its assets), then run the checker:

```sh
gh api repos/devmogged/moddedMC-rust/releases/latest > latest-release.json
python3 scripts/check_release_asset_links.py --latest-release latest-release.json
```

Only the first example command obtains a public JSON metadata snapshot. The
checker itself is offline. It reads literal own-repository HTTPS
`releases/latest/download/` URLs in README.md, the Markdown/HTML documentation
tree, native host and agent Rust source, desktop Rust source and the Tauri
configuration. It checks the exact canonical asset name, case, uploaded state,
nonzero size, unique asset identity and corresponding tagged download URL in
the supplied published stable release metadata. External repository links,
dynamically constructed URLs and general release-list links are outside this
literal check. A URL-only quoted value, inline code span or angle autolink is
checked through its complete closing delimiter; conventional Markdown link
destinations also admit an explicitly quoted title, not arbitrary suffix text.
A malformed suffix inside a URL-only value cannot be truncated into an
existing asset. Longer prose messages
use ordinary delimited URL tokens. Missing source scope, malformed metadata
or ambiguous own URL components fail closed. A nonzero exit identifies the missing asset and
source line(s).

When qualifying a distribution, explicitly request the companion asset even if
the install instructions currently avoid a stale hardcoded asset URL:

```sh
python3 scripts/check_release_asset_links.py --latest-release latest-release.json \
  --require-asset moddedmc-companion.jar
```

The checker does not download any release payload, create or publish a release,
or add a required CI/production gate. A successful result verifies only
metadata membership as captured by the caller: it does not confirm that the
snapshot is still the live latest release, that a download returns the stated
bytes, or that the available JAR is compatible with a running server. Use the
matching host-provided or source-built companion until a matching published
release is independently verified. Refs #2628.
