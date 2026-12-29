# Import and verify a native port

Use Python 3.11 or newer. Point the importer at a local release you have verified. It never loads Java classes, copies art or writes to the port by default. Check redistribution rights before committing any data. Keep the JAR and reports under ignored `cache/`.

## Inspect one mechanic

For an existing port, start from a question about the player's experience. For example, find the Galena Gauntlet return path and the checks already written for it.

```sh
python -B scripts/mmc_port.py next alexscaves gauntlet
python -B scripts/mmc_port.py slice alexscaves 'Galena Gauntlet absent' --jar cache/alexscaves-2.0.2.jar
python -B scripts/mmc_port.py checks alexscaves 'Galena Gauntlet absent'
python -B scripts/mmc_port.py slice alexscaves --jar cache/alexscaves-2.0.2.jar --owner MagneticWeaponEntity --method m_8119_ --callers
python -B scripts/mmc_port.py guide 'menu dimensions'
```

1. `next MOD [TOPIC]` lists unchecked entries in checklist order. Use a crate name, mod ID or exact heading. Use `--all` to include completed rows. A quoted `'@key'` from this output identifies the same heading and label after line moves. A rewritten or duplicate label requires a fresh selection. Record newly discovered mechanics even if the percentage falls.
2. `slice MOD 'TOPIC'` works without a JAR and even without hook mappings. An exact row adds the end of its notes and its linked scenarios. Multiple hits stay separate. Repeat with a quoted key for one row. A checklist or hook link documents intent. A filename match only suggests where to look. Inspect both successes and gaps before adding tests. Each displayed Native fixture gets a read-only v3 syntax check. A parser refusal can indicate an unsupported runner. No server or game starts.
3. Add `--jar PATH` for the release digest, comparison with the port lock, likely classes, actual descriptors, local call targets and SDK candidates. Verify a mismatch before treating existing work as applicable. Separate dependency JARs and mixed-release policies need independent inspection. Omit the topic with `--owner CLASS` to inspect a specific internal class name. A unique basename also works.
4. Use `--method NAME` or quote an exact signature such as `'pay(I)I'` for overloads. The importer shows up to 24 normalized operations, starting at zero. Use `--offset` to continue. This is a static view. Strings are elided, unsupported instructions can appear as `?`, and some bodies with exception handlers are unavailable. The optional `--callers` pass scans the release for incoming references and writers to fields the method reads. It can miss virtual dispatch, reflection and calls from other releases. No incoming edge does not imply unused code.
5. Check the candidate Rust and SDK file locations. The search uses names, simple receiver types and known Java mappings. It cannot establish Rust type resolution, behavior or parity. Use the existing [generation plan](#plan-a-new-port-or-update) before writing custom code. Keep generated paths under their existing ownership. Bind reviewed handlers and qualify the exact kit.

Read `java.work.helpers_first` before translating a large method. Follow `caller` and `at` back to the selected method (ID 0). Read `needs` in dependency order and review cycles together. A lambda or reference can be stored without being invoked. Branches, writes and nearby operands are instruction locations. Confirm control flow, stack values and the actual target of virtual calls separately. Check `omitted`, `limits` and unresolved or opaque bodies before assuming the picture is complete.

For a long method, pass a topic alongside `--owner` and `--method`. Inspect `java.method.topic_sites` for matching members, then pass an instruction index to `--offset` to focus the operation window and helper search there. Names and nearby writes can suggest a path to inspect. Check the actual branch and earlier returns.

Before building, run `checks MOD '@key'` on the working tree. It uses all explicit checklist and hook links for the row. Add or supply your own exact `--native NAME` or `--stock DIR/NAME` arguments without the extension. Filename guesses never enroll cases. Check every page, `unlinked` lane, issue and omitted case. Missing links call for a coverage review. Add `--mods-directory KIT` for package and dependency checks. A stock case without a declared kit needs an explicit kit before grouping. `setup_leads` points to possible owners of resources used by setup commands. Verify the actual providers before selecting the kit.

The `checks` exit code covers the entire selection, including cases outside the displayed page. Empty selections, fixture errors, missing kits, standalone-only cases and unparsed stock syntax return nonzero. Read `blockers` and `first_issue.offset` even on failure. To keep independent cases moving, rerun their explicit `--native` or `--stock` names without the combined topic. A single valid lane can pass preflight. Check `unlinked` separately for missing coverage. The audit's `check_outcomes.false_success` counts older zero exits with incomplete checks.

Add `--harness PATH` with a trusted local `moddedmc-harness` to parse all selected client fixtures. Check `unchecked_stock_syntax`. The same option on `slice` covers only displayed links and suggestions. Even without `--harness`, stock preflight runs deterministic checks before binary/kit hashing, Companion builds or launches: connected `restart`/`join`, `reconnect` before `join`, bare-integer `cmd tp`/`teleport TestClient` X/Z `+0.5` centering contradicting an immediate `client wait_position` beyond its Euclidean tolerance (reporting every bad pair with exact `.0` fixes), and deterministic Testkit/harness argument bounds (`slot_click`, `slot_drag`, `hotbar_select`, `wait_ticks`, `camera`/`teleport`/`wait_position`/`look_at`, `assert_result`, duplicate `screenshot` names, held-key conflicts, landing arming, and integer block probe coordinates). Direct client verification (`--verify-client`, including `--list-scenarios`) and `--prepare-stock` run these checks before building mods or hashing kits, keeping independent valid fixtures runnable. A `single` case needs its own run, `fresh` needs a new client, and `reuse` still requires warm qualification. Review rig and asset requirements separately.

Use each group's `selection_args` in [cohort preparation](#dispatch-an-admitted-cohort). `--mechanic MOD '@key'` resolves the full linked lane on the clean revision even when the preview spans pages. Mixed groups need separate `--scenario NAME` lists. Compare package sets, authored seeds and boots. For `pwsh-v2` add `--pwsh PATH` to Native preparation and check the full PowerShell script. Only the capsule inputs were inspected. Native Python v3 also admits initial, bounded JSON datapack directories under `tests/fixtures/`, with a tracked `pack.mcmeta`, distinct lowercase destinations, and all tracked regular members frozen into the capsule. Other datapack layouts or late staging and implicit kits still need the ordinary `scenario.ps1` path or revised fixtures. The preview cannot prove gameplay.

Use `--limit 1..12` to control the number of hits per section. For `next`, `checks` and `diagnose`, `--offset` skips results. For `guide` it skips lines within the best matching section of this guide. The commands use the checkout containing the script. Explicit file arguments resolve from your working directory.

## Recover stock inputs

Check a new machine before queuing work across checkouts. Use the approved isolated Gradle home.

```sh
python -B scripts/mmc_port.py stock-inputs --gradle-home HOME
```

The command checks the wrapper marker and launcher, the Minecraft 26.4.1 client JAR, asset index 36 and every unique indexed object. It reports missing and changed files separately. A missing or changed index leaves the expected object count unknown. The audit records counts only. Stock Companion preparation checks these inputs once before the build.

For authorized private recovery, run `python -B scripts/mmc_port.py stock-inputs --gradle-home SOURCE --stage-to NEW` locally. Choose a fresh directory outside a checkout or inside an ignored parent such as `cache/`. Both the temporary copy and the final directory must stay ignored. Staging reads only the pinned game files and publishes the verified subset under `NEW/caches/fabric-loom`. It excludes Gradle configuration, credentials, wrappers and libraries. Keep game files private. Never run the harness against a personal Gradle home.

If the isolated worker has the exact client and index but lacks asset objects, make one reusable set of private parts on the authorized source machine. Choose a fresh ignored directory.

```sh
python -B scripts/mmc_port.py stock-inputs --gradle-home SOURCE --export-assets cache/private-parts
```

Each part contains only verified objects ordered by digest, with aliases stored once. Its name is the pinned index SHA-1 followed by `-XX.part`, where `XX` is a two-digit prefix listed under `required_parts` on the worker. Keep these game files private. Transfer only the requested parts over an authorized private channel to local storage on the approved worker. Neither command uploads files or mounts a drive.

```sh
python -B scripts/mmc_port.py stock-inputs --gradle-home WORKER_HOME --restore-assets LOCAL_PARTS
```

The worker derives destinations, lengths and hashes solely from its pinned index. Only missing objects can be installed. The destination needs hard link support for atomic publication. A partial transfer retains verified objects and reports missing or invalid parts. Supply those parts and rerun the command. Investigate any changed object separately. The final check still requires the wrapper and every object. The queue checks these inputs before accepting a qualification chain and the stock runner rechecks before launching. While blocked, submit independent Native plans separately.

For an authorized Drive-free Modal restore, the Colab bootstrap defaults to the checkout's ignored `/content/mmc-public-pilot/cache/stock-gradle-home`, not an unignored input directory. An explicit `--gradle-home` must be private (ignored or outside a checkout). Restore only the existing approved Colab Secret/config and verified SDK first; use `colab_bootstrap.py --skip-stock --skip-pip` when that SDK is already installed. Before any volume access, isolate the explicitly approved profile and config, remove ambient Modal token, server and environment overrides, hydrate the official SDK workspace and require its name to match the approved identity. Use an independently recorded full SHA-256, the exact private volume and archive path, and the explicit profile. Do not use an implicit first profile, an unpinned archive or a broad account search. Stop if identity or the terminal result is unconfirmed. Keep private identities and pins out of source control. Clear alternate source variables `MMC_STOCK_ASSETS_PARTS_DIR`, `MMC_STOCK_ASSETS_ARCHIVE`, `MMC_STOCK_ASSETS_DRIVE_ID` and `MMC_STOCK_ASSETS_URL` for this Modal-only invocation. For example, after the verified identity and isolated environment are established:

```sh
python3 -B scripts/mmc_port.py stock-inputs --gradle-home HOME --auto-recover --modal-volume VOLUME --modal-profile PROFILE --modal-remote-path ARCHIVE --archive-sha256 SHA
```

A successful restore must verify the client, index and every unique indexed object. Do not overwrite or re-upload a verified private backup merely to recover a worker. Provision the pinned wrapper, JDK and dependencies separately. Follow the [offline client checks](CLIENT-HARNESS.md) including `--offline -p client-testkit verifyStockRuntimeArtifacts`. Only a real stock run can qualify gameplay.

For recovery of the separate Linux x86-64 Stock 26.4.1 code cache, use an independently reviewed inventory from the fresh project-only Gradle 9.9.1 home after the actual offline runtime and Companion gates pass. Gradle's [portable dependency cache](https://docs.gradle.org/current/userguide/dependency_caching.html#sec:cache_copy) includes both downloaded files and resolution metadata: copying a JAR alone is not sufficient. Stop its Gradle writers before taking the inventory or staging the archive; never copy a personal Gradle home, init scripts, credentials, logs, arbitrary caches, or game assets. The runtime manifest has the exact fields `schema: 1`, `minecraft: "26.4.1"`, `gradle: "9.9.1"`, `jdk: "25.0.5+8"`, `platform: "linux-x86_64"` and `files` (sorted exact objects with `path`, `size` and lowercase `sha256`). Include only the reviewed portable `caches/modules-2` dependency file/metadata paths (exclude Gradle locks and `gc.properties`), the exact original immutable custom metadata cache leaf `caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json` plus the exact server code JAR (never the mutable global or default version-info manifests), the exact separate Loom direct Maven cache `caches/fabric-loom/fabric-api/fabric-api-0.170.0+26.4.1.pom` (byte-identical to the pinned Gradle content-addressed POM, not regenerated on offline restore), and the two exact PF-EMI files under `mmc-pf-emi-repo/maven/modrinth/pf-emi/GMv7pih4/`. The explicit mirror input supplies only that verified pair; the archive does not contain a general Maven repository.

```sh
python -B scripts/mmc_port.py stock-inputs --gradle-home /repo/cache/stock-gradle-home --stage-runtime-archive /repo/cache/stock-26.4.1-runtime-gradle-9.9.1.tar --runtime-manifest /repo/cache/reviewed-runtime-manifest.json --runtime-manifest-sha256 <approved-manifest-sha256> --runtime-pf-emi-mirror /repo/cache/exact-pf-emi-mirror
```

The archive is private and non-overwriting. Verify an independent fresh private home by restoring the already-verified asset archive and this exact runtime archive, with the actual pinned wrapper and JDK separately provisioned. For future resets, first restore the existing separately approved game asset archive and independently verify the client, index and all 5,404 objects in a new project-only private Gradle home. Then the existing bootstrap can opt into the separate runtime archive from an explicitly named private Modal profile/volume/path and pinned archive SHA-256, independently reviewed manifest SHA-256 and exact archive byte count. The exact first USTAR manifest is verified separately and retained without overwrite inside the private restored Gradle home. The explicit expected workspace and existing private volume are verified through the installed Modal SDK's hydrated identity. The exact separately pinned canonical `ARCHIVE.ready.json` marker must verify the non-overwriting full remote pair readback and two independent original-runtime proofs before reading the archive and sidecar. No nested unready candidate is accepted. Pass `MMC_STOCK_ASSETS_SHA256` with the separate approved game-asset archive pin; the code-only restore does not undertake an asset restore, credential setup, package installation, pruning or routing policy change. Do not use the game-asset backup command for the runtime archive or overwrite an existing remote archive/sidecar.

```sh
MMC_STOCK_ASSETS_SHA256=<approved-asset-archive-sha256> python -B scripts/colab_bootstrap.py --skip-stock --skip-pip --gradle-home /content/mmc-public-pilot/cache/stock-gradle-home --modal-volume <authorized-volume> --modal-profile <verified-profile> --runtime-remote-path stock-26.4.1-runtime-gradle-9.9.1.tar --runtime-modal-workspace <expected-workspace> --runtime-archive-sha256 <approved-runtime-archive-sha256> --runtime-manifest-sha256 <approved-runtime-manifest-sha256> --runtime-archive-bytes <exact-runtime-archive-bytes> --runtime-ready-receipt-sha256 <approved-ready-receipt-sha256> --runtime-ready-receipt-bytes <exact-ready-receipt-bytes>
```

For local verification use `--runtime-archive PATH --runtime-archive-sha256 SHA --runtime-manifest-sha256 MANIFEST_SHA` without the runtime remote/workspace flags; the separate asset pin is still required for bootstrap. Explicit runtime restore rejects conflicting existing bytes and unreviewed files; choose a fresh private home before any Gradle writer, rather than grafting metadata into a used cache. The restore reports verified/copied bytes, not an executable Stock gate (`offline_verified: false`, `runtime_ready: false`). Use the returned exact PF-EMI mirror path and explicit original metadata pin `MMC_CLIENT_MINECRAFT_METADATA_SHA256` for ordinary current offline Companion preparation, select `--original-minecraft-metadata` on the reviewed Stock plan, retain actual successful standalone and linked `verifyStockRuntimeArtifacts` stdout and clean source `compileJava` with its existing testkit class receipt. For the independently measured original runtime manifest `54a8cef6931b9893926bdcc04872cbbb34ceef0184d0aa07297efacf862c86cc`, two independently restored clean homes verified all 5,404 assets, exact 83 externally resolved artifacts, identical Companion bytes and exact source/class fingerprints. Only the generated project-local `minecraft-merged-17175fa3e9-26.4.1.jar` had different raw archive hashes with the same exact 35,197 member path/type/size/content SHA-256 manifest. Its canonical member proof is `2c7eef56d90d14a2ad1f39536f32825412ed496cba30df7ffc489e07b6a0dde8`. Do not ignore other raw digest changes or infer historical JAR equivalence. The existing read-only `stock-inputs` closure check revalidates the explicit current source revision with the exact original independently proved Companion and Testkit tracked trees, reviewed manifest and actual external artifact files, the linked Companion and existing #5160 source/class fingerprints, and the one generated dependency against its exact complete canonical member proof. It does not initiate Gradle, establish actual task execution from text alone, or claim gameplay. A changed archive, source/client proof or dependency needs independent qualification. In particular, a clean newer Companion source tree must not use an old A6 JAR as its current source proof; the ordinary current Stock helper and strict launcher still support an independently qualified current source tree with the separate portable dependency archive.

```sh
python -B scripts/mmc_port.py stock-inputs --gradle-home /repo/cache/stock-gradle-home --verify-runtime-closure /repo/wt-current --runtime-source-head <exact-current-source-commit> --runtime-manifest-sha256 <approved-runtime-manifest-sha256> --runtime-standalone-log /repo/cache/standalone.stdout --runtime-linked-log /repo/cache/linked.stdout
``` Keep the original client/index 26.4.1-36 SHA-1 and all 5,404 asset object verification separate; no mutable Mojang manifest fetch or reconstruction. The JDK and wrapper are not in this runtime archive. Only then admit a previously approved real Stock scenario.

On a newly restored Linux x86-64 Stock worker, explicitly check the local graphical and narrator prerequisites before its first paid graphical case (or after a real environment change), rather than discovering missing EGL/Flite during gameplay:

```sh
python -B scripts/mmc_port.py stock-inputs --gradle-home /repo/cache/stock-gradle-home --verify-linux-client-capabilities /repo/cache/new-private-capability-receipt --capability-jdk /repo/cache/jdk-25.0.5+8 --capability-jdk-archive /repo/cache/private-code/OpenJDK25U-jdk_x64_linux_hotspot_25.0.5_8.tar.gz
```

Use a new private output directory and the already restored original JDK and exact runtime manifest. It verifies the actual authenticated X11 EGL 1.5 / llvmpipe OpenGL 4.5 pixel path, owned private Pulse null sink, and exact original 83 upstream code-only jars, required Java tools, signed Debian `libflite1:amd64` 2.2-5 runtime files and actual JNA/Mojang Linux Narrator initialization. Only the five observed Darwin-only dependency rows are permitted unresolved. Both local prerequisites are attempted independently; no installation, online hydration, playback, speech, or game starts. The result explicitly leaves `runtime_ready` and `stock_gameplay_qualified` false. Preserve the ordinary offline artifact proof and actual strict scenario/render assertion separately; absence of an authored render assertion is not a clean-render claim. Do not run a separate capability probe for every case on an unchanged independently qualified environment.

For the legacy asset Modal CLI, an explicit profile is fail-closed if ambient token ID/secret, server URL, or environment keys would displace it. Use only the intended profile's authorized context; the helper does not discover alternative identities.

## Reclaim verification scratch space

Use `python -B scripts/port_batch.py --prune --dry-run --json` first. Omit `--dry-run` to remove the listed kinds of disposable payloads. Bytes refer to file lengths. A shared filesystem can free a different amount of space.

Direct server checks drop their per-case package copies after measuring the result. Successful client batches drop disposable runtime data. For older direct batches, pruning only inspects recognized `actions-*` and `client-*` trials with a terminal `results.json`. Keep any failed client world you still need outside the trial before pruning. The original kit, reports, screenshots, scenario logs and generated projects remain; ordinary payload pruning also keeps exact report-listed copied client latest/debug logs and crash files, not the original game directory. In the separate cohort and scenario directories, `--full` can also remove old completed runs, including evidence beyond `--keep-recent`. Archive the receipts first if you need them.

## Audit importer work

`port_intake.py`, `port_batch.py`, `port_suite.py` and the `next`, `checks` and `slice` commands automatically append small events to the checkout's ignored `run/importer-audit/YYYY-MM-DD.jsonl` (UTC). No daemon or upload is required. Inspect one checkout or combine all participating checkouts from a single machine.

```sh
python -B scripts/port_batch.py --audit --hours 2
python -B scripts/port_batch.py --audit --hours 2 --root ../wt-create --root ../wt-encounters --root ../wt-host --root ../wt-importer --root ../wt-pack --root ../wt-stateful
```

Start with `rejections` for setup problems and `group_run_s` for expensive first failures. `repeats` groups the same case, step, kind and failure category across attempts even when observations change. In that checkout, run `python -B scripts/mmc_port.py diagnose PLAN` with the 64-character claim ID or the path to the original cohort JSON. For a file add `--sha256 DIGEST` to verify the reviewed file bytes. To focus on one task add `--task TASK`. Compare the recorded step, previous action and observed replies with the fixture at the recorded revision. Change the input or add a discriminating observation before retrying. Groups and advice are heuristics. A failed fast Native boot reports the current actual registration code before the old startup reason when retained. An exact observed duplicate Content.add_block ID is a diagnostic lead, not proof of the final cause; generic code 2 may also come from SDK callback registration. Inspect the actual prior and proposed registration owners before retrying. Only the original receipts and required qualification establish a pass.

For a repeat, pass the plan IDs in `latest` and `compare_with` to `python -B scripts/mmc_port.py diagnose LATEST --compare-with PRIOR`. For separate checkouts add `--root CURRENT --compare-root OTHER` in the order identified by the audit. Use `--compare-task ID` to disambiguate a prior task. The comparison matches the exact failed case and runner family. It reports changed package, executable, seed, fixture and observation fields where recorded. A matching main script can still use different includes. Older stock receipts may lack a fixture digest. Matching step prefixes and missing replies cannot establish an identical failure cause.

The ten highest-cost repeats appear first. `after_first_run_s` sums task durations after the first failure in each group. Concurrent tasks can overlap. The `root` numbers in `latest` and `compare_with` start at 1 in the supplied `--root` order. Compare those two claims with `diagnose PLAN --task TASK` in their respective checkouts. The audit prefers an earlier match on the recorded reason and replies. If it reports `same_reason_no_replies`, inspect the command output or case log before spending another boot. Matching observations do not establish identical inputs or causes. For older logs the audit can recover observations from matching local receipts. A missing or inconsistent receipt leaves the comparison unavailable.

For a failed Native `await-cmd`, look at `conditions` and `marker`. The assistant recovers a long command from its recorded case or included steps only when the original manifest, revision, admitted blob and recorded prefix agree. `also_at` identifies a previous use of the condition. A silent command does not identify which condition failed. For stock assertions, inspect `console` for the command line, boot and number of output lines. `Earlier` observations came from a previous read. The same state may have changed since. Reports still marked failed, pending or unconfirmed require investigation.

When a client disconnects, check `launcher_signal` first. The importer looks for known JVM errors in the last 256 KiB of that run's launcher log. A missing method calls for checking the compiled testkit and dependency versions. For an entity prerequisite failure, compare `requested`, `matches`, `chunk_loaded` and `nearest_cell`. The nearest entity of that type may be a different entity. Check player position, tracking and motion before changing the fixture. Keep the selector and original assertions intact.

`nonzero` preserves every nonzero command result. `previews_with_changes` counts exit 1 only when the module generator explicitly recorded pending edits after computing its preview. `plans_with_drift_only` separates completed drift reports. `plans_needing_selection` counts plans with competing builds or baselines, including those with drift. Neither includes rejected inputs, failed groups or reduced peers. `other_nonzero` includes older unexplained previews, usage errors and execution failures. `counts` sums completed planning and preflight observations across calls, including repeat inspections. These counts cannot measure completed mechanics. The audit does not log queries, class names or output from the assistant.

Commands and tasks are counted by completion in the selected window. `recorded_wall_s` counts overlapping completed commands once and clips them at the window start. Mode durations, task runtimes and queue times are sums and can overlap. Queue time starts after prerequisites clear. A nonzero module preview can mean pending changes. Check unconfirmed starts, unmatched ends and invalid rows before drawing conclusions. Inspection commands, standalone builds, editing and reasoning are outside these timings. Missing time says nothing about idleness or CPU use. Track qualified mechanics and discoveries separately.

Events include mode, CPU and available memory/disk at launch, exit, timing, cohort revision, plan digest, task ID, observed peak jobs when available, and a fingerprint for a failed step. Keep task IDs descriptive and non-sensitive. Raw arguments, paths, fixture text, replies and environment dumps stay out of the audit log. An unavailable log warns on stderr without changing the command result. Daily files stay local until archived or removed.

## Dispatch an admitted cohort

On one shared host, use the same importer revision and local queue directory across workers. From each checkout, submit independent work immediately. Keep those inputs fixed and continue editing elsewhere. The queue checks formatting without editing files. Use the synchronous formatter explicitly if needed. On a failed `fmt-check`, the existing verify result retains the legacy clipped tails and a `fmt_report` with exact raw stdout/stderr byte counts and SHA-256. Only `complete: true` includes both entire strict UTF-8 texts (combined limit 64 KiB); a truncated, non-UTF-8 or unavailable raw report is not a full diff. Read the complete verified report before proposing a mechanical formatting correction; never auto-apply a partial tail or change the strict gate.

```sh
python -B scripts/mmc_port.py queue submit --lane storage --verify --crates storagenetwork --fast --preflight storagenetwork --native storagenetwork-far-registered-processing
python -B scripts/mmc_port.py queue submit --lane storage --cohort cache/storage/cohort.json --sha256 REVIEWED_PLAN_SHA
python -B scripts/mmc_port.py queue results --lane storage --unacked --ack
python -B scripts/mmc_port.py queue status
```

Put `--preflight` last, followed by the arguments for `checks`. This runs the selected fixtures' preflight before any Cargo stage on the same ticket. The same option works with synchronous `verify`. For separate jobs, submit the dependent work immediately with `--after JOB_ID`. A failed selection blocks its dependents. Update the queue worker as well as the submitting checkout at a clean checkpoint so the worker can reject stale success receipts from older importers.

Before a new product kit exists, use exact authored package declarations for source preflight and omit `--mods-directory`; stock still requires a trusted `--harness` for syntax. This checks fixture inputs, named packages and setup leads, not the new package bytes or art. After building, prepare the actual cohort with the exact immutable kit and binaries, including dependency and packaged-screen checks. Do not use a stale substitute kit or confuse source preflight with binary qualification, and resolve any missing declaration or parser blocker before verification.

For a strictly scoped fresh paid pair, the opt-in synchronous packaging gate preserves the verified actual package before later checks can fail:

```sh
python -B scripts/mmc_port.py verify -c MOD --strict --pack --profile pack --paired-kit-output NEW_KIT --paired-source-revision APP_COMMIT --paired-source-tree APP_TREE --paired-engine-gitlink OWNER_COMMIT --paired-harness-sha256 HARNESS_SHA --preflight MOD --native SCENE --stock SCENE --harness VERIFIED_HARNESS
```

Supply both sets of explicit authored fixture names, repeating the options as needed. The first checks run before even formatting/Cargo, without a substitute kit. The exact clean selected app/API/manifest and engine gitlink are checked before and after packing (no nested owner checkout or common-build proof; independently qualify those inputs). The actual pack writes directly into a new exclusive canonical `NEW_KIT/mods`, outside the checkout or ignored, with no prebuild artifact hit. Inside the same successful pack it verifies package identity, native member and exact byte pins, writes and reads back `NEW_KIT/postbuild.json`. The ordinary full paired checks still run with that exact kit, including dependencies, packaged screens and real Stock syntax. The verify report retains verified postbuild custody even if these later checks fail. No package/marker may overwrite an existing output; partial output is unready. Select an existing authorized private job output or local directory; this mode never contacts a provider or establishes durable remote readback by itself. Independent current Native/Stock preparation and strict gameplay remain required; compare exact manifest/package hashes and source at reuse, never invoke a previous build as a current package automatically.

Use the cohort command only for a reviewed draft on a clean revision with the final packages. It replaces the direct launch below. Supply `--after JOB_ID` for each actual dependency, including a pending strict gate. A cancelled or superseded prerequisite blocks that chain. The queue pins plan bytes at submission, reserves port pairs across checkouts and sizes Linux client concurrency from available capacity. Set `MMC_CLIENT_SLOTS` before worker startup to constrain displays. Direct launches outside the queue do their own accounting.

When stock depends on Native, prepare both final plans on the same clean revision and review their exact kits, scenarios and printed SHA-256 values. Both stages must share a package and agree on the server, Bot and all common package hashes. Submit once from that checkout.

    python -B scripts/mmc_port.py queue qualify --lane storage --crates storagenetwork --native cache/native/cohort.json NATIVE_SHA --stock cache/stock/cohort.json STOCK_SHA

The queue commits all tickets together. It runs strict verification of the listed crates, then Native, then stock. A failed or cancelled prerequisite blocks the rest. Omit --crates when strict verification is already covered, or use --after JOB_ID for an existing gate. Submit independent cohorts separately so they can overlap. Keep the reviewed files and checkout fixed. Inspect existing claims before resubmitting. If worker startup fails after submission, use the returned ticket IDs to recover.

Check worker_version and recent_checkouts in queue status against the invoking importer. They compare selected queue and gameplay scripts, including up to twelve checkout paths used in the last two hours as they exist now. Update mismatches at clean checkpoints and let older daemons drain and exit before starting a new one. The window includes submission and dependency counts. A previous worker can report unknown and lack automatic diagnostics.

Queue results include a bounded review summary for passing gameplay claims. Match the revision, packages, receipts and cases to each checklist row before publishing. A missing summary calls for inspecting the original receipt. On failure the worker looks back through 64 failed plans from that checkout for the same runner and case and attempts an automatic comparison. Use diagnose with --compare-with for other claims. Stock marker conditions require a matching fixture digest, command line and marker. They identify checks to inspect, without assigning blame to a particular condition.

Use `last_two_hours.wall_s` to distinguish no submissions in flight, jobs waiting without execution, one running job and overlapping jobs. This covers only this queue. Time before the first submission is reported separately as `unobserved_s`. Failed execution seconds can overlap. Inspect the returned diagnosis before retrying. A successful queue ticket alone never qualifies a mechanic.

For handwritten behavior, find the affected tests before building. Use a verified JAR and the local Rust bindings. For an update, replace the selector with `--against cache/old.jar` to select handlers affected by the release diff.

```sh
python -B scripts/port_batch.py --capacity
python -B scripts/port_batch.py cache/alexscaves-2.0.2.jar --port-dir mods/alexscaves --verify-actions --select 'mechanic:*Geothermal*' --list-scenarios --json
```

Listing checks package dependencies without building. Check `unlinked` and `client` separately. Missing links and blocked scenarios need attention even if all runnable tests pass. A selector such as `rust:alexscaves/src/formations.rs` works for a changed Rust file.

While editing native Python v3 cases, run `python -B scripts/fast_scenario.py --validate-only tests/scenarios/NAME.txt ...` before building. Supply all edited paths together. This checks syntax and bot selection in expanded steps without requiring a clean tree, kit, port or server. It cannot establish gameplay or package admission. Crash scenarios need the supported PowerShell profile. Initial text-only datapacks can use native Python v3 when each directory contains `pack.mcmeta` and only JSON under `data/`, uses bounded canonical lowercase paths and has a fresh destination before the first boot. The actual Native preparation freezes the complete tracked closure; strict execution copies only those regular files and never overwrites a destination. Other datapack layouts need the ordinary runner.

Strict native `await-cmd` and adjacent stock `cmd`/`expect` preflight reject one impossible literal success matcher: a direct `item replace entity` command naming the same player cannot reply with `Replaced a slot on PLAYER` at the end of the line, because the ordinary response includes ` with [item name]`. Existing unanchored or complete bracketed assertions remain valid for preflight. The check does not infer translated item names, selectors, command success or paid custody.

Strict native `await-cmd` and adjacent stock `cmd`/`expect` preflight also reject the observed exact three-integer IntArray matchers for direct entity `UUID` or item-selector `Thrower` queries, including the literal display-name prefix `Armor Stand has the following entity data:`. These UUID fields use four signed integers when present. The check does not interpret whole entity compounds, arbitrary NBT paths, permissive regexes or query success.

Before the first native `botstart` in each normal boot, a direct `cmd tick sprint Nt` followed by either observed player-only report matcher cannot receive that report. Strict preflight rejects only those literal adjacent patterns; a previous boot's declared bot name is not a current player receipt. Wait for the synchronous `The game is sprinting` acknowledgement, then separately verify the requested completed game-time advance with an explicit typed `tick query completed` receipt; an acknowledgement is not evidence that time advanced. Online-bot report assertions remain valid, but are not a completed/frozen clock fence.

For measured strict Native paid phases (including multiple connected bots), keep the existing sprint report assertion, then fence each requested advance at its exact intended absolute overworld age before subsequent actions or strict snapshots. The matching owner publishes `tick query completed` only for the completed frozen ticker boundary; the player report can arrive just before freeze/reset. For example, from an already measured age 5, the following existing Native v3 sequence asks for exactly 16 ticks and verifies age 21 with a distinct positive receipt:

```text
cmd tick sprint 16t
await 45 commands\.tick\.sprint\.report
await-cmd 30 ^Completed overworld game time 6951101: 21 tick\(s\)$ && tick query completed 6951101
```

Use a fresh positive receipt for each such fence and keep the adjacent exact `time query gametime` measurements, original report evidence, action order and expected clocks. Do not add a tick, repeat the sprint or paid action, widen an age assertion, or substitute a report-only wait for completion. This is the existing native owner command, not a new harness operation or a vanilla/Java oracle directive. If the matching owner or exact intended age is unavailable, hold qualification rather than invent a clock.

For repeated paired conditional markers and completed-clock fences, draft the fully expanded Native/Stock fragments from explicitly reviewed JSON, without writing fixtures or running checks:

    python -B scripts/mmc_port.py paired-fragments DRAFT.json --bytes RAW_BYTES --sha256 RAW_SHA256

Use {"format":1,"actors":{"KEEPER":{"native":"NativeKeeper","stock":"TestClient"}},"rows":[...]} with exact, ordered rows. A marker row has kind "marker", the literal unique marker, its full "command" (execute if/unless ... run say MARKER), and "native_timeout". Only explicit @PORT_KEEPER@ tokens are replaced. A clock row has kind "clock", exact absolute "age", unique positive "native_receipt_id", "native_timeout", and "native_ack": {"mode":"none"} for an already completed/frozen measurement, or {"mode":"prejoin","timeout":45} / {"mode":"joined","timeout":45} / {"mode":"joined_either","timeout":45} for the corresponding existing Native sprint wait (the last is the existing two-report alternative). No tick request, physical input, phase transition, or predicate is inferred. Keep all other authored actions/assertions and run the existing complete Native/Stock checks on the reviewed resulting fixtures; a successful draft is not syntax preflight, admission, or gameplay proof.

For new native arenas, a force-load acknowledgement or elapsed ticks does not prove that each touched chunk is loaded. Before the first setup mutation, use the existing read-only `await-cmd` / `execute if loaded` fence, covering one representative position in each affected chunk (including interior chunks of a rectangle and negative coordinates). Stock server area loading and client-visible `wait_chunks` are separate checks; neither replaces the native server fence.

With a clean, fixed checkout and an exact immutable kit, draft a native batch. Reserve a disjoint range with two ports per case across all worktrees. Use a fresh ignored directory. The command below only prepares files.

```sh
python -B scripts/port_batch.py --prepare-native cache/geothermal --jar cache/alexscaves-2.0.2.jar --port-dir mods/alexscaves --select 'mechanic:*Geothermal*' --server /kit/pack-dev --bot /kit/moddedmc-bot --mods-directory /kit/mods --port-number 31000
```

Omit `--port-number` to auto-select a free disjoint port block across active lanes. Alternatively replace the JAR, port and selector with repeated `--scenario NAME` arguments for trusted local fixtures.

For stock-client qualification, use `--prepare-stock` instead of hand-writing `cohort.json` pins and digests. It runs deterministic stock fixture preflight (tracked fixtures, declared `# packages:` kit match, packaged screen art, connected lifecycle, bare-integer `cmd tp` + immediate `client wait_position` centering contradictions, and Testkit/harness parameter contracts) before hashing kit `.mmc`/binary inputs or building Companion, then validates `validate-client`, JDK, Companion, and optional `--linux-natives` / `--headless-audio pulse` flags before writing `cohort.json` and printing the reviewed digest and `--run-cohort` command. A preflight or parser rejection prevents qualification; preflight/parser-only success never counts as gameplay:

```sh
python -B scripts/port_batch.py --prepare-stock cache/geothermal-stock --scenario caves-geothermal --server /kit/pack-dev --bot /kit/moddedmc-bot --mods-directory /kit/mods --harness /kit/moddedmc-harness --gradle-home /kit/gradle --java /repo/cache/jdk-25.0.5+8/bin/java --pwsh /usr/bin/pwsh --build-companion --headless-audio pulse
```

For a reviewed stock fixture, an optional leading comment such as `# packages: create.mmc createaddition.mmc refinedstorage.mmc` binds the exact immutable kit at both preparation and execution. Missing or extra packages, duplicate names, malformed declarations, and declarations after a gameplay directive are refused before launch. Fixtures without the comment retain their existing behavior. Never infer package ownership from item namespaces, command strings, or unverified transitive dependencies.

The stock `--batch-size` is an upper bound, not permission to reuse an incompatible client. Authored restart/crash, client-configuration requirements, unsupported lifecycle shapes and commands changing persistent client options (key bindings, subtitles or the static HUD flag) stay in fresh singleton tasks. A client action with an explicit absolute `since_tick`, or an observer of origin log/chat history, the current HUD overlay, or JVM-wide metrics, can only begin a new own-launch group. The actual parser still admits every fixture, and the strict checker authenticates each case's real launcher or warm origin and PID. Use `--batch-size 1` for required fresh-client evidence, or where warm equivalence has not actually been measured for the selected cases.

`--run` automatically prepares the local Companion before pinning it. For a draft, `--build-companion` does the same without starting a game. Both use the launcher's offline Gradle checks, build lock and source fingerprint. A fresh receipt reuses the JAR. A stale or missing one triggers a real offline build. Plain drafts only hash the existing JAR. The optional `--companion` path must name that same launcher output.

For the exact PF-EMI compile-only dependency `maven.modrinth:pf-emi:GMv7pih4`, a worker may explicitly use `--pf-emi-mirror DIRECTORY` on a new stock preparation plan after separately obtaining the authorized original JAR and POM. The canonical isolated local Maven root must contain only the two exact file paths `maven/modrinth/pf-emi/GMv7pih4/pf-emi-GMv7pih4.{jar,pom}`. The reviewed two-row SHA-256 pin is `5988a0eda799d8eb1f20830c8e941572942ad5af7928ce976ec42c731fe8d0d3`. The actual Companion launcher verifies both regular files, exact sizes and SHA-256 before any reuse or build; the same immutable mirror identity is bound into its opaque build context. Companion settings independently verify the original pair and expose only that exact Maven version through early exclusive content. For bounded code-only provisioning, a direct Gradle invocation may explicitly set `MMC_CLIENT_PF_EMI_REPO` and `MMC_CLIENT_PF_EMI_SHA256` to the same verified root/pin. Before invoking Gradle, independently check the exact installed wrapper/JDK and owned home, no explicit or implicit init scripts, no home Gradle properties or ambient JVM/Gradle/project overrides. Pass the launcher's existing `-Dorg.gradle.java.installations.auto-download=false`: Gradle 9.9.1 copies that exact system option into its project property map, and settings accept only the single matching false entry and the explicit system option. Settings refuse any other unclean context but cannot undo an init script already executed. Ordinary stock launch requires the same clean cacheable context, offline and the reviewed rig pin, and a prebuilt-client bundle cannot use this source-only option. The actual per-case launcher marker and Companion JAR pin are required for qualification. This is not a general repository, a replacement for the normal runtime dependencies, an ambient Gradle init override, or permission to fetch assets. Omit the option for unchanged ordinary remote dependency configuration.

Before preparing original 26.4.1 Stock for explicit named scenarios in an older product donor or a separate source cofit, run the current trusted importer control copy, not the donor's own possibly older parser:

```bash
python3 -E -s -B /verified/control/scripts/mmc_port.py preflight --stock-controls --root /exact/product-worktree --stock-control-revision REVIEWED_FULL_COMMIT
```

The explicitly supplied locally present commit must be an already-reviewed coherent compatible Stock control revision (including an exact previously reviewed control-only cofit, if appropriate), not automatically the newest upstream commit or an unreviewed current HEAD. This read-only check compares the existing original-runtime control pins, actual `port_batch.py` preparation/run delegation, `importer_cohort.py` option-to-rig bindings and exact literal runtime context for both `--pf-emi-mirror` and `--original-minecraft-metadata`, the bounded named-scenario startup import closure and selected target tracked/index/body bytes against that exact reference. It does not import or execute the target's controls, fetch Git objects, graft unrelated scanner or product source, prepare Companion, or qualify a Stock runtime. A missing or mismatching control is an explicit source-admission failure; use only a reviewed coherent control source cofit with product and fixtures unchanged, then repeat the check. A previously reviewed older compatible cofit can retain its own exact unrelated control versions; do not graft all latest tools to make a mismatch disappear. Keep the actual two explicit flags, ordinary offline source preparation and strict runtime/gameplay receipts. The separate current source/client-tree and portable archive qualification rules remain mandatory.

The mutable Mojang manifest row can update a version without changing the Minecraft client or server executable identifiers. For an offline rig using the original approved 26.4.1 asset index and library set, use the existing official Loom `customMinecraftMetadata` selector via the explicit `--original-minecraft-metadata` stock preparation option (ordinary source-based client only). Before any code-only Gradle hydration, preseed the canonical private Gradle-home file `caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json` with the verified original official 47,944-byte JSON (SHA-1 `2e78ccd27d8b41f8450ba452a9d47689ee544578`, SHA-256 `357e97fcea9159ae972397c8dcc6936b54725a203f9058f92cff145f87b4fcf2`). Its filename is Loom's Java hash of the immutable official URL `https://piston-meta.mojang.com/v1/packages/2e78ccd27d8b41f8450ba452a9d47689ee544578/26.4.1.json`, not a hand-written version manifest. Both actual projects independently require exact regular-file bytes and a clean pinned Gradle/JDK context and set/freeze that same Loom selector. Bounded code-only setup uses `MMC_CLIENT_MINECRAFT_METADATA_SHA256` with the exact pin and denies mutable version/asset metadata network access; it still verifies the original full JSON, client, server, index and actual dependency closure before and after the ordinary offline and independent fresh restore. The Companion reuse key includes the opt-in pin and the actual verified launcher context plus actual Loom selection markers are required in the authenticated boot receipt. An ambient pin without an explicit reviewed Stock plan is refused. Omit the opt-in for unchanged default configuration; never replace a changed global manifest row or archive any fetched asset/media to make this pass.

If a pinned Companion changes, the launcher rejects it before entering the game. The cohort also checks the inputs again after execution and verifies the actual client receipt. Keep the failed plan for diagnosis, check for other builds in the checkout and prepare a new draft. Never edit the old digest. In `--audit`, `companion` identifies these build or pin failures and `inputs` identifies other kit mismatches.

On shared multi-agent hosts, `--native-slots auto` reserves two cooperative CPU slots per native `pack-dev` + bot worker (e.g. up to 4 concurrent native servers on an 8-CPU host) so concurrent lanes do not starve timing assertions. Batch 3-5 related mechanics in the same crate into one build, pack, and cohort whenever practical. Group cases by exact package set. Each case must explicitly declare the whole kit before boot. Seeds come from tracked fixtures and default to 12345. Repeat `--asset-jar PATH` only for approved original assets. Python v3 checks strict runner compatibility during preparation. Supply `--pwsh /absolute/path/to/pwsh` for a reviewed v2 batch when needed. Unsupported inputs still require the ordinary runner.

Independently review `native.json`, `cohort.json`, the intended cases, revision, ports and pins. The printed file digest identifies the draft. Use the approved digest to run it once. On reconnect use the second command alone.

```sh
python -B scripts/port_batch.py --run-cohort cache/geothermal/cohort.json --sha256 REVIEWED_PLAN_SHA
python -B scripts/port_batch.py --run-cohort cache/geothermal/cohort.json --sha256 REVIEWED_PLAN_SHA --status
```

The same status command shows completed native failures while slower cases finish. A running or unconfirmed claim never authorizes a second launch. Read `first` and `other_failures` for up to eight diagnostics and `unresolved` for the full list of affected cases in a batch. The per-case receipts retain details beyond eight. A missing terminal receipt is unconfirmed. An aggregate stock failure invalidates the batch even if one client interaction passed. Check the named step first, then isolate it with `--batch-size 1` when needed.

For an assertion timeout, compare the fixture source line and previous command with the observed replies. A bot inventory mismatch gives the item and count it actually saw. A terrain timeout with zero visible sections includes the camera state. For a missing entity, check the requested cell, matching carrier count, nearest position and player position. Fix or instrument the cause before another run. Diagnostic retries cannot substitute for qualification of the final artifact.

Status shows the recorded PID, queue time after eligibility, elapsed run time including setup, worker counts, receipts and first failure where available. A recorded PID alone cannot establish liveness. An unconfirmed result needs reconciliation before any retry. Check the original log and change the failing input or environment before preparing another attempt. Work on independent cases while blocked. Record new mechanics as discovered.

The v1 cohort JSON contains `version: 1`, the full reviewed current checkout `revision`, and a finite ordered `tasks` list. Every task has a unique `id`, `kind` and `after` list of prerequisite IDs. Order gives owner priority among eligible work. A blocked branch leaves independent work available.

| kind | Additional fields and effect |
| --- | --- |
| `check` | `package`: mod directory; resolves its actual Cargo package and runs only `cargo check --locked -p`. Never a whole-workspace build. |
| `modules` | `package, release`: check locked importer-generated modules without writing. A file pin is `{"path":"/absolute/file","sha256":"<64 hex>"}`. |
| `native` | `manifest` file pin, absolute `pwsh` for v1/v2 or `python` for v3, and positive `jobs`. v2 and v3 use `"profile":"importer"`, Java compression, default simulation distance 4 and the authored seed. v3 requires strict boot and normal stop evidence. |
| `stock` | `scenario` (fixture name relative to tests/client without .txt), `port, rigs` (bool), `harness` file pin, `rig` with approved absolute `gradle_home` and exact `java, pwsh, companion` file pins for the actual offline client, `kit` with the same `server, bot, mods_directory, packages, asset_jars` fields as the Native plan. The Linux stock cohort needs an exact packaged-only kit (empty asset_jars); use the approved offline client/audio environment; the harness owns its X display. The ordinary client harness runs; every reported step and a real client action must pass. Retained package digests and each true pre-ready boot log must match; if the qualified rig pins are unavailable, use the established offline launcher rather than guessing. |

Use disjoint server/adjacent port pairs. Native tasks reclaim successful worlds by default; use optional `keep: true` only for bounded physical diagnosis. Each stock run or scoped offline Cargo job occupies the game budget alone; independent small Native jobs can backfill the measured width. No concurrent codegen by default; `--overlap-modules` allows one light read-only generation check beside Native (never stock or Cargo) **only after measurement**. Once eligible, an earlier stock/check reserves the next full budget; later Native cases cannot starve it. No duplicate semantic case with different port/label/manifest filename in the same cohort. Keep the source checkout fixed until each Native child has written admitted.json, and while any source-dependent stock/check/modules is pending or active. Act autonomously within the owner-approved project scope; no new access or publication is implied. Existing per-case, raw client and per-process logs remain authoritative. Node pass is not a protected ledger closure. Inspect `run/importer-cohorts/<plan identity>/<task>/state.json` for eligible/dispatch/finish times, first failure, and original evidence paths. process.json records the actual child PID/start. No full-workspace checks, mutable live kits, automatic authoring, publication, unconditional retries, credential handling or game jobs while owner storage is mounted. On interruption stop new admissions and finish existing work; on reconnection reconcile actual PIDs and missing terminal receipts before any different plan.

For a new VM, restore only missing exact inputs from an authorized project file source before admitting dependent jobs. A private archive is not a redistributable asset. Reuse source and results via normal authorized checkpoints; Colab disk does not survive replacement. A standard read-only Drive mount can expose the full Drive to notebook code: explicit owner approval, trusted quiet VM, named project files only, SHA/size verified local copies, immediate unmount before any other jobs. A fresh runtime may require Google consent again. Do not mount if all required inputs are already verified.

## Porting held fluid handlers

Use the SDK's `item_fluid::ItemFluid::first_drain` when the original requests a fluid
by amount rather than by ID. The proposal contains the actual resource, amount and
replacement item, not just the first occupied tank. Keep the original limit and order:
Create calls its emptying recipe before its one-bucket handler fallback; the CAA burner
simulates the whole container before checking fuel and requoting to fit; Refined's Fabric
Fluid Grid finds an extractable resource before applying its click quantity. Return the
provider's full replacement through the port's existing player or machine settlement.

For a placed endpoint that lends a pure whole-fluid plan, publish the existing v1
`fluid_handlers::PlanTable::exact` with the port's `ExactFluidPlan` policy. Create's
Basin, Refined Storage's Interface and Sophisticated Storage's Tank now pass a
bounded state, face, saved image, resource ID, component patch and amount to their
own Rust exchange. The shared table emits exactly one replacement only when the
entire quantity was accepted. The caller still owns the live preimage and its
transfer settlement. Do not emit marked fluid through the legacy ID-only visitor
or treat a query result as permission to exchange; expose the real patch through
the typed resource visitor. Single-cell exact plans cannot settle multiblock
or linked owners.

## Loader conditions on machine recipes

The existing machine codecs in `scripts/port_recipes.py` bind the released condition grammar
to the native reload reader. Create processing, Tesla charging and energising use the merged
datapack at play time. An installed native package, an item tag and a fluid tag are distinct
sources: never infer one from the output item's namespace. Unknown or conflicting loader
representations do not activate a machine recipe. The offline selector cannot know a player's
tag contents and does not simulate them.

When a native machine owns a reviewed recipe book, use `resources::RecipeCache`
and its `current` loader rather than a hand-written generation/Mutex cache.
Individual recipe and tag reads are generation-checked, but a sequence can
cross a datapack reload; the shared cache publishes only a complete generation.
The machine still owns parser, precedence, output validation and payment.

For item recipes, the named generated adapters select shared operands and stack
encoding in `processing-ingredients` and `processing-results`. The strict object-leaf
union used by Tesla and the Energiser rejects an unsupported child; Create's legacy
union allows string IDs and skips unsupported children. A legacy simple cooking
port such as the Nuclear Furnace uses a flat union and its old result identity
spellings. Do not use that compatibility to widen a different release envelope.
The output count range, exact chance width, cooking defaults and host validation
stay with the family. New named adapters should bind these policies rather than
emitting another parser or hard-coding current ingredients and tag members.

A verified machine policy may opt into `native_result_binding: true` to emit its existing
native result admission alongside the already reviewed codec. The Create wrapped/flat
serde result retains its count bounds and rejects a fluid amount for item conversion,
leaving chance handling to the caller. Charging retains its stricter flat key set, count
limit and inclusive double chance; Energising retains its independent count range and
finite positive float chance. These bindings do not validate the live host's registry,
roll a result, decide energy or consume inputs. The native machine continues to do that.
For a pure native binding with only protected prior evidence, the explicit
`--render-locked-machine-results` mode uses a port-only JSON manifest and a verified
prior protected commit. It requires the complete prior machine rule and output to
reproduce exactly, permits only the new opt-in, preserves old output bytes as a prefix,
and verifies all previous raw siblings and the machine's own generated recipe resources.
It never extracts or opens the original archive, and its receipt explicitly says no
fresh archive verification. Preview, write, and a no-change check use the same guard;
the full ordinary original-archive regeneration remains required when verified originals
become available. Native component/count/chance equality must be checked independently.

An existing singleton typed or legacy JSON machine family may select a named
`native_envelope_bindings` mode at its root or at a reviewed named profile. These
are the native structural parsers, not Java serializer-schema inference. Rolling
keeps its condition evaluation and exact one-array-entry pair; legacy Grinding
keeps its Fabric-only condition refusal, exact owned fluid and amount field, and
duration conversion; Printing keeps the broader condition refusal, empty
NBT and no-component output, count domain and separate caller-owned input
classification. Typed cooking keeps its singular operands, prior compiled
registered default, explicit unsigned duration and finite float experience.
Do not share a mode across differently admitted recipe families unless their
actual native parser semantics agree. The existing machine still owns ingredient
compilation, output/registry validation, duration arithmetic, energy and payment.

The separate explicit `--render-locked-native-machine-envelopes` command takes the
same guarded port-only manifest and protected prior commit. It adds only these
bindings, reproduces the entire old machine output (including any eligible
literal root cooking default) before appending, and preserves all earlier raw
recipe resources and sibling module receipts. The default must already be
compiled into the verified prior machine code; it cannot be supplied by a new
policy. Preview, actual write and no-change receipt are retained-only, not fresh
registration/archive proof. Ordinary pinned archive regeneration and independent
native equality tests remain necessary; neither generation mode proves gameplay.

For any guarded retained binding, add `--receipt-patch` together with `--json`
when a separate reviewer needs the actual generated bytes. The same preview and
write report now includes a reversible byte splice for each selected changed
Rust output and module lock only: port-relative path, raw before/after SHA256
and length, byte offset, and base64-encoded removed and inserted bytes. Compare the exact
tracked before bytes, apply the splice and verify the exact after digest; its
inverse must recover the original. Rust must preserve its full prior prefix;
the prior and new lock must both be canonical, with only the selected module
row changed, so the splice cannot span unrelated lock formatting or siblings.
The total changed bytes are bounded at 64 KiB across the entire manifest; an
oversized optional receipt is rejected before publication. The no-change report
has empty patch lists, the default
report is unchanged, and the original write/readback and protected input guards
still apply. Preview status 1 for actual planned changes is unchanged. No raw
rules, sibling data, archive content or fresh proof are added to the receipt.

Machine rules can own the native recipes for a reviewed namespace and set of serializers
under `fluid_recipes`. The current three releases generate 42 packaged recipes: Create's
Mixing, Compacting and Spout inputs, Crafts & Additions' Basin, Spout and burner fuels,
and New Age's Thorium mixing recipe. The common sized fluid
input understands direct IDs, tags and component-tested holder sets; a missing NeoForge
size is one bucket, not zero. Fabric droplet conversion still requires source-specific
units. A burner checks a one-bucket plain sample but spends only 100 mB; a Basin or
Spout spends the recipe amount. The release-file selection does not restrict a player's
live recipe path. Unsupported recipe envelopes must be reviewed before adopting them.

Derive Java mod-id aliases from checked-in module locks using
`python scripts/port_filters.py --aliases mods --check`. Update with `--write`; when
aliases actually change, provide `--against <previous-mods-directory>` containing the old
module locks and manifests. Ports without a declared alias are looked up by their literal native package ID, not by their data namespace. Static crafting prerequisites already migrated from the original
recipe can be generated with `port_filters.py <release.jar> --port <port> --package-prerequisites`.
A mod-specific `--defer namespace:condition` leaves a separate *top-level conjunct* to its
owner; it does not implement a config, or make an unknown OR/NOT safe to simplify.
Use `--against <old-release.jar>` to update an existing switch: the complete previous Rust
output must reproduce even if the new release removed or renamed a recipe.

When the result of that codec becomes a live item, use the shared
`moddedmc_processing_results::enchantment_levels` reader to distinguish actual applied
and stored components. `Retained` is only for reconstructing older stack archives:
it accepts the original levels wrapper and integral NBT tags without mixing
source fields into the flat result. `Native` reads canonical flat Ints. The
Forger, classic enchanter and grindstone validate the whole native component
before calculating a cost. The Potato Cannon and Caves weapons read only the
requested entry; an absent or explicitly removed component never activates it.
Machine and combat thresholds stay with their original consumer.

## Released startup exclusion lists

For literal server defaults, `startup_id_lists-rules.json` pins an exact gameplay archive and selects the
owner field, exact key and `id` or `id_or_tag` semantics. The reader finds the actual
builder, generic destination, and literal list or fresh collection. The example entry
and the validation callback are not defaults. It follows the private startup helper
only when the same verified static builder publishes its finished spec. It never
rewrites a wildcard as a concrete ID or guesses a default from a field name.

Easy Villagers tests the real crop tag; Backpacks distinguishes refused items from
forbidden neighbors; Simple Storage Network retains exact block names, independent
of its separate facade wildcard patterns. Generated defaults replace only those
initial literals. A port still owns configuration overrides, the live tag lookup,
authority, and the refusal/payment order.

## Queue a local mod pack

```sh
python -B scripts/port_intake.py --local cache/jars --out cache/queue --plan
python -B scripts/mmc_port.py pack cache/queue --view review
python -B scripts/mmc_port.py pack cache/queue --view dependencies
python -B scripts/mmc_port.py pack cache/queue --view shared
python -B scripts/mmc_port.py pack cache/queue --view drift
python -B scripts/port_intake.py --local cache/new-jars --against cache/queue/intake.lock.json --out cache/update --plan
python -B scripts/mmc_port.py pack cache/update --view updates
```

Repeat `--local` for individual JARs or flat directories. Use a fresh output path under `cache/`. Local intake works offline. It hashes each input and publishes an independent verified copy under `cache/port-jars/local` on a filesystem supporting hard links. Use `--locked cache/queue/intake.lock.json` to replay the pins. Avoid copying release inputs into each worker checkout.

Read `work.json` before distributing the listed batches. Each batch covers new or changed releases within importer limits. Resolve rejected inputs, alternate builds and shared libraries explicitly. Loaders, missing dependencies, cycles, nested archives and client scope are review leads. The ordering uses declared IDs and aliases and does not resolve version constraints. Check version, redistribution rights and actual dependencies separately. A successful intake can include rejected archives.

Use `--view review` to find rejected files, competing builds, shared libraries, removals, bundle warnings and blocked releases. Use `--view dependencies` to group unresolved references by loader, ID and reason, ordered by affected releases. Both read local `work.json` even without `--plan`. Up to three candidate providers are shown from the first level of declared Fabric or JarJar bundles. Check the full release records for omitted candidates and `bundle_issues`. Check the outer release pin, loader, side, nested descriptor and version before acting. A name match never clears the dependency or queues a nested port. Older reports with `bundled_index: false` need a fresh intake for these leads.

Add `--plan` to any local, Modrinth or locked intake to run the full static planner on each group of new and changed releases. It verifies both sides of updates and writes `plan.json` plus the full reports in `plans/`. No port files change. Exit 1 can mean drift, rejected archives, unresolved alternatives or incomplete analysis. Check the intake and plan reports. Use `--view failures` and `--view splits` to find failed groups. Results with `reduced` used a smaller peer set after a failure. Fix the cause and recheck the original group before relying on peer-dependent results.

Use `mmc_port.py pack OUT [QUERY]` to filter by port or digest. The `shared` view ranks repeated gaps and SDK candidates by distinct port, excluding reduced groups. The `updates` view gives counts of affected handlers and suggests linked Native and stock checks. Inspect the full plan for omitted cases, warnings, changed classes and skipped bindings. Use `--limit` and `--offset` to page through matches. These reports reflect the workspace and releases at planning time. They cannot establish parity.

## Prepare releases from Modrinth

```sh
python scripts/port_intake.py --mrpack cache/friends.mrpack --fetch --out cache/friends
python scripts/port_intake.py --project create-ultimate-factory --minecraft 26.2 --loader fabric --fetch --out cache/factory
python scripts/port_intake.py pNPvDSxA --jars cache/port-jars --out cache/exact
python scripts/port_intake.py --locked cache/friends/intake.lock.json --out cache/replay
python scripts/port_intake.py --mrpack cache/update.mrpack --against cache/friends/intake.lock.json --fetch --out cache/update
```

Choose an unused output directory under `cache/`. Exact version IDs and project slugs query the Modrinth API. The optional game version and loader filters apply to project lookups, which select the newest listed stable release. For a local pack, only the index is read. The default selection includes required server mods and data pack ZIPs. Use `--include-optional` for optional server entries. Review other files, client-only entries, overrides and third-party URLs in the lock. No pack overrides are extracted.

The intake reads matching local filenames or the cache first. Only `--fetch` permits missing archive downloads. It verifies size and SHA-512 before using a file and keeps different builds of the same filename separately. A locked replay rechecks the files offline. For Modrinth API lookups the lock includes license metadata and unsatisfied required dependency references. An index by itself does not identify all dependency or license constraints. Check the rights for each release separately.

Pass `manifest.json` to `port_suite.py` or `port_batch.py --plan`. On an update, `changed.json` selects just the new and changed archives with previous versions paired where available. Check removals, environment changes and dependencies in `intake.lock.json`. The archive hashes establish identity, without establishing behavior or granting permission to redistribute the contents.

## Plan a new port or update

```sh
python scripts/port_batch.py cache/new.jar --plan --port-dir mods/demo
python scripts/port_batch.py cache/releases.json --plan --limit 5
python scripts/port_batch.py cache/releases.json --plan --json
```

Use JDK 25+ and either a local JAR with an existing or prospective port path, or the [pack manifest](#find-shared-work-across-a-pack). No network access, package execution or port writes are needed. A release pair includes changed method signatures and registration deltas. The plan checks release digests across the scans. It counts recognized item, block and goal declarations separately from candidate data files. Missing data may already be implemented in code.

Follow the highest-impact gap that affects a real player action. The ranking counts distinct port paths and classes or methods, so a mob with many copies of a goal counts once for that constructor. SDK matches need a check of event timing and return values. Use `--json` for exact data paths, skipped declarations, suggested species and unresolved goals. Narrow a hook with [the hook survey](#find-shared-gameplay-hooks).

For existing ports the plan checks each reviewed `<family>-rules.json` against the Rust output listed in [`port_modules.RUST`](../scripts/port_modules.py). It exits 1 for a changed or missing output, missing policy for those modules or invalid selection. Inspect the drift before regenerating. A clean exit only describes these static checks. It cannot verify that the module runs or that other handwritten code matches. Run [native probes](#check-installed-native-packages) and a scenario for the player action. See [the automation plan](PORT-AUTOMATION.md) for the remaining work and the evidence to keep.

Run the same plan after a Minecraft upgrade, even with unchanged mod JARs.
It checks literal `minecraft:` IDs in native calls for game events, sounds,
particles, attributes and status effects. It follows one level of simple
local functions that pass an `&str` directly to the SDK. For example, a
1.20.1 call to `minecraft:entity_roar` needs review against the 26.3
registry. Compare the same vanilla behavior in both releases before
choosing a replacement. Verify the result with a listener or client.

The JSON report includes `registry_sha256` for the engine inputs and
`registry_references` per port, with counts and file locations for missing
IDs. A null report means the engine assets were unavailable. This check is
advisory. It matches call shapes without resolving Rust types. Constants,
computed values, macros and custom namespaces need separate checks.

### Import a guide

Use [entity buttons](../mods/alexs-mobs/book-rules.json) for a separate index
or [chapter links](../mods/alexscaves/book-rules.json) for a research book.
Review the namespace, book folder, action ID, intentionally unlisted pages
and allowed research categories. Run the first command without `--write` to
inspect page and link counts and the visual fields that need separate work.

```sh
python scripts/port_books.py cache/mod.jar --port mods/demo --write
python scripts/port_batch.py cache/mod.jar --port-dir mods/demo --modules --adopt book --write
scripts/pack-mod.ps1 -Crate demo -BookJar cache/mod.jar
```

The first write creates `src/release_book.rs`. Wire its `BOOK` to item use
and menu clicks. Recheck access with the player's current progress, including
direct page requests and page turns. Verify locked and secret links before
and after research, then check a second player and restart. The module updater
stops on retired pages and changes to an existing parent or unlock key.

Only navigation metadata and a digest go into Rust. Use a local release you
are entitled to use. A full `-AssetPack` containing the guide supplies its
English text automatically. `-BookJar` reads just the guide for a local server
package. Both paths verify the generated module before staging any paragraphs.
With neither source, the mod supplies its own fallback. Models, illustrations
and embedded recipe widgets still need client work.

For a local test of every entry, pass the book item and a fresh scenario
path. The check verifies each title and a sample of its opening text, so keep
it with the local assets. For a research book where each use grants the next
category, add the unlock item and its custom data field in progression order.

```sh
python scripts/port_books.py cache/mod.jar --port mods/demo --item demo:guide --scenario cache/guide.txt
python scripts/port_books.py cache/caves.jar --port mods/alexscaves --item alexscaves:cave_book --research alexscaves:cave_codex CaveBiome --scenario cache/compendium.txt
```

### Update generated modules inside a handwritten port

Start with the release used to generate the existing files. Choose only the families you have reviewed. [`port_modules.OUTPUTS`](../scripts/port_modules.py) maps each family to its owned path, including `models` for block states, `layouts` for menus and `colors` for the spawn egg palette. The first command previews the adoption. Repeat it with `--write` to record the matching files in `module-lock.json`.

```sh
python scripts/port_batch.py cache/old.jar --modules --port-dir mods/demo --adopt goal spawn
python scripts/port_batch.py cache/new.jar --modules --port-dir mods/demo --against cache/old.jar
python scripts/port_batch.py cache/changed.json --modules --write
python scripts/port_batch.py cache/changed.json --plan
```

When a **new Rust module family** has a reviewed policy but no generated file
yet, use the common initial writer before adoption. Pass one explicit
existing handwritten port and its exact primary receipt JAR, or the
family's reviewed alternate archive as the actual input. For a new port
without a receipt, provide its separately reviewed `--source-sha256`.

```sh
python scripts/port_batch.py cache/old.jar --port-dir mods/demo --initial-modules block_defaults scalar_components
python scripts/port_batch.py cache/old.jar --port-dir mods/demo --initial-modules block_defaults scalar_components --write
python scripts/port_batch.py cache/old.jar --port-dir mods/demo --modules --adopt block_defaults scalar_components --write
```

The first command previews missing files (exit 1). Initial generation runs
the existing selected-family evidence and renderer, checks exact source
and policy inputs, creates only missing outputs, refuses any local edit or
already adopted family, and does **not** write `module-lock.json`. Review the
initial files/native adopters before the separate matching adoption.
Families that require different explicitly pinned archives are staged
separately. For the same new family in several independent ports, a JSON
manifest of exact `{port, jar, sha256}` entries can use the same initial
writer. The currently reviewed batch input closures are
`block_defaults`, `block_shapes`, `block_strengths`, `item_stack_limits` and `machine`; other families still use one explicit port.
SHA-256 is mandatory for each archive, even when a port has a receipt;
batch writes remain directly under `mods/`.

The optional `block_strengths-rules.json` and generated `src/release_block_strengths.rs` select exact release-primary class hashes and literal `Properties.strength(F/FF)` arguments in fresh constructor properties or direct static Identifier-to-properties helpers. Reviewed helper consumers and forwarding constructors keep the native adopter's owner relationship explicit. The output contains only selected f32 strength bits; it does not infer inherited material, resistance when unselected, map color, sound, tool tags or external superclass behavior. The existing review-only material probe and ordinary block generation are unchanged.

A locked literal-strength policy can append new reviewed bindings and their exact class hashes on the same primary release with `--modules --extend-block-strengths <prior-full-commit>`. The existing tracked rules, previous class pins, rendered argument proof and complete output must reproduce first; old bindings cannot change or retire. The selected module and receipt update only after every sibling output and input is checked, including a batch manifest. This is literal argument authority, not a change to native gameplay or inherited material.

```sh
python scripts/port_batch.py cache/initial.json --initial-modules block_defaults --json -j 1
python scripts/port_batch.py cache/initial.json --initial-modules block_defaults --json -j 3 --write
```

The batch reports each exact generated file SHA-256 in input order. Compare
the required preview and write reports to confirm identical generated bytes.
Workers only prepare independent inputs; physical shared archives run
serially. One parent rechecks all pinned sources and observed inputs and
creates only missing files after every analysis has passed. No receipt is
written. Adopt each reviewed port separately using the existing command.
Existing locked generators still use the normal update, `--against` and
`--regenerate` paths below.

`block_shapes` binds specific released static final `VoxelShape` fields to
an exact initializer, literal six-double `Block.box` call (or a verified
same-class operand-for-operand helper), and an exact block shape getter
that returns each chosen field unchanged. The rules pin the complete
normalized initializer and consumer method digests. Select `pixels` for integral
`ShapeBox` coordinates or `collision` for normalized `CollisionBox`
coordinates, including bounded fractional pixels. The generator does not infer shape selectors, rotations,
compound geometry or different collision/outline behavior. Review the
native adopter against its existing bit-exact coordinates before locking
this family; a changed source or selector requires review. Exclude other
mod archives and ambiguous or shadowed dependencies.

Existing primary startup defaults can grow without hand-writing generated
Rust or replacing a reviewed lock. For the additive scalar case, use
`--modules --extend-settings PRIOR_COMMIT` with the full commit containing
the exact prior tracked settings rules. On an unchanged primary release,
the generator first reproduces the old rule's selected field proofs and its
locked output bytes. A flat TOML policy can add explicitly selected scalar
paths and types; a multi-owner policy can append independent TOML scalar
sections, retaining the earlier section order, selected fields and typed
startup bindings.
Provider-dependent policies, templates, retired fields and edits to any old
rule are not this path. The parent verifies the old field projection, new
selected names, all observed inputs and sibling receipts before writing.
For example, the Caves and Create settings additions use this exact prior
tracked-rules commit and a pinned manifest for the affected ports. Replace
the example hash with the exact reviewed prior commit for another scope:

```sh
python scripts/port_batch.py cache/same-releases.json --modules --extend-settings 272f011c368bc002b681294279c9d684a1946c43 --json -j 1
python scripts/port_batch.py cache/same-releases.json --modules --extend-settings 272f011c368bc002b681294279c9d684a1946c43 --json -j 3 --write
python scripts/port_batch.py cache/same-releases.json --modules --json -j 3
```

The manifest has ordinary `{port, jar}` entries; the existing lock pins the
primary archive. Review actual generated values and unchanged native
consumers. A generated default does not by itself add live configuration
behavior or establish any other gameplay parity.

On updates, supply a single pair or the pack manifest with `against` for every changed release. A preview exits 1 for pending changes. The updater reproduces the recorded release with the checked-in rules, checks for removed spawns and changed egg bindings, then checks every local output before writing. Batch writes require existing ports directly under `mods/`. Run the same update again after an interruption. Each file is replaced separately and the lock is written last for each port.

For a shared generator change, keep each port on its recorded release with unchanged rules. Preview the affected files with `python scripts/port_batch.py cache/releases.json --modules --regenerate motion`. Add `--write` to refresh just the named families and their locks. The manifest can include ports without that family. Run release comparisons separately. Every port must pass the local edit check before any files are written. Review the Rust diff, adapt handwritten callers if needed and rerun the affected gameplay checks.

Local edits, missing files and changed rules still require review. To approve a revised policy, first reproduce and review its output on the recorded release, then run `--adopt` again for those families. Adoption requires a match and never overwrites the selected source files. Entry points, handwritten modules, assets and gameplay fixtures stay outside the lock. Whole-project `--projects` still refuses to adopt an existing handwritten port.

## Trace a named Java factory

```sh
python scripts/port_factories.py cache/releases.json
python scripts/port_factories.py cache/release.jar --json
python scripts/port_factories.py cache/release.jar --port mods/demo --write
python scripts/port_batch.py cache/release.jar --port-dir mods/demo --modules --adopt factory --write
```

Start with the first two commands when an item, machine or entity is missing from the normal registry reader. Each row links a literal path to the caller, registration method, factory and, when resolved, a constructor and descriptor. A nested constructor belongs to a surrounding builder. Review that builder before using it. An ambiguous or conditional call never qualifies for generation. The inventory includes ordinary methods that accept a name and a factory, so check which registry the call actually writes.

The last two commands bootstrap and lock a reviewed set of IDs and English names. [Create's policy](../mods/create/factory-rules.json) selects direct zero-argument constructor references passed to a static `(String, Supplier)` registration method in the same class initializer. The label, expected owner, constructor and namespace must agree with the release. Bring the generated `release_factories` module into the crate. Keep the handler implementation separate. On updates, `--plan --against` lists changed implementation methods in the factory row and reports the unbound paths. Check the server behavior before refreshing with `--modules`.

[Backpacks](../mods/sophisticated-backpacks/factory-rules.json) also binds NeoForge DeferredRegister item and block factories. Specify the declaring owner per group when registrations live in different classes. Direct references must take the matching Minecraft properties type. For a configured lambda, inspect the constructor, field reads and method body in the release first. Pin its constructor and the normalized `code_sha256` from the factory report. Any code change requires review. Automatic additions refuse indirect constructors. These bindings provide identifiers and labels only.

To add a reviewed path, use `python scripts/port_batch.py cache/release.jar --port-dir mods/demo --modules --bind-factory unloaded`. Pass one or more literal paths and inspect the proposed files before adding `--write`. The importer looks up each constructor and updates the policy, Rust constants and lock together. This requires the recorded release and an exact match for previously reviewed files. Repeating an existing binding makes no changes.

When the same owner registers several kinds of entries, bind each additional
method under a separate prefix. For example, Create registers both conditions
and instructions. Preview the instruction bindings with
`python scripts/port_batch.py cache/release.jar --port-dir mods/create --modules --factory-group instruction registerInstruction create.schedule.instruction --bind-factory destination package_delivery package_retrieval`.
The group prefixes the Rust constants and check keys, such as
`instruction_destination`. The release ID stays `create:destination`. The
importer rejects collisions and changes to a recorded group's method or label
prefix. Use the prefixed key when adding a scenario with `--cover`.

When two factories use the same Rust module, mechanic and SDK operation, link the
new server check through its reviewed sibling. The importer resolves the exact
JVM method, including its descriptor, from the locked release.

```sh
python scripts/port_factories.py cache/release.jar --port mods/create --link-check redstone_link --like powered --scenario create-train-link-off --scenario create-train-link-pair --review "Wait across a restart for both frequencies in another loaded world. Inverted waits require all matching transmitters to lose power."
```

Preview first, then add `--write` to append a new entry to `hook-checks.json`.
An existing review cannot be replaced. Both sites must be distinct, unambiguous
server overrides, and each named scenario must load this package. The link is a
test selection rule. Run `--verify-actions` to establish actual behavior.

For a scenario that uses several reviewed factories, associate it with each
handler in one pass. This preserves earlier checks and review notes, ignores
duplicate names and refuses the whole batch if any binding is missing or
ambiguous. Run once per participating package. Preview without `--write`.

```sh
python scripts/port_factories.py cache/release.jar --port mods/create --cover powered delay redstone_link --scenario create-train-wait-groups --write
```

## Import a related group of fluids and buckets

Native policies can opt into `bucket_sounds` to keep the exact released fill and empty actions with the native fluid registration. The existing fluid reader resolves typed fields through the Forge/NeoForge sound constructors and checks their original event definitions. It writes the two named actions to `data/<namespace>/fluid_transfer_sound/<source>.json`, or an empty profile when the release leaves both to the liquid-family defaults. Create 6.0.10, Create Crafts & Additions 1.7.2 and Alex's Caves 2.0.2 use the same profiles for real Hose transfers; Acid and Purple Soda have separate authored actions. Custom cue names extend the existing local release audio allowlist. No original recordings are copied by the importer.

Use `port_fluids.py` without a port to list Registrate fluid factory descriptors and refusals. Review the factory and its helpers before binding it. The [Dragons Plus policy](../mods/create-dragons-plus/fluids-rules.json) selects the enabled Fabric dye feature, its tag groups, water solvent and 81,000 droplets per bucket. The reader checks the source, flowing fluid, bucket, item model, label and both mixing directions against the release. Optional variants stay in the report. Unknown conditions, ambiguous tags and fractional millibuckets stop generation.

For native world fluids, opt in to `native.bucket_items` to generate the *item* registration as well. The Forge source supplier must reach the same vanilla BucketItem constructor as the returned properties. For Registrate, pin the supplied nested library (and the exact sibling provider when another mod supplies it); the default bucket factory's properties are followed by the item's own typed settings operators in order. A custom constructor, unrecognized callback, changed library or other fluid supplier is not inferred. The existing static-item emitter writes stack defaults and ordinary crafting remainders. This does not infer drinking, dispensing, machine emptying or world placement rules. See the [three-port Survival table](../tests/client/released-fluid-bucket-crafting.txt).

```sh
python scripts/port_fluids.py cache/addon.jar
python scripts/port_fluids.py cache/addon.jar --port mods/demo --write
python scripts/port_fluids.py cache/addon.jar --port mods/demo --check --scenario cache/mixer.txt
python scripts/port_batch.py cache/addon.jar --port-dir mods/demo --modules --adopt fluids --write
```

The same module can emit native world-fluid definitions instead of a dyed family. The Create, Create Crafts & Additions, and Alex's Caves policies name the reviewed Java fields. The pass follows the registered source/flow relationship, bucket and block, extracts literal density, viscosity and flow-builder values, and confirms each referenced release resource. It writes Rust definitions only, never copies art.

Loader and SDK choices are independent. For example, an Alex's Caves fluid type's light argument is not the light of the placed block. Its native projection retains the released Acid block's emission, existing bucket display names, and current placement settings explicitly. Forge path and sound callbacks, custom reactions and Create renderer-specific tint/transparency are not generated. Dynamic property setters, duplicate fields and unproven supplier links fail before write.

Run the same `--check` command with the pinned JAR. On a release update use `--against` or the normal guarded module refresh; source, flow, bucket, resource or ABI changes require review. Run the port's ordinary bucket placement, flow, recovery and reaction scenarios after regeneration.

Native policies with reviewed `bucket_items` can opt into `registration_glue: true` to generate the existing registration sequence: require ABI 1 native or ABI 2 placement support, register bucket items, then register source/flow definitions in declared order. The port still owns startup, reactions and any custom callbacks. Wire the generated helper (or the table for other policies) into the port's registries, then run the generated scenario with Create and the addon installed. It drives powered mixers and checks that the inputs disappear and the exact outputs appear. The module lock covers the Rust table, recipes and tags. Use [module updates](#update-generated-modules-inside-a-handwritten-port) for later releases. Changed factory or helper bytecode requires another review. Contact effects, pipe interactions and feature configuration need separate gameplay work.

## Generate release settings and verify saved slots

For an unconfigured release, `port_batch.py JAR --plan --port-dir mods/demo --json` includes `settings.suggestions` and `settings.review` when the survey finds candidate settings. Existing policies exclude already selected fields from the plan. Run `python -B scripts/port_settings.py JAR --draft` for the independent survey. Add a quoted owner after `--draft` for one proposed policy. Add `--toml` only when its verified startup paths share a spec. Check the consumers, merge reviewed fields into `settings-rules.json` and exercise the generated module. Drafts alone never write a policy or qualify a mechanic.

Inspect a Forge or NeoForge release on JDK 25+. The first command prints the digest, owners, constructor descriptors, assignments, config keys, bounds and refusals. The JDK reads class files without loading the mod.

```sh
python scripts/port_settings.py cache/release.jar
python scripts/port_settings.py cache/release.jar --port mods/demo --write
python scripts/port_batch.py cache/release.jar --modules --port-dir mods/demo --adopt settings --write
python scripts/port_batch.py cache/update.jar --modules --port-dir mods/demo --against cache/release.jar
```

Use `python scripts/port_settings.py cache/release.jar --source-facades` to inspect a different shape: a packaged cross-loader builder, a literal configuration path, a complete balanced settings method and direct or exactly forwarded primitive arguments. This reports Saints Dragons' Worldroot and armor call sites even though the normal settings owner list does not select its facade. The reader preserves the builder references and their class fingerprints, not its loader implementation, call order outside the inspected method, live defaults or native eligibility. Check the real provider and consumption policy separately. This flag cannot be used with `--port` or `--write`.

Select the owner in `settings-rules.json`. For scalar fields, specify a native type and the exact supported bounds, or just `bool`. For a repeated group, specify the class and its two ordered integer parameters. See [Backpacks](../mods/sophisticated-backpacks/settings-rules.json) and [Storage](../mods/sophisticated-storage/settings-rules.json). Connect the generated constants in `src/release_settings.rs` to the existing Rust defaults. Keep saved data and server overrides separate. The first write only creates a missing file. Use the module updater afterwards.

Use `additional_values` when the release splits final settings across several builder classes. Map each exact JVM class name to the same field rules used in `values`. Check which builder the live configuration actually uses before adding an owner. The importer reads each selected field only from that class in the same release. An absent constructor, duplicate field, computed default or change to the reviewed bounds stops generation. For Backpacks this keeps tier sizes, Inception, mob loot, container rules and carry limits in one generated module.

Use `startup_scalars` to generate the exact section path, key, default and bounds together. The generated Rust bindings replace the matching startup parser inputs, as in [Crafts & Additions](../mods/createaddition/settings-rules.json), [New Age](../mods/create-new-age/settings-rules.json) and [Simple Storage Network](../mods/storagenetwork/settings-rules.json). The reader follows balanced Forge/NeoForge builder sections in a straight-line builder constructor or static initializer. A private initializer helper must have one direct call and no seen re-entry or method handle. For [Small Ships](../mods/small-ships/settings-rules.json), the same pass follows separate Server and Client builder locals through their own helper and final spec, proving the exact nested keys. Boxed literal defaults without authored bounds do not acquire invented limits; sections touched by a separate unresolved setting factory stay opaque. The reader checks single writers and refuses computed keys; it does not prove reflection or external mutation. Literal lists can coexist with scalar bindings without generating their policies. Keep custom fallbacks, warnings and saved data handling in the native port. An original setting no gameplay code reads need not have a native binding.

For TOML-backed ports, add `"startup_reader": "toml"` beside `startup_scalars` and depend on [the shared reader](../shared/startup-settings). Generated bindings then read their exact nested table, key, default and numeric bounds directly. `binding.or_default(&table)` silently rejects invalid values; `binding.read(&table)` distinguishes malformed values from missing ones so the port can warn. Only use the floating-point `clamped` reader for a consumer that intentionally saturates its configured override. JSON file handling and reset scope, non-scalar lists, file failure and reload behavior remain port-owned. A JSON reader can still use the generated scalar's default and `accepts(value)` for the same authored bounds, without changing its file format or policy on invalid input.

Use a top-level `startup_bindings` map to generate the actual native settings struct, default and TOML decoder together. Each field names a selected scalar (or an ordered list of same-type tier scalars) and its reviewed native type. Missing, reused, or mixed sources and unchecked narrowing are rejected. Create, Crafts & Additions and New Age consume these generated structs. For Create's Fluid Tank, the constructor must assign each literal to its own final setting through Catnip's embedded, verified integer range, and the owning section must return a literal name. The native fluid manager still applies the bucket-to-mB conversion, native representability limit and multiblock rules; addon tank families keep their own settings.

A port with an existing native serde JSON object can opt in to `json_groups`: an ordered list of named groups, each with an exact list of already selected legacy scalar names and explicit boolean `copy` and `deny_unknown` options. This generates `Json<Name>` with the unchanged camel-case keys, serde defaults and, for unsigned scalars, a separate `valid()` check using the originally reviewed bounds. An explicit extended group adds `mode` plus reviewed field objects naming `key` and `source`: `serde` retains direct serde field admission and can project a named parameter of an exact prior forward-constructor tuple (all tuple types, order, values and bounds must already be selected); `value_strict` reads the existing JSON Value object, inherits missing typed fields and rejects malformed or out-of-bounds values; `value_lenient` independently defaults malformed fields and can explicitly widen a prior u8/u16/u32 default to i64 for an existing signed input and caller-owned clamp. Only Value readers may name an exact existing native field alias. The owning Rust reader still decides whether to reset a single group or the complete file, warns or refuses registration, and controls reload, outer JSON handling and clamp behavior. Keep unproved options, provider tuple projections and unreviewed custom value decoders handwritten; this does not claim Java JSON behavior. Add only new groups with the existing `--modules --extend-settings PRIOR_COMMIT` guard for applicable primary-only policies, which regenerates the old exact scalar proof/output from the unchanged primary release, preserves the old output bytes as a prefix and verifies ordinary full regeneration. These groups are consumed by existing native readers; do not mark gameplay complete from binding generation alone.

For a pure native binding render when the original archives are not present, the separate first option `--render-locked-json-settings` accepts a JSON manifest containing only exact `{"port":"mods/demo"}` entries, a verified full `--prior-commit` on the locally fetched protected main and current HEAD, and optional `--json` / `--write`. It is not an archive-scan fallback. The prior tracked rules, generated Rust and module lock are read by exact un-replaced Git blob identity; the selected old raw rule and output must match the locked digests. Only new named groups over already compiled unique bool/unsigned literal constants or exact reviewed forwarded tuple members and unchanged reviewed bounds may be rendered, with the old Rust bytes as a prefix. An already locked optional `settings-provider.json` is permitted only as an exact immutable same-family sibling: its old Git bytes, raw digest, provider identity and group names must match, its lock row is unchanged, and every new JSON field selects a direct prior scalar only, never any provider or forwarded tuple. All other recorded sibling rules, outputs and resources remain byte-identical; any retained supported display projection must reproduce its exact old digest as well. All ports preflight before the parent publishes only the settings output and lock, accepting only a complete exact old or rendered pair. Re-run this same render-only mode for a no-change check. Its explicit receipt reports retained evidence (including any unchanged provider receipt digest), never fresh release extraction or sibling archive qualification. The separate full original-archive generation, with its original provider proof where applicable, must still reproduce these exact bytes when the verified originals become available.

For an upgrade configured through a shared library, inspect `forwarded` in
the scan. It records the constructor, any local factory, the label and the
literal arguments supplied by the mod. The path must match the final field
name. A static factory must pass the builder, label, path and every integer
argument to a new instance in order. Select the exact fields and ordered
`parameters` under the constructor's class in `forwarded`. When the class is
in the same archive, the reader checks the actual field names, argument
order and range definitions too. Storage uses this for the six inputs per
Hopper tier. For external classes the scan only proves call-site arguments;
review the names and bounds in the library whenever it changes. Updates
stop for changed factory routes, renamed fields or smaller values.

If the mod passes **no numeric defaults**, the scan leaves an external
`(Builder, String, String)` call under `review`. To inspect a provider without
loading either mod, pin its archive SHA-256 in `provider.sha256`. Under
`provider.groups`, select each constructor class, its caller `fields` and
ordered `parameters` (key, native type, minimum, maximum). See
[Storage's cooking profiles](../mods/sophisticated-storage/settings-rules.json).

```sh
python scripts/port_settings.py cache/storage.jar --port mods/sophisticated-storage --provider cache/core.jar --check
```

The reader follows direct constructors and simple static factories, including
a builder pop before returning the same instance. It checks the original
builder and path, unchanged parent arguments, final fields and literal
`defineInRange` values. Labels may supply comment text, never keys or limits.
Use `f64` with floating-point bounds for doubles. Check both the serialized
key and backing field: their names can differ. Computed values, substitutions,
duplicate keys and unbalanced paths stop generation.

A direct external constructor in `forwarded` may take integer defaults **and**
declare extra literals itself. Select this profile under `provider.groups`,
not twice. For example, Storage passes the Advanced Jukebox size (12); its
library supplies the row width (4). The receipt records the caller argument
index, not a shared constant. Every argument must reach exactly one ordered
field, unchanged and within the provider's literal bounds, for every caller.
Reordered, duplicated, omitted or computed arguments require review.

A provider may forward an unchanged prefix to a parent before assigning
its own fields. For example, the Magnet constructor forwards two slot
settings, then assigns the third argument to its range. A concatenated
display label is allowed only as a comment. A Boolean field such as
`["voidAlwaysEnabled", "bool"]` requires a literal `define(String, boolean)`
and a final field. The receipt records a JSON boolean and null bounds;
numeric substitutes and inherited fields assigned twice fail review.

A final `ConfigValue<List<String>>` (or `? extends String`) can use a
`["key", "strings"]` rule. The reader accepts `List::of` for an empty
default, or a local, capture-free supplier returning `List.of` with up to
ten short literal tokens. The example supplier and validation predicate
are checked as separate, unbound arguments, never run or treated as
defaults. Review changes to a list before regenerating. Storage's Compacting
Upgrade reads its hollow 3×3 pattern and empty per-item overrides this way.

For a new port, `--provider ... --write` creates the Rust file and
`settings-provider.json`. For an existing port, generate into a fresh
directory with the proposed rules, review both files and adopt the matching
settings module on its recorded release. The lock covers the rules and that
receipt. Without `--provider`, checks replay the receipt against the caller;
they do not inspect an updated dependency. Verify provider compatibility and
rerun the explicit scan when either archive changes.

The same `forwarded` rules can select sections constructed with a parent, a
literal label, an integer and an empty string array. The section must pass
the boxed integer to `define(key, value)` through its parent and store the
result. A trailing builder call must return the original section. Check the
provider path, config key and backing field in the report: each is tracked
separately. A second writer to the section or entry stops selection. A null
`bounds` value means the provider exposes no range here; choose explicit
native limits in `parameters` rather than inferring provider validation.
For another declaring class, put its map of section classes and rules under
`additional_forwarded[owner]`. No runtime overrides are inferred.

For `groups`, a profile constructor must receive the builder, a literal label and two integers and forward them to matching range definitions. A conditional default, a computed limit, a mismatched key or an unsupported type needs review. The updater also stops for new, retired or relabeled profiles and reduced capacities. Check existing saves before choosing a migration. A matching module covers the selected defaults only.

Use `values` for final scalar fields. [Curios](../mods/curios/settings-rules.json) opts into `initializers` for non-final fields. A direct literal assignment may include literal builder comments and translations. The reader counts writes throughout the release, including helper methods and setter handles. A second writer or an ambiguous field name and type stops generation. This proves the selected constructor default only. Runtime overrides, reflection and code in other releases remain outside this check.

For Forge, preserve the literal key and section path in the draft. Spaces, aliases and a dot inside a quoted key can distinguish settings. For Cloth AutoConfig, the draft pins the `@Config` name and the declared primitive types of supported public mutable instance fields on a `ConfigData` class. These are direct constructor defaults. Check actual registration, side, consumers and runtime overrides before adopting them. A bundled library can include example settings that the mod never reads.

For mutable Zeta `@Config` booleans and integers, select `literals` on a [reviewed class](../mods/quark/settings-rules.json). The reader requires a direct assignment in the static initializer or a single no-argument constructor. It also checks for conflicting writes and setter handles elsewhere in the JAR. The numeric limits here come from the Rust consumer, not an inferred Java UI range. This does not cover runtime overrides, reflection or separate dependencies.

To check a vanilla item use, start with the [sponge fixture](../tests/fixtures/quark-water-sponge.toml). Its `[use_item]` describes the marked stack, aim, hand slot (0–8 or -106 for offhand) and disabled controls. Supply the before and after states in `[[cells]]` and the disabled files beside the fixture. The generator reuses the survival hand debit and world checks across a normal restart and all three transfer fault points. Use it only for a journaled one-item placement without a return item.

```powershell
python scripts/port_recovery.py tests/fixtures/quark-water-sponge.toml --out tests/scenarios
python scripts/port_batch.py cache/release.jar --port-dir mods/quark --hooks --select 'scenario:quark-water-sponge-*'
```

The hook plan's `item_rays` maps exact JVM sites to the Java item, block and fluid mode, a suggested SDK operation, local settings, checklist and scenarios. A repeated or indirect operand remains ambiguous. Adjacent constants are review hints, not proof that a branch runs. The packet scenarios must still verify aim, permissions, collision and payment.

For blocks, map the label tokens to release blockstates and identify the saved byte or integer fields in the optional `blocks` section. The generator refuses missing and duplicate block IDs. After building the native package, exercise the fields in a fresh world.

```powershell
python scripts/port_settings.py cache/storage.jar --port mods/sophisticated-storage --scenario cache/slots.txt
scripts/scenario.ps1 -Scenario cache/slots.txt -NoCache -FailFast
```

The scenario checks the typed defaults on placement, sets larger saved counts within the release bounds, restarts, and verifies each value with a distinct console reply. Run the [inventory](../tests/scenarios/sophisticated-storage-item-inventory-slots.txt) and [upgrade](../tests/scenarios/sophisticated-storage-item-upgrade-slots.txt) scenarios separately for actual items and server overrides.

Keep performance changes in handwritten Rust or in the generator that emits a reviewed file. For example, tune pathfinding in the shared Rust goal and leave the speed and priority in the generated registration. If the emitted code itself needs to change, update the generator and review the diff on the pinned release before adopting the output. This keeps that change reproducible on the next mod update.

The lock records source generation only. Repack the shipping crates, run the relevant native probes and play the affected scenarios. A matching file can still be unwired. Repeat the checks after a Minecraft update even if the mod JAR is unchanged.

## Verify a fixed merchant payment

Start with a local JAR and the [fisherman fixture](../tests/fixtures/quark-fisherman-legs.toml).

```powershell
$jar = "cache/port-jars/Quark-4.1-490.jar"
python scripts/port_trades.py $jar --port mods/quark --check tests/fixtures/quark-fisherman-legs.toml
python scripts/port_batch.py $jar --port-dir mods/quark --modules
python scripts/port_recovery.py tests/fixtures/quark-fisherman-legs.toml --out tests/scenarios
python scripts/port_batch.py $jar --port-dir mods/quark --verify-actions target/mods --select "*CrabsModule.onTradesLoaded*"
```

Without `--port`, the survey lists methods taking a merchant event and the operands of direct list additions. It reads constructors, static factory calls and uncaptured offer lambdas, never executes the JAR and never treats a field name as an item ID. Match the full JVM handler to `--hooks` before linking a test. A helper can have the same event parameter without being a subscriber. A recipe with computed operands, a destination map or an enchanted book still needs review.

The [trade policy](../mods/quark/trade-rules.json) pins a reviewed handler fingerprint and binds one Java field to a custom item. A single direct `EmeraldForItems` call supplies the profession and level references, payment count, max uses and XP for [the native offer](../mods/quark/src/release_trades.rs). Use `--port` with `--write` to create the initial module, then `--modules --adopt trade --write` to record it. A changed handler requires review. The optional `--check` compares the generated payment to the independent fixture and checks that both scenarios are linked to the same handler. Review the field-to-item mapping, flag, carrier and price multiplier separately. Only the local `[trade]` table supplies scenario values. Use `--write` on the recovery command to regenerate the pair. Omit `config` for an offer without an off switch.

A [control pool](../tests/fixtures/quark-fisherman-legs/pool) samples two offers but supplies only one bread sale. The native package must add the other offer. A Survival player tries the plain carrier, then pays the real item for one emerald. The scenario checks exact slots, totals, drops and uses before and after a normal restart. A separate [disabled config](../tests/fixtures/quark-fisherman-legs/disabled.json) leaves just the control. This does not test random selection rates, forced crashes or client art.

A reviewed `static_specs` settings policy selects final booleans and bounded integers from a single Forge-family builder. The importer checks the original receiver, each key and section, all assignments, and the final build. The [Veggies Delight fixture](../tests/fixtures/port-import/veggies-settings/settings-rules.json) reproduces 17 constants. Use `port_settings.py $jar --port $fixture --check` to detect changes. Each reviewed mechanic selects its own merchant handler. The native plan only credits the matching generated file; it does not infer a runtime toggle or a mod port.

The `stress` module reads selected Registrate block builder chains from the exact local release. Create defaults come from `CStress`; block-specific overrides live under `[kinetics.stressValues.v2.impact]` and `[kinetics.stressValues.v2.capacity]` in the port’s `server.toml`. Create: New Age’s deferred registry binds literal coefficients instead; Crafts & Additions binds its own integer configuration, with the released float divisor only on the per-256-RPM paths. For a helper-backed block, list the release-local operator factories under `helpers` by class and method; the pass follows a single returned builder (including nested decorators), and rejects conditional, swapped or foreign builders. Runtime lookup uses the actual block registration, not its shared block entity type. See the [three-mod native production line](../tests/scenarios/released-kinetic-stress.txt) and [configured Belt controllers and variant loads](../tests/scenarios/configured-belt-helper-loads.txt). Use `--modules --adopt stress` with the port’s reviewed `stress-rules.json` and pinned archive. Computed registration chains or unrecognized suppliers are held rather than emitted as a zero or a global config default.

### Generate single-neighbor block support

Select released block classes in `support-rules.json`. A bounded data-flow
reader follows `canSurvive`, including direct same-class helper forwarding,
across named and Forge/SRG methods. The emitted `release_support.rs` keeps
non-air, center support, sturdy face, collision and replaceability distinct
and binds them to the same actual neighboring position.

The native SDK runs these predicates at a port's existing placement or
survival callback. A generated predicate does not prove neighbor-update
timing, unloading behavior, drops, or waterlogged restoration. Ports
retain those lifecycle decisions and must verify paying/support-loss cases
in-game. Inspect `block_support` in the plan for the exact source method
and selected rule; use `--modules --adopt support` on the first exact release.

### Bind complete native boolean state order

A previously verified primary `block_defaults-rules.json` can select
`native_boolean_variants` for a binding that already proves every property and
emits its literal boolean constants. Each selected binding names `rows` or
`rows_and_selector`. The property list defines the existing native registration
order; each field enumerates its reviewed default first and its complement second.
The generated ordered rows pair the exact boolean tuple with the complete property
string. The optional direct selector uses the same rows for placement values without
reconstructing a string or reordering any properties. Alex's Caves' Abyssal Altar,
Gobthumper and Nuclear Siren, Create's Depot and Refined Storage's Interface use
these rows. Native registration still owns physical/model variants, state IDs and
transitions, placement signals, water, and the conditions for accepting a state.
Previously unselected forms retain their existing native fallbacks.

When only these bindings are added to an existing primary locked policy, the
explicit `--render-locked-boolean-variants` uses a port-only JSON manifest and
full verified protected prior commit. It appends rows to the exact old generated
bytes using only the existing proved constants; the prior lock, all raw siblings
and all previous property/domain bindings must match. Preview, write and the
no-change check use the same guard. Its receipt explicitly does not claim fresh
archive verification; ordinary regeneration from the verified original is still
required when that input is available. Check the complete native order/selector
and physical model equality independently, without crediting new gameplay.

`native_domain_fragments` selects existing complete reviewed enum or integer
property domains for ordered static `property=value` strings. Create's belt,
Storage's limited barrel and Alex's Caves' confection oven use these fragments;
native facing, water, model, registration order and placement policy stay unchanged.
For a prior protected lock, `--render-locked-domain-fragments` uses the same
port-only exact raw prior/current receipt guards and appends only those fragments.
An existing alternate archive pin stays distinct and unchanged; no fresh archive
verification is claimed. Ordinary extraction generates the same fragments.

### Generate released entity traits

Use `entity_traits-rules.json` to select registered logical IDs and released
interfaces. The reader follows Forge/NeoForge registered classes, direct Zeta
load-listener factories, or Fabric class-keyed registrations and transparent
constructor wrappers. It keeps Java inheritance separate from both the spawn
bucket and the chosen Rust carrier. Unknown external inheritance stays unknown.

The generated `release_entity_traits.rs` can guard local behavior or publish a
read-only provider through `services::released_entity_traits`. Alex's Caves and
Quark use it for beam progression; Small Ships uses the actual hull traits for
ice breaking and shield fittings. Refresh the family with `--modules`; use
`--adopt entity_traits` for the first exact match.

### Generate Registrate machine owner groups

Use `machine_owners-rules.json` to select the release namespace, registration class and exact block-entity fields. The importer follows each constructor or direct factory through `validBlocks` to the registered block holders. The generated `release_machine_owners.rs` keeps their physical IDs in release order, including all three Energiser tiers that share one Java constructor.

Use the generated IDs for native registration and routing, then adopt with `--modules --adopt machine_owners` and the pinned archive. This selects an owner, not a tick, recipe or capability implementation. Computed holders and unresolved dependency registries stay in review.

An optional `native_registration_unions` object maps names ending in `_NATIVE_IDS` to an explicit ordered list of whole previously selected machine groups or their emitted capability aliases. The renderer concatenates every member in each resolved physical array, rejects repeated physical IDs and unknown or ambiguous sources, and appends static references to the unchanged generated arrays. Names and order belong to the native caller; an ordinary owner group is not evidence of a released capability or tick subscription. Easy Villagers uses different active-tick, automation, utility and all-station sets, Simple Storage Network preserves its existing hopper-admission set, and Create Crafts & Additions preserves the ordered wire IDs and the connector subset. These are exactly the existing native routes, not additional owners.

Where the original archive is not presently available, a separate explicit parent-only binding step may render the same projection from the protected prior primary Registrate/deferred owner arrays, provided the exact prior tracked policy, compiled output, complete lock and every locked sibling still match. It does not recover factory or provider bodies, relax ordinary archive verification, or change any existing rule other than adding this named projection:

```sh
python -B scripts/port_batch.py --render-locked-native-machine-owner-unions <port-only-manifest> --prior-commit <verified-full-protected-commit> --json
# After the exact two-path-per-port preview and review:
python -B scripts/port_batch.py --render-locked-native-machine-owner-unions <port-only-manifest> --prior-commit <verified-full-protected-commit> --json --write
```

The manifest contains only each exact `port` path. The report explicitly records `fresh_archive_verified: false`. Repeating the render must report no changes; run the selected generated raw-lock preflight, scoped Rust checks and native registration equality tests. A later ordinary release pass must generate identical bytes from fresh verified primary factory evidence, including the same ordered union selection. Do not hand-edit generated arrays or lock digests, claim new gameplay, or use this as a fallback for changed or unproved release fields.

For existing locked owner groups on the same primary release, append the reviewed fields to the policy and run `--modules --extend-machine-owners <prior-full-commit>` against the exact pinned archive (or batch manifest). This reproduces the exact previous tracked rules, released group proof and generated bytes before permitting the new groups, rejects overlapping physical IDs or changed registration/capability rules, and publishes only the selected module and receipt after all ports verify. An ordinary release update that changes an existing owner group stays in review. This is source ownership, not new machine logic or gameplay evidence.

Set `"registration": "deferred"` for loader-owned Forge or NeoForge suppliers. The
pass verifies the literal namespace on the correct block and block-entity
registries, follows the actual constructor through either direct allocation or
the released builder, and resolves the initializer's physical holders in order.
A local block-and-item helper qualifies only when it returns the original block
holder. Alex's Caves' Furnace and Crucible, Easy Villagers' eight utility and
trade stations, and Simple Storage Network's Root, Receiver and cables consume
these generated owners. This does not infer which sides are accessible or change the
device's runtime behavior.

Optional `capabilities` entries select an exact event entry, registration method, capability kinds, and (for a constructor listener) the mod entrypoint class. The generator checks the live NeoForge server mod-bus declaration and the exact item, fluid or energy provider bound to that previously proved block-entity field. It follows an unconditional static event forward or a same-class private helper with the original event and holder. Emitted `*_PORTS` groups are consumed by native machine wiring, while sided access, transfer amounts, refusals and settlement stay in the port. Client-only, conditional, computed and unknown registrations are not emitted.

Fabric callback owners can add `capabilities` and `item_ports` inside the
`fabric` rule. The main entrypoint must reach the named capability registrar
after physical registration. The pass follows `ItemStorage.SIDED` through a
typed provider and the getter for the same registered block-entity supplier;
it rejects detached holder getters and wrappers that replace the queried face.
Refined Storage's Interface consumes the emitted `INTERFACE_ITEM_PORTS` group.
For sparse inventories, bind the generated owner group once with
`ItemInput::register_sparse_output`: the bounded legacy view, candidates and
paged/limit view must all describe the same owners. This preserves the actual
provider's indices and leaves exact stack validation and settlement in the port.

Modern NeoForge `DeferredHolder`/`Supplier` capabilities use the same pass for
`ResourceHandler` items/fluids and `EnergyHandler` energy. Group selectors can
share one event and list explicit machine fields. A `listener` names the release's
mod entrypoint, and an optional short `via` chain must actually forward its
injected mod bus to the callback (or an annotated class registration).
The seven Easy Villagers automated stations, SSN Exchange/Collector and six
placed Backpack tiers consume those generated item bindings; private network
capabilities and the manual Trader aren't automation owners. The Backpack
port's explicit `native_block_suffix` maps validated release IDs to the
existing native `_block` registry names. The option does not rename the
release or infer any sided permission. When gameplay and the older settings
use different exact archives, pin the gameplay JAR in the family rule.
Adopt the new family from that archive without migrating existing
`module-lock.json` families or changing the primary settings release.

Fabric physical registration supports two source shapes: `fabric_direct`
follows main-entrypoint registry calls and exact block getters through an
allocated platform registry; `fabric_callback` follows the real block and
block-entity registry callbacks, the platform's Fabric builder, and the
stored block supplier. It does not guess a physical block from its type's
registration name or emit a client-only dispatcher. Lootr's six machine
factories enumerate eleven physical block variants. Refined Storage's
Interface and Storage Monitor bind their owning blocks through the callback;
computed color collections and provider-record redirects remain in review.
Sophisticated Storage's six native Tank registrations use the same exact
ordered array machinery with the older gameplay release pinned separately
from the settings archive.

The same pass accepts optional `shafts` for stationary blocks. It resolves the actual registered block allocation, its exact inherited vanilla orientation property, and both released `getRotationAxis` and `hasShaftTowards` methods. Front-only, back-only and two-ended shaft faces remain distinct. An optional `horizontal_axis` entry permits a Rust block to retain only an axis if both signs have identical results. For a Create add-on, pin the exact dependency and enumerate only the inherited property owners. Side effects, shadow properties, world-sensitive predicates and unrecognized factories stay manual. The pass does not generate speed, energy, stress or placement logic from a face mask.

When the original class also supplies a recognized placement method, `placement` selects its registrations and `direction_order` names the pinned Jar-in-Jar direction-order provider. The emitter follows the actual registered constructor (including boolean variants before the block properties), property owner, placement override and parent method. It distinguishes horizontal clocks from six-direction motors and composes the New Age motor’s inverted preferred-side override with the inherited placement rule. The exact Catnip provider must derive its arrays from vanilla enum order and horizontal data values. A custom pipe fallback or a different, shadowed, or ambiguous placement class stays manual. [Survival placement](../tests/scenarios/released-shaft-placement.txt) and its [stock Java controls](../tests/client/released-shaft-placement.txt) use two adjacent add-on machines, one outward shaft, opposed shafts, mixed axes and actual payment.

Use `--modules --adopt material` with a [material policy](../mods/createaddition/material-rules.json) to generate mining, blast, tool requirement, sound and map profiles from the release's literal Registrate block builders. A custom Java block must forward its properties intact; a donor must resolve to a vanilla block in the released namespace's own registration chain. This pass does not replace native collision, movement, models, loot tables or mining tags. `--verify-materials` can also compare the resulting live blocks, including explicit map colors. An addon can name one exact sibling jar, its SHA-256 and the individual parent classes it uses; no classpath search or download occurs. Create’s normal and sticky variants forward the same properties with separate literal constructor flags. One initial donor and the ordered property modifiers determine the profile, so New Age’s Lamp Post can keep the shared gold strength but override its sound. Missing or shadowed parent classes, changing constructors, unrecognized transforms and dynamic suppliers stay out.

For direct Catnip `ConfigBase.b` calls, a [Catnip settings policy](../mods/create-central-kitchen/settings-rules.json) binds the declared Java field to its literal config key. The generated boolean is named after the key, even if the backing field differs. The reader requires same-instance initialization, literal defaults, bounded comment arrays and one field write; computed defaults and alternate constructors are not imported. Central Kitchen uses these constants as the defaults for its existing recipe toggles, without changing the config file format.

A grouped Catnip startup scalar uses its exact runtime TOML path, including ordered
`group(depth, name)` transitions. The reader follows the named direct section's
constructor and the embedded provider's ordered push/pop behavior. Computed groups,
delegated owners, unproved depths and scalars after opaque nested registration stay in
review rather than falling back to a root key. Create 6.0.10 uses the released
`[kinetics.contraptions]` scope for move limits, pickup, auto-stow and packed carts.
A few older native flat settings are read only when the corresponding released nested
key is absent; they are not generated release paths.

For a mod that installs its native TOML on the first boot, set `"startup_template": true`
in its existing settings policy. The same verified paths/defaults generate the typed
Rust reader and the installed template, including quoted section names. An original
unused setting may be selected with `"template_only": true` without creating a gameplay
field or pretending the release reads it. Crafts & Additions 1.7.2 and New Age 1.2.0
use this instead of a second manual default file. Existing server settings are not
overwritten. A policy can omit copied paths when the source proves them; regeneration
still checks for path changes and existing locks protect the generated output.

Use an ordered `sections` list in `settings-rules.json` when a package needs independent upstream config classes in one generated Rust module. Each selection still checks its real declaring owner, field, key and default; conflicting output names are rejected. [Create's policy](../mods/create/settings-rules.json) combines the recipe flags with `CKinetics.disableStress`. The resulting server setting also controls the inherited stress readouts in Crafts & Additions and Create: New Age; their energy and efficiency readings remain independent.

For a 1.21.1 NeoForge wandering-trader handler, the survey can also verify an entire guarded series of literal sales. The [loader's listing constructor](https://github.com/neoforged/NeoForge/blob/1.21.1/src/main/java/net/neoforged/neoforge/common/BasicItemListing.java) takes max uses before XP. The reader checks a positive `BooleanValue` guard, the same event's generic or rare list, direct emerald-price listings and their unmodified item stacks. Computed offers, second prices, mixed lists, and helper factories remain under review. Result fields are JVM references, not resolved item IDs.

```powershell
$jar = "cache/port-jars/VeggiesDelight-1.21.1-1.9.3.jar"
$fixture = "tests/fixtures/port-import/veggies-settings"
python scripts/port_trades.py $jar --check-sales "$fixture/wandering-sales.json"
python scripts/port_batch.py $jar --port-dir $fixture --hooks --select "mechanic:Veggies Delight/Wandering trader pool and payment"
```

The [receipt](../tests/fixtures/port-import/veggies-settings/wandering-sales.json) pins both the archive and the handler. The plan's `hooks.merchant_trades` reports the positive config guard at each exact merchant subscriber. For the wandering trader it also records the proven source pool and eight listings. A villager guard does not prove the profession-specific offers. It shows the config path and default only if the generated settings match the release. The [review note](../tests/fixtures/port-import/veggies-settings/hook-checks.json) names the unchecked mechanic, not a passing scenario. A fixed listing proves neither that the Java method runs nor that the native trader samples or saves it correctly.

## Review settings behind private helpers

Setting reads can follow bounded static and same-class private helpers, not ordinary virtual dispatch, nestmates or callbacks. The reported shortest path shows a possible read, not that the handler executes. The [scaffold fixture](../tests/fixtures/port-import/quark-scaffold-settings/settings-rules.json) records the released endpoint limit and exact declaring field.

```powershell
$jar = "cache/port-jars/Quark-4.1-490.jar"
python scripts/port_settings.py $jar --port tests/fixtures/port-import/quark-scaffold-settings --check
python scripts/port_batch.py $jar --port-dir mods/quark --hooks --select "mechanic:Quark/Scaffolding replacement and returned item"
```

Quark's live `release_scaffold_settings.rs` reuses this same generated
constructor value, reproduced byte-for-byte from the pack's pinned
`Quark-4.1-489.jar`. This narrowly owned binding does not relock the
port's separate overall `module-lock.json` against a different release.

The extraction fixture is not itself a mod package. Live behavior is covered by the
[paid native exchange](../tests/scenarios/quark-scaffolding-exchange.txt) and
[zero-bounce](../tests/scenarios/quark-scaffolding-no-bounce.txt) scenarios.

## Review block landing overrides

Match the full JVM override, not the method name alone. A distance scale changes the safe-fall calculation; a damage scale is applied afterward. The reader retains a literal state property's actual key, an unchanged superclass branch, or an exact config field read where it can prove one. Rebound and arbitrary callbacks remain separate.

```powershell
$jar = "cache/port-jars/Quark-4.1-490.jar"
python scripts/port_landings.py $jar --check tests/fixtures/port-import/quark-landings.json
python scripts/port_batch.py $jar --port-dir mods/quark --hooks --select "*Block.fallOn*"
```

The `hooks.block_landings` plan reports source evidence, candidate SDK calls and local checks at exact sites. A superclass call does not prove the implementation of a dependency. A setting's declaring module does not prove block registration, and a linked scenario does not prove that it ran on this release.


For a concrete registered rebound block, the same reader can emit the Rust
profile actually used by the port:
```powershell
python scripts/port_landings.py cache/port-jars/alexscaves-2.0.2.jar --profile com/github/alexmodguy/alexscaves/server/block/SundropBlock --write mods/alexscaves/src/release_block_landings.rs
```
Use `--check` on the same output to compare regeneration. The reader follows
only a private helper owned by the selected class, validates both entity branches
and preserved horizontal motion, and retains literal Java float widening.
Release-pinned adoptions are Alex's Caves 2.0.2 Sundrop, Create 6.0.10 Seat and
the pack's Quark 4.1-489 Stool. This does not change Quark's separate overall
module lock. A generated fallback is not permission to remove callback gameplay
such as seating an eligible mob before the ordinary Seat rebound.

## Generate transfer recovery checks

Start with a local, reviewed action like [a Grid withdrawal](../tests/fixtures/refinedstorage-grid-external.toml) or [a full inventory spilling a stack](../tests/fixtures/storagenetwork-overflow.toml). Choose a component marker so an item of the same type cannot mask a substitution. Set up the world in `prepare`, rejoin and perform one transfer in `trigger`, then describe the live result in `success`. Use `before` and `after` to check both participants independently after a cold start. Only enable `drop` for a transfer that actually creates a journaled item entity.

```powershell
python scripts/port_recovery.py tests/fixtures/refinedstorage-grid-external.toml --out cache/grid-checks --write
Get-ChildItem cache/grid-checks/refinedstorage-grid-external-*.txt | ForEach-Object {
    scripts/scenario.ps1 -Scenario $_.FullName -NoCache -FailFast
}
python scripts/port_recovery.py tests/fixtures/storagenetwork-overflow.toml --out tests/scenarios
```

Each case starts from a saved setup. A normal run checks the live result. Three injected exits check the decision and retirement of the transfer, with three more for a ground drop. An exit must match the exact hook. Both recovery boots check the expected item count and identity. The generator controls the boot sequence and rejects edits to generated files on write. Without `--write`, a difference exits nonzero. Only use trusted local fixtures. Their steps run as server commands and bot input.

Use `[[cells]]` for [multi-block placement and removal](../tests/fixtures/sophisticated-backpacks-deploy.toml). Supply each position once with its before and after block selectors. Include unchanged neighbors when the operation must preserve them. Set load to wait for all affected chunks. Add explicit data checks for identity and contents. The generated cases check the live result and both recovery boots at every transfer boundary.

Add `[[player_items]]` to verify [player debits alongside placed cells](../tests/fixtures/sophisticated-backpacks-deploy-carried.toml). Use one entry per item ID, with total `before` and `after` counts. An optional saved `slot` requires that slot to contain the entire total or to be empty at zero. The generator joins and quits `tester` on each boot. Keep the action in `trigger` and any additional NBT checks in `before` and `after`. Set `reverse_trigger` for an inverse action such as pickup. This adds four cases that save the deployed state, trigger pickup and check the same counts, slots and cells in reverse.

For a [single-container transfer into an opaque carried tank](../tests/fixtures/sophisticated-backpacks-cauldron-pump.toml),
use `[fluid_cell]`. Start `tester` out of pump range with two empty containers
in distinct slots. Use `trigger` to bring the carrier into range and `open`
to show the gauge. The generator checks the donor before the player rejoins,
retries only a pre-commit failure, then clicks the gauge with each container.
The first payout must return to `payout_slot` and the second container must
stay on the cursor. A further restart must show the changed cell, exactly
one filled container and one empty container without another click.

For a [handheld container that keeps its item ID](../tests/fixtures/sophisticated-storage-cauldron.toml), pair `[[cells]]` with `[carried_result]`. Supply the item, its original `source` custom data, and the new `field` and `value` expected on one result. Use TOML tables, strings and integers, not raw commands inside the data. The fixture sets up a clear site and positions `tester` in `prepare`; the generator joins the player and gives the input in hotbar slot zero. Use the item once in `trigger`. The first cell centers the six-block drop check and selects the chunk to load. Load any other required chunks explicitly.

Select `hand` for replacement of a single item, `inventory` for splitting a stack of two into adjacent slots, or `overflow` for a full inventory and a single ground result. For an [offhand action](../tests/fixtures/sophisticated-storage-held-source.toml), set `offhand = true` and target that hand in `trigger`. The generator checks slot −106, uses hotbar slot zero for an inventory payout and fills all 36 ordinary slots for an overflow case. Each case checks the exact slot or drop, matching source data and item totals. The unsplit input and any remainder must lack the new field. Recovery checks compare both the cell and the items on two cold starts, including drop persistence boundaries for `overflow`.

Use `[portable]` for [upgrade-driven transfers between a carried menu and a block inventory](../tests/fixtures/sophisticated-backpacks-provider.toml). The fixture supplies the two upgrade IDs, action, saved block, test stack and menu layout. The generator gives the player the carrier and upgrade in the first two hotbar slots and opens the menu. The trusted `prepare` steps install the upgrade. Each direction starts from its own save. The generator presses the action from an empty hand and checks the carrier slot, marked block contents, loose items, nearby drops and menu count on recovery. This adapter expects a menu with the 36 player slots at the end and a block with a writable `Items` list.

For a menu with an initially empty saved stack list, use the [cable rack fixture](../tests/fixtures/storagenetwork-upgrade-rack.toml).
Set `menu.slot` to the first destination of a shift-click, `hotbar` to the first
hotbar index and `path` to the block entity's list. The generator exercises
insert and take independently. It checks the marked stack and both owners
after each restart. Supply `prepare` when the block needs a neighbor or state.

If the selected inventory belongs to a physical upgrade, add
`[menu.installed]` as in the [Jukebox fixture](../tests/fixtures/sophisticated-storage-jukebox-disc.toml).
The parent `menu.path` must name a top-level list in an otherwise empty test
block. The generator installs one separately marked holder. Name its physical
byte `slot`, the inner inventory `path` relative to its
`minecraft:custom_data`, and the inner `saved_slot`. These are independent of
the visible screen index. The two `[slot, item]` pairs identify the parent
control (`open`) and a distinct submenu readiness icon (`ready`). Only the
subsequent shift-click transfers an item. The checks require the same marked
holder, one marked content stack on exactly one side and no loose drops
within four blocks. Generate both directions into scratch for ordinary restart
and all three transfer cuts:

```sh
python scripts/port_recovery.py tests/fixtures/sophisticated-storage-jukebox-disc.toml --out cache/jukebox-checks --write
```

For a workstation that shift-crafts into an empty saved stack list, start from
the [Crafting Upgrade fixture](../tests/fixtures/sophisticated-storage-crafting-overflow.toml).
Supply placement and input steps in `prepare` and a read-only route back to the
menu in `open`. In `[result]`, list the input and preview slots before and after
the click as `[slot, item, count]`. Set `product` to the total stored output and
`overflow` to the dropped stack. The generator fills the player's inventory,
checks the saved list, grid and single nearby item, then repeats the checks
after two restarts. Use an isolated site and an output list with just one stack.

For machines that return their block and one or more stored stacks when destroyed,
use the [Smithing Press fixture](../tests/fixtures/cmr-smithing-break.toml).
Give each one-slot list in `[break_inventory].contents` its NBT path and a
distinct integer `Marker` in `minecraft:custom_data`. Leave the area clear of
players and loose items. The generator destroys the block, tests all six
transfer and publication crash points, and checks each stack and the total
number of item entities after two cold starts. Use this only when the normal
block loot is exactly one known item.

For a transfer that pays one stack to a player or drops it, use the
[Feeding fixture](../tests/fixtures/sophisticated-storage-feeding-return.toml).
Leave `tester` logged in with an empty inventory after setup. Keep the source
loaded and idle until `trigger` runs. Supply independent `before` and `after`
checks for the source and any other effects. In `[delivery]`, give the item,
count and position within six blocks of the expected drop. The generator runs
the same action with space and with a full inventory, checks for duplicate
items in both places and repeats the observations after two restarts.

For a transfer that also consumes one item in hand, set `delivery.held` to
the stackable input ID as in the [Fluid Hatch fixture](../tests/fixtures/create-fluid-hatch.toml).
The generator starts with two inputs in slot zero and fills the other 35 slots
for overflow. It checks the hand and total input count on both recovery boots.
Select `modes = ["hand", "merge", "inventory", "overflow"]` to cover all four
destinations as in the [Blaze fuel fixture](../tests/fixtures/cei-blaze-fuel.toml).
`hand` uses one input and checks that the product replaces it in slot zero.
`merge` checks an existing matching stack in slot eight even when earlier
slots are free. For a non-stackable input, select just `["hand"]`.

Set `delivery.offhand = true` with a held input to target the offhand instead.
The [Snowman Cooler fixture](../tests/fixtures/cmr-cooler-capture.toml) checks
the clicked slot (-106), fills all 36 main slots for overflow, and pairs the
inventory and ground counts with the captured mob's UUID. A surviving nearby
mob confirms that an unloaded area cannot satisfy the disappearance check.

For an exchange that reads a block without consuming it, use
`delivery.unchanged_block` with a namespaced block ID and `delivery.held`,
as in the [spawner fixture](../tests/fixtures/cmr-cooler-spawner.toml).
Omit `before` and `after`: the generator checks that block at `delivery.pos`
and measures the debit and the product independently. Hand, inventory and
merge cases check ordinary saves across two restarts. Only overflow exercises
the three transfer and three drop crash boundaries. Use this option only
when the host journals the debit with ground publication. Block identity
alone does not prove unchanged NBT; add a focused check for relevant fields.

For a normally unstackable container, use `delivery.held_limit = 2` as in the
[Powder Snow fixture](../tests/fixtures/cmr-cooler-powder.toml). The single
hand replacement still uses the vanilla item. The other modes set
`minecraft:max_stack_size` on a pair of inputs and check that the remaining
one keeps that component. Use `marker` with `slot` in `[[player_items]]` to
verify a signed `minecraft:custom_data.Marker` on every nonempty image, as in
the [Frozen Cake fixture](../tests/fixtures/cmr-cooler-cake.toml).

For a block interaction that must preserve the clicked hand, use
`[[block_use_guard]]` as in the [Cooler goggles fixture](../tests/fixtures/cmr-cooler-goggles-use.toml).
Give each click a separate loaded cell, main-hand slot, exact marked item or
empty slot, and the same field names before and after. Use a boolean for a byte
tag, an integer for an integer tag, or `"absent"` for a missing field. The
generated scenario waits for the server to acknowledge a second packet on
the same client connection before checking the hand, state and each field
separately. This is a gameplay check, not a transfer or crash boundary.

```sh
python scripts/port_recovery.py tests/fixtures/create-fluid-hatch.toml --out cache/hatch-checks --write
```

For an automatic machine, start with the [schematic printer fixture](../tests/fixtures/cei-printer-schematic.toml).
Leave the blocks force-loaded and finish setup with the next operation armed
while ticks are frozen. Supply resources for exactly one operation. The
`[machine]` table describes saved stacks by position, NBT path, ID, and either
`count` or fluid `amount`. Set `consume` on each input that leaves a remainder.
If the remainder moves within the same block, set `remainder_path` on the input
and leave that destination empty at setup. The [belt printer](../tests/fixtures/cei-printer-belt.toml)
advances the copy into the first position and keeps the unused blank in the second.
List unchanged templates in `catalysts` and products and byproducts in `outputs`.
A product may replace a consumed input or one whose remainder moved. Use `components` for an SNBT
predicate, `guard` for common block assertions and `drop` for a single expected
ground stack in a clear area. Recovery checks the saved decision before
allowing a retry, then checks the completed recipe again after restart.

For in-place recipes with no transfer journal, use the
[checkpoint fixture](../tests/fixtures/sophisticated-storage-cooking-provider.toml).
Set `machine.exact_slots = true`, use byte slots throughout, and name nested
component paths with quoted resource IDs. Under `[machine.checkpoint]`, give
two `ticks` budgets and an `intermediate` inventory distinct from the initial
and final stacks. Omit unchanged catalysts from that list. Optional `config`
maps one JSON path under `tests/fixtures` to its server config path;
`settled_guard` checks final state such as zero remaining burn. The generator
checks the partial inventory, flushes, kills the process, checks the same
inventory before ticking, then verifies completion and one ordinary restart.
This proves saved work resumes. It does not test failure during commit.

For a recipe that consumes one fluid and transforms a separate world block,
use [the fluid recipe fixture](../tests/fixtures/cmr-block-spout-fluid.toml).
`machine.fluid_recipe` names the owner block, the NBT path to an
`{id,amount}` fluid, the root integer clock, capacity, fluid, cost and
input/output blocks. Give each station a distinct `pos` and `target` and
its initial `amount`. Optional `fluid` and `block` overrides exercise wrong
inputs. The generator derives the exact remaining amount or checks the
fluid entry is absent when fully consumed. At least one station must run.

Set a station's `block` to a full state selector to check properties
before the checkpoint and after restart. The recipe still matches the
block ID, not the property list. A productive station can specify its
exact `result` selector; its ID must equal the recipe's `output`.
This lets one fixture verify copied properties, destination defaults and
unchanged controls without embedding state-specific commands in the generator.

Use `machine.checkpoint.ticks` for the partial and completion budgets;
`intermediate` and `idle` are the expected clock values. Both sides of
the forced restart check the same partial state, including unchanged
controls. The final restart verifies the debit and target did not repeat.
The fixture owns local setup commands; do not put release input in them.

To exercise a local recipe pack, set `machine.checkpoint.datapack` to a
single directory name under `tests/fixtures`. The generator stages the
pack and enables it before setup. For one guaranteed item stack per
successful work cell, add `drop = {item = "...", count = 2, marker = 2688}`
to `machine.fluid_recipe` as in [this fixture](../tests/fixtures/cmr-block-spout-results.toml).
Set a distinct integer `Marker` in the byproduct's `minecraft:custom_data`.
Separate targets by more than six blocks and contain the dropped stacks
inside their three-block observation radii. The generator checks one
matching stack per successful target, the total number of marked stacks
and no other loose stacks in the work area, both before and after reload.
Naturally dropped items in distant chunks or deep caves are not outputs.

For a non-consumed catalyst and a carrier holding one result stack, use
`machine.catalyst` as in the [fan fixture](../tests/fixtures/cmr-fan-predicates.toml).
Specify the `carrier` block, its `held` stack and `buffer` list paths, and
a local `datapack` name. Supply one to nine stations with distinct carrier
`pos` and catalyst `site`, expected `block` state, `input` and `count`.
Choose either `retain = true` or a distinct `output` and `per_input` count.
Finish with a working control so refusal is observed after processing.
The fixture prepares the powered stations and leaves the player empty.

Use `marker` and optional `detail` for integer `Marker` and `Detail` in
custom data, and `repair` for a separate repair cost. Label same-item
payouts with distinct input markers (retained) or `result_marker` values
(converted). The Survival bot checks one debit at a time, confirms the
catalyst and carrier after a saved crash, then collects every payout.
A final restart checks the player totals, empty buffers and local drops.
These are saved-state checks, not an injected mid-transaction failure.

For transfers that preserve stack identity, use `[[machine.transfers]]` as in the
[filtered Hopper fixture](../tests/fixtures/sophisticated-storage-hopper-tag-merge.toml).
Describe each source once and give its destination in `to` with `pos`, `path`,
and optional `existing` balance. The generator subtracts `consume` (the full
source by default), adds the same quantity to the destination and checks the
same ID and components on both sides. For sparse item lists use `path = "Items"`
and a byte `slot` on each affected endpoint or catalyst, not a list index.
If the fixture owns the entire inventory, declare unchanged stacks in
`catalysts` and set `exact_slots = true` in `[machine]`. Each snapshot also
rejects surplus list entries, even a duplicate in an unlisted slot. This
counts occupied slots, not the highest slot number. Use `guard` for unrelated
block invariants. Run the normal case and all three injected exits.

For a placed inventory that accepts items from above and exports below, use a
`[hopper]` table. The generator checks a marked item entering the carrier and
merging into an existing stack on exit. It starts the first recovery boot frozen,
checks the decision before any retry, drains the inventory and checks the exact
stack again after a second restart. This also works when the contents live in a
separate archive. Use an item that stacks to at least three and a clear site with
room above, below and to the east. The default placement uses `setblock`.
[Backpacks](../tests/fixtures/sophisticated-backpacks-hopper.toml) supplies a
Survival placement in `prepare` because a real carrier needs a saved identity.

```toml
name = "sophisticated-storage-hopper-probe"
mods = ["sophisticated-storage"]
[hopper]
pos = [1025, 101, 1026]
block = "sophisticatedstorage:copper_barrel"
item = "minecraft:emerald"
marker = 2091
```

For a machine with two distinct one-slot banks, add `[hopper.sides]` as in
[the Smithing Press fixture](../tests/fixtures/cmr-smithing-automation.toml).
Set `vertical` and `horizontal` to the dotted NBT item-list paths and
`slot_type` to `"int"` or `"byte"`. The hopper pair now checks both banks
directly. A west-side dropper and a hopper minecart on a rail below exercise
the other two routes. The same item with two different component markers
makes swapped banks visible. Leave two blocks clear to the west, and use
an item both banks accept. Each route checks the saved decision while
frozen, exactly one delivered item after resuming, and another restart.

```toml
[hopper.sides]
vertical = "Template.Items"
horizontal = "Addition.Items"
slot_type = "int"
```

For an integer resource stored in block entities, list the two to eight
`[[balances]]` in the local fixture. Each entry needs a three-integer `pos`,
an NBT `path`, `before` and `after`. Set `type = "long"` for an NBT long.
The generator rejects duplicate locations, out-of-range amounts, a zero move
and unequal debit and credit totals. It checks exact fields on both sides of
the trigger and on both recovery boots. Use a separate fixture for each
resource. Only use a list selector such as `BlockList[]` if exactly one
element has the requested field.

Use [the stationary transfer](../tests/fixtures/create-new-age-stationary-transfer.toml)
for a manually triggered operation. For [automatic machines](../tests/fixtures/create-new-age-mounted-transfer.toml)
set `resume = true` and use `load` to bring the area into range after ticking
is frozen. Avoid persistent force-loaded chunks for this case. The first
recovery observes the decision before the machine can retry. Resuming must
then reach the final balance, which must survive a second restart.

## Generate and test a batch of native projects

```sh
python scripts/port_suite.py cache/releases/
python scripts/port_suite.py cache/releases.json --verify --bin-dir target/pack --port-number 25580
python scripts/port_suite.py cache/addon.jar --verify --dependency target/mods/create.mmc --asset-jar cache/create.jar
```

Pass one or more JARs, ZIPs, flat directories or [pack manifests](#find-shared-work-across-a-pack). Use a manifest when the loader ID or data namespace is ambiguous. A port path supplies a name and a place for the planner to look. The suite writes a fresh project under `cache/port-trials/suite-*`, never into that port. Its `generated-` prefix keeps trial builds separate from shipping libraries. Keep different releases or dependency sets in separate projects.

Generation uses the SDK checkout and JDK 25+ for supported class files. Verification needs PowerShell, Cargo and matching `pack-dev` and `moddedmc-bot` binaries. Each release gets its own workspace, package and clean worlds. Supply only trusted native dependencies. They load as code and apply to every input in that invocation. Original Java archives supply local resource data. They never run. Client assets stay local and may still be required at runtime.

1. Read `summary.json`. A generated project has source only. A **verified subset** has a checked native package under `verified/`. Review means no testable project. Failed means generation or a check failed. The batch continues and writes a nonzero exit code on failures or when verification produced no artifacts.
2. Open the last attempt's `evidence.json` for source and dependency hashes, exact registrations, resource decisions, matcher results, alternative inputs and sampled player actions. Check `identical_in_dependencies` before counting new recipes. Review Java files, nested archives, conditions and other data separately. One verified subset may cover a very small part of a mod.
3. Use `work.json` for the shared gaps affecting the most ports. When present, pass `plan.json` to `port_batch.py --plan` for the remaining release work or `retry.json` to `port_suite.py` with the same flags to repeat failed projects. Inspect a failing scenario log before changing any check.

The suite compares normalized data bytes with the packaged resources. A disposable probe checks each generated item's registration and effective defaults on the server. See `item_checks` in the evidence for each field. A missing item or mismatched field blocks verification. The gameplay run leaves the probes out.

Other probes check item and block tag membership and fixed-output recipes. They vary one ingredient at a time using explicit alternatives and local tag members, including optional ones. For a nested tag supplied by another package or the engine, the matcher selects one registered example. Smithing and stonecutting prove the output for the tested inputs. Another recipe can supply the same result.

For generated shaped and shapeless crafting recipes, the importer lowers an ingredient array containing tags to one private item tag. The native array reader can drop tag objects inside lists even when it accepts a standalone tag. The generated union keeps literal items and references the original tags, so a missing alternative does not disable other choices and a later tag contribution does not require repacking. `recipe_unions` records the recipe-to-tag paths. The matcher still tests the original alternatives, and the tag probe confirms which branches are present. This does not rewrite an existing packaged recipe or translate custom ingredient predicates.

The frozen Veggies Delight 1.9.3 recipes for stuffed zucchini boat, vegetable wrap and vegetarian patty use four such ingredient groups. A two-recipe Windows trial with the same input archive passed after lowering and failed without it. The locked Veggies Delight release with the matched Farmer's Delight 1.3.4 provider passed all 22 matcher queries for those three recipes. A Survival bot crafted one of each correct output. This is not whole-release acceptance: the broader scenario still failed its cauliflower-floret composter check.

An optional choice counts as absent only when the independent tag probe confirms its absence on the same server. A wrong result for an installed choice still fails. The summary separates `optional_variants_absent` from whole recipes waiting on missing integrations (`missing_integrations`). For the latter, the earlier attempt's `unavailable` map lists the recipe and empty ingredient groups. Look up those groups in `tags` for candidate items. Rerun with the changed pack to check the integration. Excluded recipes stay out of verified packages. Offline tag edits and standalone ingredient checks remain strict.

A runtime that distinguishes ordered ingredient alternatives must not use the
sorted tag-membership list as sequence evidence. The shared processing ingredient
adapter can expand the active, generation-matched item tag files in pack order,
including nested references, replacement and removals. The result still has to
agree with native item membership. Create uses that evidence to separate Press
compression from Mixer crafting; ordinary matching and source-recipe ownership
stay native. A compiled vanilla multi-item tag without source order, an ambiguous
layout, and an unresolved selector do not produce an ordered proof.

A separate gameplay run loads the generated package and its dependencies without probes. It checks supported inventory stacks and foods, places blocks, checks drops and reloads, runs supported machine and campfire cases and samples other workstation recipes. The tool can exclude a specific rejected recipe, disputed tag or missing randomized machine output and try a fresh project up to twice. Earlier attempts retain the failure. A failed setup or player check blocks the artifact. Review all exclusions, custom behavior, asset rights and client presentation before adopting generated code.

If a food uses effects from a native dependency, pass the matching Java release with `--dependency-jar` to either suite. This also supplies its local assets. For example, use `--dependency target/mods/farmersdelight.mmc --dependency-jar cache/FarmersDelight.jar`. Only a declared Java ID matching the trusted package can supply an effect. `--asset-jar` and `--asset-library` remain asset sources only.

The same trusted pair can supply a drink profile. The reader matches a direct forward to a reviewed consumable parent, the complete food-use guard, and literal drink animation/duration overrides. It keeps food values and effects, and distinguishes the crafting bottle from the bottle returned after drinking. Additional overrides, shadowed classes, and changed provider parents stay in review. Supplying an asset JAR alone does not approve a profile.

For an already-native drink with its own paid finish handler, `port_factories.py JAR --port mods/PORT --drink-timing` generates the reviewed use clock and animation from `drink_timing-rules.json`. It takes only exact modern or legacy literal getters, with a reviewed direct parent when the concrete class inherits them. The generator rejects an override, computed duration, or ambiguous class and leaves all admission, effects, remainders, and item registration to the runtime. The generated constants control Hot Chocolate (40 ticks), Builder's Tea (42), and the filled Railways Pitcher (42), including its native use timeout. Adopt with `port_batch.py JAR --port-dir mods/PORT --modules --adopt drink_timing --write` after reviewing the emitted bytes. An explicitly pinned gameplay archive can supply this family without rewriting another factory's provenance.

The verified 1.21.1 named food builder defaults omitted nutrition and saturation modifier to zero. The reader preserves effects and always-edible behavior for these recipes, while still requiring explicit values for chains with older SRG operations. Unknown setters and conversion hooks remain in review.

The reader recognizes a final NeoForge mob effect registry with literal IDs, direct constructor references and final holder fields. It resolves the exact owner, name and descriptor. A copy of the owner in the consumer prevents linking. Inspect `effect_providers` in the evidence and project lock for the factory and provider release hash. Updating the project stops if a saved field changes its binding. The native dependency implements the effect. The generated eating checks verify its presence for guaranteed effects lasting at least 100 ticks. Review the actual effect logic, short effects and random outcomes separately.

By default, for each release with more than 16 matcher recipes the bot samples two per recipe type at the workstation. Pass `--all-stations` to either `port_suite.py` or `port_pack.py` to exercise every supported path. Large crafting batches with Polymorph can take several minutes. The matcher still tries alternative ingredients separately.

Read each release's `active_data` and `unselected` for the number of active JSON resources and how many were left out. Check `station_recipes` against `matcher_only` to see which selected recipes have a player or machine case. Only a successful verification proves those cases ran. The release's `evidence.json` lists the omitted resources under `unselected` and the reasons for missing workstation checks under `sample_review`. The latter also appear in `work.json`. An inactive condition, unsupported Java behavior, non-JSON files, matching recipes from another provider and unverified client appearance need separate review.

## Verify several generated ports together

```sh
python scripts/port_pack.py cache/releases.json
python scripts/port_pack.py cache/releases.json --verify --bin-dir target/pack --port-number 25580
python scripts/port_pack.py cache/addons/ --dependency target/mods/create.mmc --asset-jar cache/create.jar --verify
python scripts/port_pack.py cache/alexscaves-2.0.2.jar --creatures mods/alexscaves --verify --all-stations --local-server
```

Use a joint trial for up to 32 releases that belong in the same pack. Give unrelated releases or alternate versions their own [isolated trials](#generate-and-test-a-batch-of-native-projects). The same input formats and native dependency trust rules apply. Supply the same trusted dependencies on later runs. Generated items, block items and spawn eggs can satisfy another generated port's direct ingredient references. When a release produces no native package, the tool recomputes loader conditions without it. Duplicate Java IDs and conflicting registry IDs stop the trial.

Budget shared finite resources across the intended pack, not per isolated port: stock block and display carriers, state IDs, item-model slots and packet sizes. The required safety policy ([#3571](https://github.com/devmogged/moddedMC-rust/issues/3571)) is that every fallback is bounded and reported explicitly, never creates a fallback object per placed block, and never depends on mod load order. This is a target, not a current guarantee: the [host allocator](../engine/moddedmc-host/src/content.rs) can still warn and fall back to placed-block display entities on stock carrier overflow, and its separate display aliases can exhaust. The existing [full native boot guard](../scripts/perf-suite.ps1) rejects both warnings and unexpected server diagnostics; it is not an exact static all-pack demand budget or proof that allocation is independent of load order. Keep the actual combined registration inputs and their receipts, and treat unresolved exhaustion as a blocker even if each port passed alone.

Both batch tools accept repeated `--creatures` arguments. Pass a reviewed
`entity-rules.json` file, or pass its directory to include the reviewed
`goal-rules.json`, `goal-adapters.json`, `sound-rules.json` and `egg-rules.json` there too.
The generated crate retains verified navigator bindings for its selected
species. A goal set that calls a port's own Rust implementation stays in the
review list as a unit, so a standalone trial cannot install half a selector.
A separate egg policy selects only the listed species, looks up each
constructor by its holder and preserves the egg's carrier and rarity.
An inline egg and a separate binding for the same mob conflict.
Rules bind to the registered
species and factory in the supplied releases. A directory named in a manifest
does not authorize importing any code or policies. The live trial uses a dispenser
for each reviewed egg. For other species it calls the registered factory with
`summon`. Both paths check the species, carrier, attribute bases and declared fire immunity.
Read `creature_goals` and `creature_sounds` in the evidence as registrations.
Behavior and playback still need their own checks. The report separates
handwritten callbacks, unavailable temptation items and custom audio.
A generated project pins the carrier, factory and any selected egg in its
release lock to catch incompatible updates.

Each package keeps its own data. For additive tags the probe checks the union, preserving the strongest required membership. If a member fails, the importer checks the original declarations, sets aside the affected tag files and runs the remaining pack again. A missing optional entry in a different package can stay. An unattributed failure stops the run.

Before boot, `tag_preflight` groups missing definitions by provider path. It checks required nested tags and recipe slots where every alternative is an absent tag. The provider list comes from the selected packages, supplied native dependencies and the engine's built-in datapack. Without that datapack, Minecraft and conventional tags stay with the live probe. Each row lists affected files and any rejected declarations, including the first missing item. A warning changes no selection. Empty, conditional and partly registered tags still need the live checks. Compare the flagged paths to the actual discrepancies in `tag_comparison`.

If two releases supply the same recipe or advancement path, both versions go to review. The importer also sets aside recipes with competing inputs for the same campfire or Create machine. A missing ingredient, wrong output or disputed default can exclude a recipe and trigger a new trial. The earlier attempt keeps the failing checks. A failed player scenario stops publication.

Read the printed `cache/port-trials/joint-*` directory.

- `summary.json` counts contributions and joint checks. `work.json` and `plan.json` identify the remaining work. Each release has an `evidence.json` in the final attempt.
- `attempts.json` lists every trial in order, including the first failure, grouped reasons, package hashes and paths excluded on retry. Follow each directory to its original checks and release evidence. A passing reduced set can still leave work in earlier attempts.
- `checks.json` records the pack-wide query results and unresolved alternatives. One server loads the disposable probes. The player run uses just the generated mods and supplied dependencies. The combined scenario checks selected inventory, placement, persistence, advancements and sampled workstations.
- A successful verification writes the generated packages to `verified/mods/`. Keep these together with the dependencies identified by digest in `verified/pack.json`. Supply the original local assets separately. The checks cover a subset. Review exclusions, custom Java behavior, dependencies, client presentation and redistribution rights before sharing anything.

### Try the verified set locally

```sh
python scripts/port_pack.py cache/releases.json --verify --catalog --local-server --bin-dir target/pack
python scripts/port_server.py cache/port-trials/joint-EXAMPLE/server
python scripts/port_server.py cache/port-trials/joint-EXAMPLE/server --replay --port-number 25580
python scripts/port_server.py cache/port-trials/joint-EXAMPLE/server --client target/pack/moddedmc-harness --port-number 25582
python scripts/port_server.py cache/port-trials/joint-EXAMPLE/server --run
```

Use the printed directory in place of `joint-EXAMPLE`. Add trusted dependencies and their local assets using the same flags as the joint trial. The tool checks the exact native package list against the final player log. It copies the tested server, bot, generated packages, dependencies and gameplay script. Original archives stay in a separate `assets/` directory in their original lookup order. They supply local resource data. No probe packages or test worlds go into the server.

The default command checks file hashes. `--replay` repeats the player scenario in a fresh world without rebuilding, running the query probes or touching the local play world. `--run` starts the server in its own folder, initially on `127.0.0.1:25565`. It keeps the normal authentication defaults and saves there on subsequent runs. The checks cover the recorded inputs, excluding editable server settings and world data.

### Check generated content in Creative

Use `--catalog` with either suite to list the generated blocks, items and spawn eggs in the companion's Server Mods tab. The catalog is an inspection aid. It can include items hidden by the original mod, and does not reproduce custom tabs, vanilla variants or configuration choices. Omit the flag for a normal generation pass. It cannot change an installed mod. With `--projects`, the catalog is a generated file subject to the usual conflict checks.

For packs without a native dependency catalog, `--verify --catalog` follows model parents and texture references before the build. Point `--asset-library` at a local release manifest or flat directory of archives. The importer adds referenced providers to the local asset list only. If several archives claim a needed namespace, choose one with `--asset-jar`. The original code stays out of the server. The local server records the chosen files by hash and in lookup order.

After the bot checks, the importer checks item definitions, block models and placeholder references in the server's final resource pack. It writes `client-creative.txt` using that pack's model allocations. The fixture checks the complete ordered list of item model IDs and samples one placed block per shape and rendering path. It covers baked models, multipart walls and overflow displays when present. Native dependencies with their own catalogs can contain custom stacks and conditional entries. Such packs require a separate client fixture.

Generating the fixture does not run a client. Follow the [client harness prerequisites](CLIENT-HARNESS.md), then use the `--client` command above with the local harness executable (include `.exe` on Windows). The staged scenario is checked by hash before the isolated client runs. Inspect the printed `result.json` and screenshot. Only a passing client run confirms these assertions. It still leaves custom animations, sounds, other states and visual fidelity for separate checks.

Keep the folder private. It includes original archives and native code for the current platform. Only run or replay a trusted build you made yourself. Hashes detect changes relative to `verified.json` and do not establish who made it. Rebuild for other platforms. Use a new trial for updates and keep backups of worlds you want to retain.
- Use `--projects cache/my-ports` to compare the generated source with a persistent workspace. Add `--write` to update it after verification. Each project gets the joint scenario. This tests generated source only. Run trusted extensions separately. Review removed ports before using the workspace with saved worlds.

If the pack includes Polymorph, pass its trusted `polymorph.mmc` as another `--dependency` to either suite. A crafting result offered under its own ID alongside another default now counts as a selectable match. The generated player samples request recipes by ID through the actual menu and take the result. A sampled transfer failure still blocks verification. This does not resolve duplicate IDs or other machine conflicts.

## Stage and check native display models

Use the exact local release for the port. Without `--out` the reader only reports counts and source hashes. The example writes a new private ZIP under `cache/` for a local client run.

```powershell
python scripts/port_art.py cache/port-jars/Quark-4.1-490.jar --port mods/quark --out cache/quark-parts.zip
scripts/pack-mod.ps1 -Crate quark -AssetPack cache/quark-parts.zip -OutDir cache/quark-local
python scripts/port_art.py --port mods/quark --served path/to/server/cache/moddedmc/resource-pack-HASH.zip
```

To build ports with their original art in one step, run
`python scripts/pack_original_art.py [crate ...]`. It reads the releases from
`cache/port-jars`. Run it only with the rights holders' permission.

For a native package that has already passed its build, the same script can
publish a **new local immutable static-visual copy** without relinking Rust.
Supply a reviewed JSON plan in an ignored directory and its SHA-256 to exactly
one of `--visual-seed-plan PLAN --plan-sha256 SHA` or
`--visual-stage-plan PLAN --plan-sha256 SHA`. The common fields are
`package` (existing .mmc pin), `output` (new absolute .mmc path),
`sources` (approved original .jar pins) and `vanilla` (zero or one
existing client .jar pin, names only). Every pin is `{"path":"/absolute/file","sha256":"..."}`.

Seed mode accepts explicit archive-member `seeds` for static blockstates,
models, textures and simple item definitions whose only model is
`minecraft:model` with a direct model identifier. It follows their selected
references; custom item renderers, tints and conditional models require separate
review. Stage mode instead
requires the actual `port_art.py` output as `stage` (.zip pin), its unchanged
JSON stdout as `receipt` (.json pin), the exact clean producer `port` path,
its full Git `revision`, the same `models` list and `screens` boolean.
It reproduces that typed stage, including reviewed GUI composition, and
checks every member against the actual original inputs before copying.
Neither mode changes an existing package, selects audio, or proves gameplay.
Use the fresh result's whole hash for the next packaged-only cohort; keep
the plans, original archives and resulting packages private.

Build the native library before packaging. Run the [isolated client](CLIENT-HARNESS.md) with that package and any required dependencies before the last command. Supply the exact ZIP from the run. For [the totem check](../tests/client/quark-totem-curios.txt), include Curios. Keep both staged art and the resulting packages local. Always review asset permissions separately.

The reader starts from local model JSON, display parts and explicit item definitions. It follows selectors, conditionals, range dispatch, composites, parents, named textures and animation metadata. Add `--model namespace:path` for a registration supplied by code. Local files win. Pass additional release JARs as positional arguments for missing assets. A missing file, conflicting providers, a parent cycle or an unsupported loader stops staging before writing the ZIP. For `minecraft:display_context`, the reader also rejects repeated or invalid contexts and missing fallbacks before the host can substitute the default icon.

For a shipped display part, declare composite and selector leaves only in the
actual item-model tree. The host gathers their models and textures for the
served pack, including inactive cases and fallbacks. Do not add duplicate
display keys solely to get a nested model into the pack. Selector values,
tints, and custom renderer payloads are not asset paths.

`--served` checks the display and item definitions against the final pack and follows their models and textures using that pack alone. A substituted model or placeholder texture fails even if the client logs no render error. Unused local models are excluded from this check. Exercise custom meshes, sound, poses and motion separately.

Full-port audits also follow `moddedmc/fluid_sprites.json` to each virtual fluid's texture and animation metadata. Served audits look for the host's `block/moddedmc/fluid/` atlas alias when the source texture lives outside `block/`.

For an `obj` display part, the source audit checks the release OBJ's face indices, declared materials and textures. The served audit instead checks the generated companion mesh and its textures, not the presence of the original OBJ in the ZIP. Run a graphical fixture to verify transforms, lighting and animation.

To share that OBJ with an inventory item, name the display part after the item path and register a vanilla fallback at `namespace:block/moddedmc/mesh_item/<item>`. The companion uses that opt-in model and the already served display mesh together; stock clients or a missing optional release mesh keep the fallback. A local `moddedmc/item_meshes.json` records the part, fallback and exact release item-model reference. The audit checks the authored transforms, resolves any local MTL diffuse map through the release model's inherited texture aliases, and checks both served roots without staging the upstream OBJ-loader JSON or MTL.

### Reuse an existing block's directional sprite

Use the authored geometry as the fallback. When the original release selects
materials at runtime, give its replaceable regions distinct atlas sprites
instead of generating one model for every material combination. An item's
`minecraft:custom_data` may carry `moddedmc:item_sprite_substitutions`, a
compound of at most eight keys mapping source sprite identifiers to registered
block identifiers. For example, `{"minecraft:block/andesite":"minecraft:obsidian"}`
retextures matching quads without changing their geometry or UV region.

The companion uses the destination's default block state and the matching
direction's baked sprite (its particle sprite is the fallback). An absent
material key or registry target leaves the authored geometry. The Storage
barrel uses a distinct fallback sprite for each of its seven regions and keeps
its existing pre-baked palette unchanged. Recipe and interaction eligibility
remain the mod's responsibility; the client substitution neither admits nor
pays raw materials. Validate the assembled display with the existing
`assert_item_displays` command's `sprites` argument rather than assuming the
requested material ID was drawn. Layered overlays and world-position tinting
require their own release mapping.

### Discover models from installed packages

Build the current pack server and bot. Supply a directory of **trusted native packages** and the matching local release JARs. Only the native packages execute. A manifest is an array of `{"port":"mods/demo","jar":"cache/demo.jar"}` entries. Use a separate run for each version.

```powershell
python scripts/port_batch.py cache/port-jars/Quark-4.1-490.jar --port-dir mods/quark --verify-art target/mods --select "quark:*_stool" --select "quark:*_chest"
python scripts/port_batch.py cache/releases.json --verify-art target/mods --with-package curios --port-number 25587 --client-jar cache/client-26.3.jar
```

With `--select`, the batch checks the selected registrations and their
dependencies. It skips unrelated loose models and display parts. Omit
`--select` for the whole port, including those additional assets.

Supply `--client-jar` to either `port_batch.py --verify-art` or `port_art.py` when checking
a Minecraft update. The importer indexes the target client's files and records its version and
SHA-256. It checks stock model paths, parent references and sprite paths without copying client
assets. For example, `items/white_banner.json` cannot satisfy a request for
`models/item/white_banner.json`. The host's virtual compass model requires all 32 actual frames.
Without a client JAR the checker trusts stock references. A present file still needs a render check.

The first boot records block and item models before substitution. The importer follows native item overrides, multipart branches, pane masks, wall arms and single and double chest materials. It appends only missing art to disposable copies. Registrations must stay the same across boots. Every boot disables fallback to local JARs. The result directory under `cache/port-trials/` contains the private ZIP additions, packages, reports, hashes and the actual served packs. Use `after/mods` with the isolated client. Never publish these artifacts without checking permissions.

### Check animated displays

`--verify-art` also reads the selected native package's `moddedmc/rigs` descriptors.
For items and per-state block displays it checks the main and preview geometries, the exact
default clip and every declared texture. A matching legacy `geo/` or `animations/` file can
supply a missing GeckoLib 5 model or animation in the disposable copy. Descriptors come from
the trusted port. The importer never invents a clip, a model binding or a transition.

Look under `rigs.clients` in the trial report. Run the listed `client-rigs-*.txt` scenes with
the matching `after/mods`, packaged assets only and `MODDEDMC_TESTKIT_RIGS=1`. Each check
requires the companion to extract a real animated frame. Each capture shows up to four
default poses in the listed order. Inspect the captures for alignment and textures, then
exercise the real interaction and animation changes in a gameplay scenario.

On an update, add `--art-baseline cache/port-trials/art-PREVIOUS/results.json` to
`--verify-art`. Include at least the previous selection. The trial fails when a formerly
verified ID is absent or unverified, a model becomes stock only, or any previously
verified rig disappears. Check `baseline.regressions` for the affected package, ID and
state models. A new registration cannot offset an unrelated loss. Review intentional
removals before using the new report as a baseline. The first run cannot identify an
omitted descriptor without a previous report.

### Check dynamic signs

Select sign registrations with `--verify-art` and, for example, `--select "quark:*_sign"`.
The importer discovers sign and hanging sign block entities, then places up to 512 selected
blocks in a fresh supported grid before and after staging. The host records only the ID,
position, sprite, editor and brightness. Every placed block must report the same appearance
both times. The trial checks the PNG dimensions for each sprite and editor, including
[legacy sign sheets](COMPANION.md) declared in `legacy_signs`.

Run the emitted `client-signs-*.txt` with the matching `after/mods` and packaged assets only.
They use one item per namespace and editor type, type a label and check the saved text.
Inspect the editor and world captures for centred posts, complete boards and visible chains.
The server check alone cannot prove how a renderer samples those pixels.

`results.json` separates unsupported source dependencies, files resolved but undelivered, and IDs lost since the first boot. Any unresolved ID, loss or capture error fails the run. `vanilla_only` counts IDs verified solely against stock model references. It does not establish that the original mod used stock art. Use a client scenario to check the visible result.

For a separate client run, set `MODDEDMC_HARNESS_MODEL_REPORT=1` and `MODDEDMC_PACKAGED_ASSETS_ONLY=1` in the isolated process. Pass its `cache/moddedmc/native-models.json` through `--registered` to `port_art.py`, along with `--select` and the exact `--package`. Add `--available` to isolate incomplete dependency trees. In `--served` mode the report must match the ZIP's SHA-256. The native package supplies expected definitions only. Missing delivered textures always fail.

## Generate menu dimensions and stage GUI art

Use [layout rules](../mods/storagenetwork/layouts-rules.json) to bind an ordered size enum, a group of fixed-size screens, or both. The class-file reader follows bounded enum lookups and integer switches. A fixed screen must forward literal dimensions or use the vanilla three-argument `AbstractContainerScreen` constructor without overriding its 176×166 dimensions. Optional `watch` entries name classes whose slot positioning or layout math still needs review. The generator owns only `src/release_layouts.rs`. An update that changes a bound size, reorders the enum or changes a watched class stops for review. Check the actual menu actions and coordinates before adopting a replacement.
The same layout pass can bind a released motor or pump scroll control (`scroll_boards`; see [Crafts & Additions](../mods/createaddition/layouts-rules.json)). It follows the actual field from construction through bounds, default, wrench policy and installation in the behaviour list. Native boards use the generated signed/unsigned row, clipboard key and editor range. The owner still decides which face and hit are valid, resolves its live configured or tier limit, and commits machine state; opening a board never pays FE. Custom selectors, supplier arithmetic and changed callbacks are not inferred from class names.

Use `value_box_targets` to bind a named installed scroll and its actual Java transform. The generated Rust checks the released active face and radial/facing offsets against the real local hit. The generator follows both literal sided transforms and a capture-free centered side predicate, preserving return polarity, and reads the hit radius from one exact pinned Create sibling library. The same pass drives Create and New Age motor/extension controls and Additions motor/pump controls; live state, wrench requirements, setting application and clipboard admission stay with each owner. Non-centered vectors, unknown helper methods and changed inherited hit semantics stay in review.

The common board keeps the generated owner-configured integer range separate from a fixed editor board and its clipboard value. Range endpoints and individual wheel steps stay exact through signed-int bounds. The client compresses oversized bands to the available pixels and jumps directly to distinct milestone marks; server menu paging and clipboard writes stay bounded by the actual destination.

For a fixed inventory handler, bind its class and reviewed superclass in
`handlers` as in [the cable rack](../mods/storagenetwork/layouts-rules.json).
The generator emits `_SLOTS` and `_LIMIT` constants for a direct
`super(int)` capacity and literal `getSlotLimit(int)` result. It refuses
overloaded constructors, overridden slot counts and dynamic limits.
Review the handler's item restrictions separately.

For an inventory allocated into a field, add a named entry under
`constructor_widths` with `"field": ["internal/Owner", "fieldName"]` and
`"kind": "item_handler"`, `"fixed_empty_list"` (Forge's empty ItemStack), or
`"forwarded_container"` with the exact nested `delegate`. The layout reader
extracts the literal allocated on this instance; a delegated size must reach
the vanilla SimpleContainer constructor unchanged. It refuses multiple or
conditional constructors, reassignment, computed sizes and nonempty fillers.
The resulting Rust constants can size the actual storage and the slots offered
to automation. Slot roles, menu geometry and save migration remain separate.

A proved `device_slots` layout may also opt into `native_screen_slots`, mapping its
existing name to `fixed_storage`, `fixed_caller_role`, or `paged_storage`.
These emit typed `native_screen::Slot` adapters from the existing compiled
geometry, not a new screen resource, menu permission or inventory size. Toolbox
uses only its eight visible compartment fronts; the other 24 physical stacks
are untouched. The Nuclear Furnace supplies its existing input/result role
callback. Small Ships keeps the six player origins, row bounds and all partial
holds from one through 54 slots; invalid counts still refuse a layout. The
caller owns its screen ID, state, textures, active page, access and settlement.
The ordinary archive path still proves the actual backings, visible slots and
player coordinates. With exact protected prior evidence and no original
archive, `--render-locked-native-screen-slots` takes the existing guarded
port-only manifest and prior commit, permits only the new mode selection,
rechecks the canonical prior device declaration, appends the native adapters,
and preserves all prior raw sibling evidence. Preview, write and no-change
receipts remain retained-only, including the optional exact byte patch; actual
three-owner native slot/role/partial-page equality and eventual ordinary pinned
archive regeneration remain independent. No new screen behavior or art is
qualified by generation alone.

For a fixed inventory, add a `menus` entry keyed by the native screen ID.
Give the internal `menu` and `screen` class names, the number of native
chest `rows` and the native `slots` in release order. Run `--emit-menus`
to get the background, texture dimensions, container slots and player
inventory offsets. Merge those fields into `assets/<namespace>/moddedmc/screens.json`
alongside the title, labels and controls. The importer never rewrites this file.
Both `--check` and the module verifier compare its geometry to the JAR.

The reader follows bounded integer loops and slots with unchanged constructor
arguments. It requires a contiguous container inventory followed by all 36
player slots. It refuses dynamic coordinates, overlaps, altered forwarding,
nonstandard player ordering and ambiguous screens. On release updates,
changes to the menu, its nested classes, the screen or the background also
require review. Slot permissions, item movement and tooltips need independent
checks. See the [Cradle](../tests/client/storagenetwork-cradle.txt) and
[Receiver](../tests/client/storagenetwork-receiver.txt) examples.

Some screens draw sample grids outside the menu's real inventory. For these,
name the sample widget class in `ghost` and the shared player-slot helper's
owner in `inventory`. The reader evaluates the bounded sample loop with two
window origins, checks index order and item counts, and verifies the draw
loop and all 36 player slots. Use `widget` and a `buttons` map from field name
to native control index for fixed, translated buttons. The emitted rectangles
come from the screen and button constructors. Changes to those classes,
the sample widget or inventory helper require review.

The [filter panels](../tests/client/storagenetwork-filter-screens.txt) also
use reviewed `fixed` triples of native index, x and y for the auxiliary
upgrade slots and single operation sample. Those coordinates, the number
field, icon choices and control actions still need source review. Include
their helpers in `watch`. Exercise a real carried stack and verify its
components and count after editing a sample.

To regenerate control icons, set `sprites.owner` to the internal enum class name,
`u` and `v` to its integer getters and `atlas` to the namespaced PNG path.
List every enum name in ordinal order under `variants`. In `regions`, give only
the controls you reviewed and their `[width, height]` in pixels.
The importer checks each rectangle against the release PNG header and emits
`ICON_ATLAS` and `ICON_<name>` constants for the dimensions and `[u, v, width, height]`.
An atlas change needs review even when its dimensions stay the same. The Rust
file contains coordinates only. Stage and test the local art separately.

```powershell
$jar = 'cache/port-jars/storagenetwork-26.1.2-1.13.2.jar'
python scripts/port_layouts.py $jar --port mods/storagenetwork --emit-menus
python scripts/port_layouts.py $jar --port mods/storagenetwork --check
python scripts/port_batch.py $jar --port-dir mods/storagenetwork --modules
python scripts/port_art.py $jar --port mods/storagenetwork --screens --out cache/ssn-gui.zip
scripts/pack-mod.ps1 -Crate storagenetwork -AssetPack cache/ssn-gui.zip -OutDir cache/ssn-local
python scripts/port_art.py --port mods/storagenetwork --screens --served path/to/server/cache/moddedmc/resource-pack-HASH.zip
```

A layout can also bind saved machine banks. The `saved_banks` names point to fields already
proved by constructor widths; the reader accepts an unchanged read/write pair on the same
field and literal key. For Create's Millstone and the CAA Rolling Mill this selects the
Forge-family `ItemStackHandler` compound; New Age uses the `SimpleContainer` list; the
older Caves Furnace uses `ContainerHelper`'s byte-indexed items. The shared native codec
retains exact saved stacks, numbered slots, and existing ordered-bank holes. Recipes,
world snapshots and payment remain with each machine.

The optional `fixed_saved_banks` list selects existing saved-bank names, using the
same proved physical constructor widths that the policy already links to each bank.
The emitted typed bank binds both facts: its reader and writer accept exactly the
release-derived array capacity, instead of independently choosing a width or accepting
an arbitrary inventory slice. It delegates to the existing wire codec without a
new runtime admission or storage operation. The Caves Furnace retains its old
missing/malformed indexed-list default, Create's Millstone retains handler rows
and size, and New Age's fuel acceptor retains its ordered holes and malformed refusal.
Unbound existing callers keep their original dynamic adapters.

For already protected layout evidence, `--render-locked-saved-banks` uses the same
explicit port-only manifest and full protected prior revision guard as other retained
bindings. It admits only a new fixed-bank selection, verifies the exact previous
bank and width declarations and unchanged raw sibling receipts, then appends native
type bindings without extracting archives or changing prior generated bytes.
The retained receipt is not fresh archive verification. The ordinary future verified
archive regeneration must emit exactly the same result, and each real native bank's
complete read/write semantics must be checked independently.

For a new binding use `port_layouts.py --write` to create the file, review its callers and use `--modules --adopt layouts --write` on the same release. Keep the behavior, input routing and storage logic handwritten. [Catalogue panels](MOD-ABI.md#searchable-catalogue-panels-moddedmccatalogue_panel-v1) can display a grid larger than the physical menu. [Test its last rows and restart](../tests/client/storagenetwork-catalogue.txt).

`--screens` includes the backgrounds and atlases in `moddedmc/screens.json` and GUI textures listed in `moddedmc/local_client_assets.json`. For a tiled background, [screen-art.json](../mods/storagenetwork/screen-art.json) can declare a new target, canvas size and ordered layers. Each layer copies a rectangle from its source's top left to `at`, optionally repeating it vertically for `rows`. Only composition needs Pillow. The source sprites remain local unless separately selected. The served check verifies that the declared PNG files reached the client pack. Check rendering and interaction separately, including the fallback with no local ZIP.

`device_slots` in `layouts-rules.json` extracts physical device and player slot coordinates from the reviewed Java menu constructor or setup method. The Rust port retains authority over clicks, costs, filtering and saved stacks. A real Slot subclass must forward its backing and coordinates to the vanilla or Forge constructor, even when it also carries permission flags. Off-screen compartments stay in the backing inventory; only their visual fronts are emitted. For the Fabric 1.20.1 paged constructor the reader exercises every supported row count and page index, requiring the same visible grid and a distinct physical bank offset on every page. An unresolved coordinate, changed backing, malformed page or overlapping player slot refuses generation. See the floor Toolbox, Nuclear Furnace and Small Ships hold callers; this does not generate live gauges or infer authorization from screen geometry.

For native Hopper and Dropper integration, `machine_ports` follows a NeoForge
block-entity item capability from its registry entry through the actual provider
and constructor to its backing inventory. A recipe-filtered `CombinedInvWrapper`
may admit only its input bank and allow extraction only from its output bank;
a single tagged `InvWrapper` may expose the same physical slots in both directions.
The generated MachineOutput retains original logical indices, even when slot zero is not
extractable. Its shared reader quotes the selected saved stack without spending it; on
an exact unit match it proposes a debit for the owning port to settle. A provider that reads direction, an extra wrapper override, a changed
predicate, or ambiguous backing is not an all-face contract. Generation supplies
neither recipes nor transaction authority; each mod uses its live data and stock.

## Generate block models from release states

Inspect the release for a block or a family first. The command reports the exact
state keys shared by the selected blocks and the reason for each refusal.

```powershell
$jar = 'cache/port-jars/refinedstorage-fabric-3.2.1.jar'
python scripts/port_state_models.py $jar --select 'refinedstorage:*controller' --select 'refinedstorage:*network_transmitter'
python scripts/port_state_models.py $jar --port mods/refinedstorage --check
python scripts/port_batch.py $jar --port-dir mods/refinedstorage --modules
python scripts/port_batch.py $jar --port-dir mods/refinedstorage --verify-art target/mods --select 'refinedstorage:*controller'
```

For portable interfaces, `port_state_models.py <jar> --parts --port mods/<port> --check`
reproduces the reviewed display bindings. A collar policy verifies the released
timer window, stationary extension expression, paired linear moving chases,
and middle/top translation before emitting Rust presentation parameters. Create
uses its generated table for item and fluid ports. Crafts & Additions declares
its own table through the optional mounted-energy suffix. Steam 'n' Rails'
published 1.7.3 Forge fuel port substitutes its own released parts in Create's
renderer, so its independently pinned model binding inherits Create's motion
instead of claiming a separate curve. None of these bindings grants access to cargo.

For a new binding, compare the suggested `rules` with the states the port
registers. Put the reviewed entries in the port's `models-rules.json`.
Each key is a block ID with at most one `*` in its path. Its value lists all
selectors for one property, or `[""]` for a fixed model. A release may specify
direct variants or mutually exclusive multipart conditions. The ordinary
selector list does not flatten overlapping layers or guess a multi-axis domain.

For a direct variant with rotated geometry, use `{"posed_axes":{"facing":["down","up","north","south","west","east"]}}`
rather than hardcoding six transforms in Rust. Multiple reviewed axes are supported: Refined Storage combines
`active` with twelve `direction` values. Every Cartesian combination must have exactly one release model.
The existing pass validates the release model and texture dependencies, emits only model references and X/Y
quarter turns, and shares one transform table across identically shaped palettes. Missing/double states,
weighted choices, UV locking and non-cardinal rotation remain unsupported. An explicit `exclude` list can
remove unrelated IDs matched by a wildcard; every excluded ID must exist. The block still owns placement,
network power, payment and selecting the canonical state. Original artwork stays local.

For existing complete posed rules, an opt-in `native_pose_rows` object names
native registration arrays. Each group lists its existing `patterns`, the exact
complete selector `order`, and the native `face` axis (`facing` or `direction`).
An optional `flag` names the existing complete false/true axis. Generated rows
carry the native face index, optional Boolean and prior canonical selector;
the release pose lookup, shapes and legacy selectors remain separate. This
replaces repeated property construction without inferring native-only axes,
rotations, placement, registration fallback or transitions.

When only protected prior model evidence is available, the explicit
`--render-locked-native-pose-rows <port-only-manifest> --prior-commit <full-protected-commit>`
mode appends those rows from the exact prior generated pose tables. All prior
selectors and resource bytes, sibling receipts and the old Rust output prefix
remain exact. Preview, write and no-change verification report
`fresh_archive_verified:false`; this is retained native binding evidence, not
a new archive extraction or an art admission. Ordinary fresh archive
generation must produce the same output when the verified original is
available. Check the actual native registration order and pose equality.

Run `--port mods/NAME --write` to create `src/release_models.rs`. This step
also traces model parents and textures in the release alone. These selector
rules reference rather than copy release art. Call `release_models::model(id, properties)` when registering states.
Use `{"states":[...],"domain":"numeric"}` to generate a `VALUES` list of
released `u8` values and a checked property lookup, as with Create Crafts &
Additions cake bites and New Age street-light levels. Use `"domain":"enum"`
for a named property such as New Age Blaze heat or Refined Storage status.
List enum states in the reviewed native order: the generated `ALL` list and
variants keep that order. Neither form infers thresholds, progression, extra
native axes or unverified Java enum values. Unrecognized states stay unbound.
Handle missing matches explicitly. A property used only by the native port can
be omitted from the lookup when it has no bearing on the release model.
For example, a New Age street light uses its light level in both wiring modes.
The port still owns the interaction, state transitions, physical shape and drops.

For actual multipart assemblies, set
`"multipart":{"axes":{"facing":["north","south"],"lit":["false","true"]},"local":"minecraft:block/stone"}`
with the complete, reviewed domain and a vanilla fallback. This importer checks exact
conditions, cardinal rotations and inherited assets in the pinned source. It emits
Rust registration and optional fallback metadata, never release elements or textures.
Weighted choices, unsigned or signed noncardinal angles, UV locking, custom loaders
and empty selections are not guessed. A port may supply `"native":{"mode":["passive"]}`
for explicit compatibility-only properties. With local art present, those states
keep their registered old model and orientation instead of matching a partial set of
unrelated source layers. A valid source with no matching layer also keeps the
registered model. The art check lists reviewed native extension states as unbound.
A broken installed archive is not the same as an absent one.

When original artwork is absent, the stock resource pack instead uses a registered
per-state fallback. Optional `"missing_models":["block/connector/large/passive"]`
provides a vanilla replacement for exact source model IDs only when their release
is absent. A renderer with access to the local release can assemble the real layers
as it builds that installation's resource pack. Create encased pipes, New Age heat
pipes and Crafts & Additions connectors use this opt-in. The package does not contain
these assemblies' original model geometry. Keep Create's
[separate asset license](https://github.com/Creators-of-Create/Create/blob/mc1.21.1-6.0.10/LICENSE.md)
and [BUJA's other asset holds](BUJA.md) distinct from the ports' code license notices.
A host can send its generated resource pack to players: keeping the source JAR or
cache out of Git does not grant redistribution rights. Use withheld files only
for isolated, private validation. Keep them off shared hosts unless you have
the relevant permission; `MODDEDMC_PACKAGED_ASSETS_ONLY=1` disables local JAR reads.
Existing unrelated models are outside this conversion. Adopt the Rust and optional
fallback metadata using `--modules --adopt models --write`. Block shapes, energy,
fluid behavior and interactions still belong to the native port.

For portable blocks with a saved integer amount, first check the release's
item property and its helpers. If the property divides the amount by capacity,
use `--item-range KEY CAPACITY_INDEX EMPTY`. Supply the Java binary name of
each reviewed class. The importer matches each item branch to a block state
and records the class hashes for future updates.

```powershell
python scripts/port_state_models.py $jar --select 'refinedstorage:*controller' --item-range stored 0 1 --range-class com.refinedmods.refinedstorage.common.controller.ControllerEnergyLevelItemModelProperty --range-class com.refinedmods.refinedstorage.common.controller.ControllerBlockItem --range-class com.refinedmods.refinedstorage.common.controller.CreativeControllerBlockItem --range-class com.refinedmods.refinedstorage.common.support.energy.ItemBlockEnergyStorage --range-class com.refinedmods.refinedstorage.api.network.impl.energy.EnergyStorageImpl
```

Review the suggested [rules](../mods/refinedstorage/models-rules.json).
`states` starts with the fallback, followed by one state per increasing threshold.
The block item supplies its capacity as a custom model data float at the selected
index. The companion uses `EMPTY` for a missing or zero amount. Refined Storage
previews empty controllers at full charge. The [client check](../tests/client/refinedstorage/controller-inventory.txt)
uses a nondefault capacity and compares the textures on the inventory model's faces.

Run the same `--port` command to create the native item definitions alongside
the Rust module. After review, adopt the generated files with `--modules --adopt models --write`.
The updater tracks each definition separately. Threshold changes can regenerate
automatically. A changed property class, reordered branch or local edit stops the update.

The normal two-release refresh checks the original files, reviewed rules and
selected block IDs before replacing a binding. A new or retired wildcard match
needs review. Run the relevant client scenes with `--release-art` to check what
players see. The source scan alone cannot prove which state the server selects.

For a port with reviewed model rules, `--verify-art` checks each selected
release selector against the states registered by the running package. Both
boots must register the same states. A missing selector, unknown value or
wrong body fails even when the overall set of models is correct. Multiple
native states can match one selector. For example, two wiring modes may
share a light level. The report lists native states without that property
under `models.unbound_states` so an agent can review old save formats
separately. These states don't count as matches. Use one source JAR per
reviewed port and rebuild the host if it only emits version 1 reports.

## Switch recipes when optional mods change

The suite reads Fabric `all_mods_loaded`, Forge and NeoForge `mod_loaded`, their negations and nested Forge and NeoForge `and` and `or` groups. A release may carry two equivalent Fabric and Forge-family forms. Unknown flags, contradictory definitions, malformed trees and loader dependencies need review. Every clause must be understood even when one clause already decides the result.

For `port_suite.py`, Minecraft and the release's declared mod IDs are present. Other IDs match the exact package names supplied by `--dependency`. Check for renamed dependencies before relying on the result. The suite records decisions in `evidence.json`, skips inactive resources and generates native startup checks for the selected conditional recipes. A change of dependency set can disable those recipes. Rerun for the new set to generate and verify the other branch. Use `--basin-bucket 81000` or `--basin-bucket 1000` only for a group of releases with those confirmed units for separate Create fluid inputs and inline Fabric fluids.

For an existing port that ships all alternatives, keep the conditions in the local JSON and generate a separate module. Confirm that the Java IDs in these conditions match native package IDs. The module filters only the port's own resources during registration and leaves world overrides alone.

```sh
python scripts/port_filters.py cache/addon.jar --port mods/addon --write
python scripts/port_filters.py cache/addon.jar --port mods/addon --check
python scripts/port_batch.py cache/addon.json --verify-filters target/mods --with-package create --loaded-mods minecraft,addon,create
```

Declare `mod release_conditions;` and call its `start()` and `register(registry)` from the corresponding mod callbacks. The generator checks the staged predicates against the release and reports unstaged resources. Updating an existing file needs `--against` and a matching previous module. Compare with `--plan` for drift. The suite's saved projects use their own release lock instead.

For Fabric addons using Dragons Plus features, inspect the declaring constructor and the other packages' metadata together. [Feature rules](../mods/create-dragons-plus/feature-rules.json) bind a literal default and exact field to an enabling native package or a [native config](../mods/create-enchantment-industry/feature-rules.json) with an `enabled()` function. The pack plan checks the overrides against the JARs in its manifest. A changed default, missing provider or conflicting override requires review. Aliases are evidence only. Unrecognized conditions still stop the import.

```sh
python scripts/port_features.py cache/cdp.jar --peer create-enchantment-industry cache/cei.jar
python scripts/port_features.py cache/cdp.jar --peer create-enchantment-industry cache/cei.jar --check mods/create-dragons-plus --feature create_dragons_plus:item/blaze_upgrade_smithing_template --mod create --mod create-enchantment-industry --scenario cache/template.txt
python scripts/port_features.py cache/cei.jar --check mods/create-enchantment-industry --feature create_enchantment_industry:processing/classic_blaze_enchanter --mod create --mod create-dragons-plus --enable-with ../fixtures/cei-classic-enchanter/classic.json create-enchantment-industry/classic.json --scenario tests/scenarios/cei-classic-trial.txt
```

Generate the negative case at a fresh path by omitting the enabling `--mod` or the `--enable-with` fixture. Keep the peer JAR for the metadata check. Positive cases craft at the workbench and smithing table. Negative cases require the guarded recipe IDs to be absent on the live server.

To stage a conditional recipe and its switch together, repeat `--include` with exact
canonical paths under `data/`. Allow a reviewed non-vanilla serializer explicitly.
For example, the Fabric 2.5.4 Enchantment Industry integration uses these commands.

```sh
python scripts/port_filters.py cache/cei.jar --port mods/create-enchantment-industry --include create_enchantment_industry/recipe/cutting/farmersdelight/experience_cake_slice.json --recipe-type farmersdelight:cutting --write
python scripts/port_jar.py cache/cei.jar --port mods/create-enchantment-industry --select create_enchantment_industry/recipe/cutting/farmersdelight/experience_cake_slice.json --mod create --loaded-mods minecraft,create,create_enchantment_industry,farmersdelight --ingredient c:tools/knives=farmersdelight:iron_knife --board cache/slice.txt
```

Use the same selection with `--check` to compare both files. Pass the prior JAR
with `--against` to refresh unchanged generated files. Edits to either output
block the write. Omitting `--include` checks only the predicates and generated Rust.
The normal data importer still refuses to install a conditional recipe on its own.
For a scenario, `--loaded-mods` evaluates known predicates in memory and records
the decision in `--json`. Give the Java IDs separately from the native packages
passed to `--mod`. Unknown predicates and inactive recipes cannot produce a case.

Run the final command with each trusted native package set and its corresponding explicit Java ID list. It compares the server's active resource paths with the release conditions. A missing file in a package is a review item. Use unique paths for the checks, since world overrides and other packs can supply the same path. Also test the recipes themselves at their workstations.

## Replay generated checks on a shipping port

```sh
python scripts/port_suite.py cache/addons.json --verify-installed target/mods --dependency target/mods/create.mmc --asset-jar cache/create.jar --basin-bucket 81000
```

Use a trusted local manifest with an explicit `port` for every archive. The directory name in each entry selects the corresponding `.mmc` from the trusted package directory. List the exact dependencies for this run. For example, the command above checks Fabric add-ons with 81,000 units per bucket against an existing native Create build. The suite also uses required members of the staged packages' tags for missing workstation inputs.

The suite stages a copy of the installed package, checks its ID and records its hash. It builds only disposable probes. It checks the package itself contains the expected recipe paths and checks which paths are visible on the running server before replaying the generated player and machine actions. The final gameplay run omits the probes. A discrepancy fails the package without trimming the selection and retrying. Unrecognized declarations, serializers, inactive branches and unsampled choices still need review. A passing subset does not prove parity for the whole mod.

## Import recipe unlocks

```sh
python scripts/port_unlock_batch.py cache/releases.json --json
python scripts/port_unlock_batch.py cache/releases.json --write --scenario cache/unlocks.txt
python scripts/port_unlock_batch.py cache/releases.json --check
```

Use a manifest of local crates and trusted releases. The planner pairs inventory-triggered advancements with existing, unconditional recipes. It converts legacy item tags and groups checks by example stack. Include a dependency's tags and test package with `--with-package create`. Inspect local edits and skipped cases in the JSON. `--write` only applies supported additions and clean conversions. `--check` detects pending changes and local edits. For upstream updates use `port_jar.py --against` with the specific paths.

Build the changed packages and run the emitted scenario through `scripts/scenario.ps1`. It checks a fresh player starts without the advancements, spawns real item drops and checks completion. A reward list stays together in release order. Every recipe must be present and unconditional. The normal suite checks the packaged list on installed ports.

For each required group the test picks one inventory criterion it can exercise. It collects all the stacks for those criteria before clearing the inventory. With no explicit requirements every criterion is required. The evidence records the ordered `recipes` and the concrete `items` for each case. Other branches and the client's recipe book display need separate checks. Minecraft namespace overrides, conditions, slot counts, custom triggers and unverified parents stay in review.

## Import ordinary inventory progression

For release-defined player milestones, add `--inventory-progression` to the existing
`port_jar.py` data import. Select the advancement and every missing parent, for example:

```sh
python scripts/port_jar.py GAMEPLAY.jar --port mods/refinedstorage --inventory-progression --select refinedstorage/advancement/root.json --select refinedstorage/advancement/autocrafting.json --check
```

`--write` stages reviewed additions. Item literals, live tags, per-stack count bounds, distinct
simultaneous predicates and the original AND/OR criterion groups survive translation. An existing
custom-trigger parent may be referenced, but cannot be invented by this pass. Rewards, unknown
conditions, missing/cyclic parents, component-sensitive icons and vanilla overrides stay held.
This uses Minecraft's native inventory event; no Rust callback should award these a second time.
The procedure does not bundle original client art or translations.

## Import custom advancements and machine statistics

For a single argument-free event or an inclusive custom-stat threshold, bind the advancement ID, trigger and optional stat in [trigger-rules.json](../mods/create-enchantment-industry/trigger-rules.json). A string means the advancement and event have the same ID. For a gated criterion, pin the feature too and bind it to a native config in `feature-rules.json`.

```sh
python scripts/port_triggers.py cache/release.jar --port mods/demo --write
python scripts/port_batch.py cache/release.jar --port-dir mods/demo --modules --adopt trigger --write
python scripts/port_batch.py cache/update.jar --port-dir mods/demo --plan
python scripts/port_batch.py cache/update.jar --port-dir mods/demo --modules --against cache/release.jar
```

Review the first output before adoption. The lock covers the Rust registrations, rules and advancement resources. The importer translates legacy icons and supplies English fallbacks. It refuses extra criteria, rewards, changed triggers, invalid bounds, unknown parents and unreviewed gates. Rerun the last command with `--write` to apply a clean update. The standalone generator accepts `--check` or an exact `--against` baseline for an unlocked port.

Call `release_triggers::register` during registration. The stat ID doubles as its local trigger ID. The port still decides when to call `fire_criterion_trigger` or increment and fire a stat. [Blaze progression](../mods/create-enchantment-industry/src/blaze_progress.rs) credits the placer after the machine commits. Test the boundary [before completion and after restart](../tests/scenarios/cei-blaze-owner.txt) and distinguish [failed work](../tests/scenarios/cei-machine-lightning-failure.txt) from success.

## Keep a verified project across releases

```sh
python scripts/port_suite.py cache/first.jar --verify --projects cache/my-ports --write
python scripts/port_suite.py cache/update.json --verify --projects cache/my-ports
python scripts/port_suite.py cache/update.json --verify --projects cache/my-ports --write --trust-projects
```

Start with an empty directory. The suite creates a Cargo workspace there and puts each project under `crates/generated-<name>/`. To explicitly enroll a new crate in this checkout after checking the license, use `--projects .` from the checkout root. That targets `mods/generated-<name>/`. The tool refuses to take over projects that lack its release record. Keep the same package name across updates. For example, the second command accepts this manifest.

```json
[{"port":"mods/example","jar":"cache/second.jar","against":"cache/first.jar"}]
```

The suite first tests the generated subset on clean worlds. Without `--write` it reports project drift with exit code 1. With `--write` it checks every affected file before replacing files individually and writing `release-lock.json` last. Commit that record with the crate. It identifies the upstream release, trusted dependencies, saved IDs, block shapes and generator-owned content. A different release requires the recorded archive as `against`. Removed IDs or files, a changed block shape, an edited generated file or a new file colliding with local code all stop that project. Review saved world migrations separately.

Put custom behavior in new Rust modules and wire it from `src/lib.rs`. Edits to that file and `Cargo.toml` survive while their generated templates stay the same. When new wiring would conflict, integrate it explicitly. Keep custom scenarios in `tests/extension.txt`. The suite owns `tests/release.txt`.

Only use `--trust-projects` on a trusted workspace. It builds and runs the saved code, including build scripts and native extensions. It rechecks the packaged release data, matchers and gameplay, then runs `tests/extension.txt` if present. A passing result with `project.tested` returns the saved project's package. A failed extension test leaves source changes available for repair and withholds that artifact. Without this flag the tested artifact contains only generated code. A dry run with pending changes skips the saved build.

## Update registry data maps

A port that reads ordered registry maps can opt in through [data-map-rules.json](../mods/create-enchantment-industry/data-map-rules.json). Each key is an exact path below `data/`. Values describe a scalar or a nested object of optional fields. Scalar types are `nonnegative_int`, `positive_int`, `nonnegative_float` and `positive_float`. Only declare fields that the native handler reads.

```sh
python scripts/port_jar.py cache/new.jar --port mods/create-enchantment-industry --reviewed-maps --check
python scripts/port_jar.py cache/new.jar --port mods/create-enchantment-industry --reviewed-maps --against cache/old.jar --write
```

List alternative schemas in an array. Use `$required` for mandatory record fields, `bool` for flags and `single_item` for a plain `{id, Count: 1}` return stack. Wrapping a schema in `{"$fabric_conditions": ...}` also accepts `fabric:all_mods_loaded` entries with `replace: false` and a validated `value`. The native port evaluates the preserved conditions at load time. Unsupported conditions and malformed inactive values still block the write.

The importer preserves the order of direct IDs and tags, plus `replace` and `remove`. New fields, malformed keys and local edits require review. Use the full batch plan to find new maps outside the reviewed list. Run the port's scenario to verify the effective stack, reload and in-flight operations. For NeoForge furnace fuels and composting, use the dedicated item map compiler.

## Compare release data

```sh
python scripts/port_jar.py cache/new.jar --port mods/demo
python scripts/port_jar.py cache/new.jar --against cache/old.jar --port mods/demo --json
python scripts/port_jar.py cache/new.jar --against cache/old.jar --methods --json
python scripts/port_jar.py cache/new.jar --port mods/demo --select "demo/recipe/*" --check
python scripts/port_jar.py cache/new.jar --port mods/demo --select "demo/recipe/*" --craft cache/demo.txt
python scripts/port_jar.py cache/new.jar --port mods/demo --select "demo/recipe/*" --craft cache/variants.txt --ingredient-tags cache/neoforge.jar --json
python scripts/port_jar.py cache/port-jars/storagenetwork-26.1.2-1.13.2.jar --port mods/storagenetwork --select "storagenetwork/recipe/*.json" --craft-at sophisticated-backpacks --craft cache/bag-crafts.txt --partial --json
python scripts/port_jar.py cache/new.jar --port mods/demo --select "demo/recipe/*" --stonecut cache/cuts.txt --partial --json
python scripts/port_jar.py cache/new.jar --port mods/demo --select "demo/recipe/*" --smith cache/smithing.txt --partial --json
python scripts/port_jar.py cache/new.jar --port mods/demo --select "demo/recipe/*" --cook cache/cooking.txt --partial --json
```

- `--json` lists every changed entry, including classes, mixin configs and nested JARs. Compare source hashes and review those changes before updating a pin. Changes to a dependency, a base game or a loader can affect unchanged code. A data match says nothing about Java behavior.
- Use `--methods` with a JDK that understands the release (25 or newer) to narrow the code review. The `methods` object is keyed by changed class path. Review whole classes marked `added`, `removed` or `review`. For compared classes, inspect the listed JVM signatures and any `metadata` change to fields, annotations, inheritance or other class declarations. A `normalized` class matched after rebuilding each method with its own constant pool and omitting line numbers, debug tables and stack maps. The raw file delta stays in `changes`. Runtime behavior still needs checking, especially reflection, mixins, generated code and dependency changes. This option has no effect on data write or check decisions.
- `--select` matches below `data/` using singular directory names. Repeat it to include more paths. With `--against`, only added, changed and retired entries are selected. JSON whitespace and old plural directories do not create work. Key order matters only inside the `values` object of a data map, where a later tag can override an earlier direct ID.
- Add `--write` to a reviewed selection to import recipes, tags or loot tables. Add `--init` for a new Rust crate that loads just the data. Record the release in its Cargo description and declare dependencies as usual. To accept a custom recipe serializer that the port already handles, pass e.g. `--recipe-type create:milling`. Review every ingredient, output, loader condition and special loot function against the runtime.
- For an update, `--against` supplies the original base. The importer updates only clean copies. A local edit, omission, retired file or unsupported selection blocks the batch before writing. It never deletes a port file. Resolve these separately or narrow the selection. Use `--check` to require matches against the 26.3 target. The `converted` list includes vanilla recipe shorthand and registry renames such as `minecraft:chain` to `minecraft:iron_chain` and `minecraft:grass` to `minecraft:short_grass`. These renames apply to vanilla recipe ingredients and outputs and to direct item and block tag members. Tag names stay unchanged.
- `--craft` writes a new [scenario](../scripts/scenario.ps1) for vanilla shaped and shapeless recipes. Run it on a fresh server with your built packages. Add `--mod create` for a dependency. It supplies inputs, clicks a real table in Survival and verifies the server's item ID, destination and count. It tries one example per tag, using the port and engine data. Override a choice with `--ingredient minecraft:planks=minecraft:oak_planks`. Explicit `--partial` allows a mixed selection and lists skipped recipes in `--json`. For a port such as Quark that filters its own resources at boot, pass `--filtered-pack` with the matching `mods/.cache/*-filtered-v1-*` directory. This tests the recipes retained by that configuration. It cannot prove whether a module should be enabled. Cover remaining variants, disabled recipes, machines, remainders and components separately.
- Add `--craft-debit` for a plain shaped or shapeless recipe at a vanilla table. After taking the result and closing the menu, it checks zero remaining ingredients where expected, each returned container, and the exact total item count. The bot starts empty apart from the test marker and one item per occupied cell. The tool reads known defaults from the target vanilla registry and the release's recognized item constructors. For unknown cases use a reviewed `--craft-remainder demo:full=demo:empty` or `--craft-remainder demo:ingredient=none`; the tool will not guess. The JSON report separates the evidence for each rule. This checks one craft and the resulting player inventory, not special wrappers, stacked inputs, or other menus.
- Add `--ingredient-tags` to exercise direct alternatives and required members of the supplied loader's item tags. The generator changes one ingredient at a time across all its matching slots and emits each distinct grid once per recipe. It also accepts the reviewed crafting wrappers from the release probe, checking only their base inputs and output. The JSON report records the loader digest and the variation for each extra grid. Optional, malformed and cyclic loader tags need review, and the same condition checks still apply. Narrow the selection if it exceeds 4,096 grids.

### Test a recipe in another mod's crafting grid

Use `--craft-at sophisticated-backpacks`, `--craft-at sophisticated-storage` or `--craft-at storagenetwork` with `--craft`. The generated Survival scenario opens the chosen menu, installs a fresh Crafting Upgrade where needed and gives the player one item per occupied cell. It checks the preview, cursor, cleared result slot, destination slot and server-side output count. Build both native packages and any other dependencies first. The report records the menu on each generated case.

Use `--craft-at storagenetwork-crafter` to load the same patterns into a processing cable.
The bot copies samples into the cable and keeps every original. A separate
barrel supplies the network. The scenario checks all nine Crafter positions,
including holes, and requires an empty output before power, the release result
after a redstone pulse and a settled queue. Check container remainders and
custom components separately.

Use this for single crafts with an empty refill source. A recipe that can still craft from its remainders needs a separate check. These menus cannot use the vanilla table's `--polymorph` selection or `--retry-failed` transcript. Cover competing outputs, saved ingredients, custom components and refill separately. For example, the [backpack choice scenario](../tests/scenarios/sophisticated-backpacks-crafting-choice.txt) selects a second recipe and verifies the bucket after a restart.

## Check a Curios accessory

## Test accessory layouts across releases

Select the player declarations, slot additions and item tags together. Use `--write` first to import a missing resource, or `--against cache/old.jar --check` to review a release update. Each optional `--wear-with` takes a second port and its matching release. Additional ports must already match the release resources. Check the generated scenario with only the listed native packages, the default Curios menu settings and a fresh world.

```sh
python scripts/port_jar.py cache/ssn.jar --port mods/storagenetwork --select "*/curios/*" --select "curios/tags/item/*" --wear cache/wear.txt --wear-with mods/create cache/create.jar --wear-with mods/sophisticated-backpacks cache/bags.jar --json
scripts/scenario.ps1 -Scenario cache/wear.txt -NoCache -FailFast
```

The generator reads the native Curios presets, sorts by order and ID, and adds unconditional `ADD` sizes. It fills as many slots as the distinct item IDs allow, restarts with the first group equipped, then retrieves each item from its predicted menu index. JSON records physical indices and the additional release digests. Ambiguous or nested tags, custom predicates, non-player assignments, slot removal and layouts exceeding one default page need review.

Each test stack carries the same slot-specific Luck modifier ID. The generated
test checks the exact total after each equip, restart and removal. A cosmetic
copy must leave it unchanged. This tests the shared effect lifecycle. Run the
consumer's scenario separately for behavior such as backpack pickup or a
remote keybind.

For a native stack, store the release's `curios:attribute_modifiers` payload
inside `minecraft:custom_data`. The [server scenario](../tests/scenarios/curios-attributes.txt)
shows the list and compound forms, all three arithmetic operations and slot
predicates. A type such as `curios:charm` changes the player's slot count. The
predicate sees the configured size. When a provider leaves, the same archive
edit queues displaced stacks for return to inventory or as durable ground drops.
Custom callbacks still belong to the item port.

For an item factory that calls a reviewed additive slot helper, read its
literal arguments and generate an isolated capacity check with stand-ins.
The output file must be new. Add `--overflow` for a full inventory, a crash
during ground delivery and two recovery boots.

```sh
python scripts/port_curios.py cache/release.jar --add-slots example/items/Accessory.withSlotModifier --probe example:belt cache/grant.txt
```

Review the helper implementation first. The report records the release digest,
supplier, setter descriptor, direct item tag and modifier fragment. It does
not infer semantics from a method name. The probe uses a diamond and marked
emeralds for one to seven grants from a zero-size slot.

For an existing provider, review the item subclass and the attribute record
constructor as well. The second helper must return the first helper's owner.
Only a literal slot followed by an inline array of additive vanilla attribute
records qualifies. Computed values, repeated attributes and unknown operations
stay in the report for review.

```text
python scripts/port_curios.py cache/release.jar --add-slots example/Accessory.grant --attributes example/Pin.apply example/Bonus --probe example:bag cache/native-wear.txt --wear example:pin
```

A port's generator can call `port_curios.bind_defaults(catalog, report, keys)`
to add only the selected modifiers to a copy of its existing item catalog.
Pin the release digest and verify the slot definitions and tags separately.
Missing registrations, conflicting modifiers or mismatched factory properties
stop the update. The native probe supplies no stack components. It checks a
zero baseline for armor, toughness or luck, fills the granted cells, refuses
an extra item, restarts and removes the provider. Use `--overflow` to crash
during the first displaced drop and check two recovery boots. For a combined
pack, pass the provider's zero-based `--position` and the menu's `--rows`.
This probe requires the row count to stay fixed when the slots are granted.

For custom servers, [curios.json](../tests/fixtures/curios-paged.json) under `config/curios/` sets `menu.minimumColumns` (1–8), `menu.maxSlotsPerPage` (1–48), `keepCurios` (`DEFAULT`, `ON`, `OFF`) and the release's semicolon-separated slot list. Config assignments apply after slot definitions and before entity assignments. Hidden slots remain available to integrations. After a slot shrinks or disappears, occupied surplus cells are take-only. The [restart scenario](../tests/scenarios/curios-pages.txt) exercises both death rules and removal.

When a preset declares `add_cosmetic: true`, `--wear` checks both copies of each tagged item. A marked stack must come back from the cosmetic view after switching layers. The first pair stays equipped across restart. To try cosmetics on an ordinary back slot, use [this server config](../tests/fixtures/curios-cosmetic.json) with the [backpack client check](../tests/client/curios-cosmetics.txt). The menu switches only slots that allow cosmetics. Worn models, per-slot icons and visibility toggles still need client support.

For a new slot, supply a resource such as `data/demo/curios/slots/amulet.json` with `{"validators":["curios:tag"]}` and an item tag `curios:amulet`. Curios 17.0.2 applies configuration as a replacement with no validator list. It preserves the validators of an existing slot but leaves a configuration-only slot with none, so even a `curios:curio` item will be refused.

## Try a recipe add-on from scratch

Run this from the repository root with Python 3.11+. Generation uses the release JAR and explicitly supplied dependencies. An existing port of the add-on is unnecessary.

```sh
python scripts/port_recipes.py cache/addon.jar --dependency target/mods/create.mmc
python scripts/port_recipes.py cache/addon.jar --dependency target/mods/create.mmc --asset-jar cache/create.jar --trial --port-number 25587
```

The first command writes a disposable Rust crate, a combined scenario and a review list under `cache/port-trials/recipes-*`. Add `--trial` to build a native package, compare every packaged data file byte for byte with the normalized release and run all cases on a fresh server. Use the same build prerequisites as native trials below. Repeat `--dependency` for trusted local native packages only. These run in the server. `--asset-jar` supplies a local resource source, and the add-on JAR is already included as one.

The trial groups shaped and shapeless crafting, cooking, stonecutting, smithing transforms, Farmer's Delight cooking pots and cutting boards, Create basins, millstones, crushing wheels, fans, presses, saws and Deployers into one session. Use `--select` to narrow the data or `--partial` to explicitly allow unsupported entries. The generated crate contains the selected tags and only recipes with checks. Without `--partial`, any unsupported selection stops the trial. See `recipes.json` for the exact cases, skipped and unselected data, original release hashes, Java classes, mixins, nested JARs and identical dependency recipes. A matching dependency recipe can produce the same result on its own. Different recipes can also match the same input. Inspect overlaps and Java hooks before claiming parity.

Supply `--loaded-mods "minecraft,java,fabricloader,fabric-api,create,create_ultimate_factory"` for a trial using that exact set of Java mod IDs. The trial evaluates the same [loader predicates](#switch-recipes-when-optional-mods-change) against that list. It reports inactive recipes separately, with each original condition and decision in `recipes.json`. Omit the option to leave conditional recipes for review. Unknown conditions, including configuration flags, always need review. Only the disposable trial package is specialized for this installation. Keep loader checks in a distributable port.

Supply `--dependency target/mods/farmersdelight.mmc` for add-ons with `farmersdelight:cooking`. The suites can also replay pot recipes against the installed Farmer's Delight port. For a focused check, run the following from the repository root and pass the generated file to the [scenario runner](../scripts/scenario.ps1).

```sh
python scripts/port_jar.py cache/FarmersDelight.jar --port mods/farmersdelight --select "farmersdelight/recipe/cooking/*.json" --recipe-type farmersdelight:cooking --pot cache/pot.txt --partial
```

Each pot gets one example stack per slot, including repeated ingredients. The check freezes time, verifies the inputs just before completion, then checks the exact recipe ID, consumed slots, result and count on the next tick. Recipes with an explicit serving container must consume it and reach the served slot. For implicit containers the check accepts a prepared meal waiting to be served or a served stack. It leaves XP, leftover containers, other ingredient choices and manual serving to separate checks. Review competing inputs and every skipped case.

The same dependency enables `farmersdelight:cutting` in add-ons. Use `--board` for a focused Survival scenario.

```sh
python scripts/port_jar.py cache/FarmersDelight.jar --port mods/farmersdelight --select "farmersdelight/recipe/cutting/*.json" --select "farmersdelight/recipe/salvaging/*.json" --recipe-type farmersdelight:cutting --board cache/board.txt --partial
```

The bot deposits one item, tries a wrong tool, checks that the board kept its input, then uses the selected tool. It checks wear, the emptied board and each collected item count. The reader accepts a single tool ingredient or alternatives. An ability alone cannot supply a tool. A separately declared tag or item can. Chance results and unsupported ingredients stay in review by default. A board stores no recipe ID, so the suites also report matching input and tool examples from dependencies and leave those paths out. Overlap through untested tag members is still possible.

Add `--board-random` to a focused `--board` selection to sample recipes with at least one guaranteed output and distinct one-item bonuses. Use an isolated pack with the selected recipes and their required board provider. Each cut checks ingredient debit, one tool wear, exact guaranteed drops and no extra items; the sample must include both a hit and a miss for each bonus. The declared chances bound the number of cuts, not an expected frequency range. Drop accounting covers the player and items collected within six blocks of the board; it cannot rule out escaped or delayed drops. Generating the script is not a gameplay result. Multi-item bonuses, all-random recipes, and samples over the 256-per-recipe or 512-per-scenario budget stay in review; narrow larger selections. The default suites and generated resources are unchanged.

The board converter moves legacy flat item IDs and counts into the stack and
keeps any chance on the result. Mixed formats and legacy NBT need review.
The native board skips resources carrying NeoForge conditions, so the switch
generator refuses to stage those board recipes. The Fabric 1.20.1 provider
(Farmer's Delight Refabricated 2.5.8) supplies the five members of
`c:tools/knives` used by the [cake check](../tests/scenarios/cei-cutting-board.txt).
The newer provider uses `c:tools/knife`. Check the source tag when updating either.

For an existing port, generate just the grinding scenario with the regular importer.

```sh
python scripts/port_jar.py cache/addon.jar --port mods/addon --select "addon/recipe/milling*" --select "addon/recipe/crushing*" --grind cache/grind.txt
python scripts/port_jar.py cache/addon.jar --port mods/addon --select "addon/recipe/haunting*" --select "addon/recipe/splashing*" --fan cache/fan.txt
```

The scenario feeds real stacks into powered machines. It checks input consumption, exact guaranteed counts and the presence of each random product across a bounded sample. For a bonus of the same item, at least one stack must exceed the guaranteed count. For several bonuses of the same item, grinding trials limit the batch size so the final count identifies which bonuses occurred. Indistinguishable rolls go to review. The sample targets less than one chance in ten billion of missing each individual random product under independent rolls. It cannot establish the exact distribution or timing. Very rare rolls, excessive samples, nonstandard stack limits and unsupported ingredients need separate checks.

Fan checks place stacks on depots, drive an encased fan through a lit soul campfire or waterlogged fence and inspect both the held item and output buffer. Use a different input from the expected product when giving a tag example. A white wool input cannot prove washing changed its color.

## Test spouts and item drains

```sh
python scripts/port_jar.py cache/addon.jar --port mods/addon --select "addon/recipe/filling/*" --select "addon/recipe/emptying/*" --basin-bucket 81000 --bottling cache/bottling.txt
```

Use 81,000 only for confirmed Fabric droplets. For millibuckets use 1,000. The importer refuses unconfirmed inline Fabric amounts and fractions of a millibucket. It uses the same conversion for basin inputs and outputs and for recipes behind loader conditions. Pass `--fluid c:milk=minecraft:milk` if the example needs a member of an external fluid tag.

The generated [spout and drain scenario](../tests/scenarios/cei-bottling.txt) exercises both sides of the spout cost boundary, takes the finished stack off the depot and checks emptying in Survival against the drain's actual fluid and volume. Recipe trials and native projects run the same checks with Create installed. For `--write`, also select the reviewed serializers with `--recipe-type create:filling` and `--recipe-type create:emptying`. Component-bearing fluids, random outputs and multi-item transfers remain in review.

For crushing, test the [full pack](../tests/scenarios/cei-crushing-recycle.txt) as well as the isolated port. BUJA tries direct crushing inputs before recycling tags, preserving load order within each group. Create's wheel controller accepts an omitted or zero duration. The millstone needs a positive duration to complete a recipe.

## Find shared work across a pack

To prepare release pairs for the importer, name pack crates or Modrinth slugs. For a port outside the pack or a version number shared by several loaders, supply `--project SLUG BASELINE_ID PORT`. The baseline ID identifies the release you have already ported.

```sh
python scripts/port_updates.py sophisticated-backpacks --project chunky 86FKD9qx mods/chunky --fetch --manifest cache/updates.json
python scripts/port_batch.py cache/updates.json --methods
```

The first command reads Modrinth metadata and checks both jars against their published sizes and SHA-512 digests. It reuses files under `cache/port-jars/` and any additional `--jars DIRECTORY`. Only `--fetch` downloads missing jars. It stores them by digest under `cache/port-jars/updates/`. Release code never runs. Pins and Rust sources stay unchanged.

Review any Minecraft and loader changes before porting. The newest listed stable release may target an older Minecraft version. The manifest lists only changed releases. If all selected pins are current it contains `[]` and there is nothing to compare. A failed check leaves the previous manifest untouched, so only use the output after a successful run.

To prepare a manifest by hand, use one entry per release and paths relative to the repository root. Omit `against` to look for missing data in an existing port. Include it to limit the comparison to changes since the last verified release.

Run `python scripts/port_batch.py cache/releases.json --methods` to compare all release pairs in batches of up to 64 MiB of class files. Entries without `against` still get the data scan. The short report shows added (`+`), removed (`-`) and edited (`~`) methods. Use `--limit` to bound the classes per release and `--json` to get exact signatures. Repeated method names can point to a shared change across modules. Check each implementation before applying one fix to the group.

```json
[
  {"port": "mods/demo", "jar": "cache/demo.jar"},
  {"port": "mods/addon", "jar": "cache/addon.jar", "against": "cache/old-addon.jar"}
]
```

```sh
python scripts/port_batch.py cache/releases.json --limit 12
python scripts/port_batch.py cache/releases.json --json
python scripts/port_batch.py cache/releases.json --native
python scripts/port_batch.py cache/releases.json --trial --eat --port-number 25585
```

The first two commands rank missing and changed data by how many ports use the same tag family or recipe serializer. They separate loader conditions and local edits from import candidates. Review the paths and release hashes in the JSON before using `port_jar.py` to write a selection. A missing path can be intentional.

Use `--native` to find item and block constructors worth supporting next. The report groups skipped declarations by reason and ranks them by the number of ports affected. A zero can mean the registration scheme is unknown. Counts only include declarations the reader recognizes. Use `--native --json` for exact IDs, hashes and skip reasons. If the manifest includes `against`, inspect every changed or retired definition and check the changed classes. A previously supported ID can disappear because a registration became more complex.

Both the survey and the trial share one static JDK reader across bounded batches. Each release gets its own method index, labels and models. A survey accepts future port paths without creating the port or building any packages.

The trial builds temporary native packages and runs a real server and bot. It needs JDK 25, Cargo, PowerShell and the `pack-dev` and `moddedmc-bot` binaries. Build them with `cargo build --manifest-path engine/Cargo.toml --profile pack -p pack-dev -p moddedmc-bot`. Supply `--bin-dir` if the binaries are outside `$CARGO_TARGET_DIR/pack` or the default `engine/target/pack`. Each trial needs unique port directory names, a free TCP port and non-overlapping item IDs. The names need not exist under `mods/` for a trial.

Keep the short summary for successful runs. Inspect `cache/port-trials/native-*/declarations.json` for exact factories, unsupported declarations, input hashes, release updates and changed classes. The same directory holds the generated Rust, packages, scenario and logs. Each item must appear under its own ID with the expected stack count. With `--eat`, a Survival player consumes every generated food and the bot checks hunger and saturation. The trial uses local JARs as asset sources and never installs them as server plugins. It leaves existing ports alone.

Before the hungry-player checks, the generated scenario tests up to one food for each full-hunger policy, preferring a food with a return container. A normal food must still occupy the original slot after its complete use window, with no extra inventory item or guaranteed effect. An always-edible food must consume successfully at full hunger, apply its guaranteed effects lasting at least 100 ticks, and return exactly the declared container, if any.

## Find shared gameplay hooks

Use the release manifest above to find the methods to inspect first. A port path can name a planned crate. Each Java class is read as data by a JDK 25+ class-file reader. Each process compiles the local reader once per source revision in a temporary directory. The JVM class path contains only that reader.

```sh
python scripts/port_batch.py cache/releases.json --hooks --limit 8
python scripts/port_batch.py cache/releases.json --hooks --select "moddedmc:interaction.on_pre_use_on_block"
python scripts/port_batch.py cache/releases.json --hooks --select "*FallingBlockEntity.tick" --json
python scripts/port_batch.py recompiler/corpus/top500.tsv --hooks --corpus-cache cache/corpus
```

Use a reviewed checkbox, Rust module or scenario to select linked Java handlers.
The same selectors work with `--verify-actions`. They use the current local
hook bindings for both versions and report any unmatched selector. These
selections cover reviewed sites only. Use the SDK target for unlinked sites too.

```sh
python scripts/port_batch.py cache/releases.json --hooks --select "mechanic:Create/Trains*"
python scripts/port_batch.py cache/releases.json --verify-actions target/mods --select "rust:create/src/trains/schedule_wait.rs"
python scripts/port_batch.py cache/releases.json --verify-actions target/mods --select "scenario:create-train-players"
```

The first table ranks possible ABI calls by distinct port paths and then by Java methods. [The mapping](../scripts/port_hook_candidates.json) records review questions for each candidate. Separate tables rank unmapped targets and registration call signatures. An unmapped target may already have a Rust equivalent. Two releases from one port count once toward its reach.

Use `--select` to limit the hooks and registrations by a case-sensitive glob matching a port, class, handler signature, target, registration call or candidate. Repeat it for alternatives. The short report shows matching server methods. In the JSON report, inspect `releases[].hooks` for full JVM descriptors, explicit Mixin annotation values such as `at`, `ordinal`, priority and cancellation, direct calls from annotated methods and event listener hints. A method name can hide very different work. For example, the same falling-block tick is patched at entry, around a block entity update and after movement in different packs.

With `against`, the report shows added and removed declarations per release. Use `--methods` separately for body changes. Client-only declarations and unresolved selectors stay out of the server rankings. Review warnings and nested archive counts cover the full input even with a selection. Review conditional plugins, side restrictions, inferred listeners, event order and cancellation against the source. Reflection, remapped names, indirect registration and nested JARs can hide hooks. The scan cannot prove a callback runs or that the Rust behavior matches.

### Triage server hooks by default and evidence

```powershell
$jar = "cache/port-jars/Quark-4.1-490.jar"
python scripts/port_batch.py $jar --port-dir mods/quark --hooks --select "triage:default_on/unobserved" --limit 10
python scripts/port_batch.py $jar --port-dir mods/quark --hooks --select "triage:*/review_only" --json
python scripts/port_batch.py $jar --port-dir mods/quark --verify-actions target/mods --select "triage:default_on/linked"
```

`--plan` counts distinct owner, name and descriptor combinations. `--hooks --json` joins each `triage` key to the raw hook, SDK candidates and any local `actions` entry with the Rust path, mechanic and scenarios. A partial or conflicting SDK match requires review. `linked` means a server test exists, `review_only` has notes without server checks, `unobserved` has no binding, and `stale` needs a repaired link. Only a server run verifies behavior.


#### Generate item-specific ground callbacks

A reviewed `ground-rules.json` selects the exact dropped-item route. The hook
pass links a Forge ItemEntity stack comparison to its registered item, follows
a Zeta ground update through the block item's actual factory, or discovers the
items that construct a conditional NeoForge custom ItemEntity. It emits Rust
registrations for `moddedmc:ground_entities.on_item_tick`; input identities from
unrelated registries and unknown constructor shapes are held for review.

Use `--plan` to see the generated ground groups and SDK route, and `--modules
--adopt ground` on the port's recorded release to check a matching module.
A policy may pin a separate exact gameplay archive next to the general port
archive. Backpacks uses this for its .2271 registered item family without
repinning unrelated constructor and settings rules. Quark's Oddities switch,
Volcano and Crucible payment, and Backpacks' installed Everlasting check are
still owned by their native gameplay callbacks, not inferred from registration.

Zeta play handlers use the declaring module's annotation. `default_on` assumes the release default, `disabled` is explicitly off and `conditional` has an overlap rule. Category requirements, installed mods, settings and runtime subscriptions can still change activation. Load events, client-only hooks, ambiguous declarations and handlers without a known gate have separate groups (`load`, `client_only`, `ambiguous`, `unknown`). On updates the selector keeps the same site on both sides so a change of default does not manufacture a removed handler.

Use `--plan --json` and look up the exact JVM handler under `releases[].hooks.sites`
for targets, module flags, SDK candidates and any reviewed Rust path, `MECHANICS.md`
checkbox and scenario files. Links are not passing tests or a completed checkbox.
Keep disabled, client-only and ambiguous declarations separate from active server
work. For unobserved sites with `default_on` or `unknown` activity and an unambiguous
SDK candidate, `name_only_scenarios` may list up to five same-port scenario filenames
matching the owning class. These hints do not create bindings, select runnable checks
or change evidence.

A reviewed `hook-checks.json` entry may name a `native_operation` such as
`moddedmc:equipment.on_blocking_hurt`. Key it by the full JVM owner, method and
descriptor; include a review note, Rust path and at least one local server or client
scenario. The importer checks SDK module, ABI, method and visible source-call spelling,
not receiver types, activation, runtime control flow or execution. Event-class hints
remain under `operations`, and reviewed calls rank separately. Use
`--select 'native:moddedmc:equipment.on_blocking_hurt'` to select reviewed source sites.
An unmatched handler, missing SDK method or source call, or missing reviewed scenario
file makes the binding stale. A present scenario is not evidence that it passed.

### Find checks affected by an update

```console
python scripts/port_batch.py cache/updates.json --hooks --select "*ZRightClickBlock" --limit 10
python scripts/port_batch.py cache/updates.json --plan --json
```

For a release pair, `releases[].hooks.changes.impact` in the plan traces changed JVM signatures and class metadata back to handlers. It follows direct calls, lambda implementation handles and field writes and reads in both archives, so a removed write can still point to its readers. Each affected handler has one short path to a change. A class name at the end means the class itself needs review. Check warnings, truncated paths and nested archives. Dynamic dispatch, dependencies, pack configuration, data, target Minecraft and native changes need independent review even if the list is empty.

To reuse a review, copy the exact owner and method descriptor into a local [hook-checks.json](../mods/quark/hook-checks.json). Record the action boundary in `review`. Add the Rust module relative to the port under `rust`, and test names without extensions under `scenarios` or `client`. Leave unknowns as review notes. The plan flags missing handlers or files and suggests relevant checks. It never runs paths from a JAR or treats a link as a passing test. Run the suggested checks against the packaged mod and cover any other affected actions before accepting an update.

A reviewed [hook mapping](../mods/create/hook-checks.json) can include `"mechanic": ["Create", "Trains, tracks, stations and schedules"]`. Use the exact heading and checkbox text. A missing or duplicate match needs review. The JSON plan joins a generated factory to its direct override, SDK candidate, current checklist line, Rust handler and scenarios. Unobserved, ambiguous, client-only and unlinked methods remain visible. A linked method still needs a server run.

Add direct superclass or interface methods to [the candidate catalog](../scripts/port_hook_candidates.json) with `"kind": "override"` and the full JVM descriptor. This matches concrete instance methods declared on a direct subtype. It does not infer indirect inheritance or runtime registration. Use `--verify-actions` with `--select create:schedule_conditions.register` to select the reviewed train conditions for both Create and Steam 'n' Rails.


The TSV mode uses the recompiler's frozen manifest and an existing cache. It checks each local file's SHA-512, reports missing releases separately and never downloads a JAR.

### Run the server checks linked to a change

For a local port, put the release manifest or JAR first and omit the package directory after `--verify-actions` or `--verify-client`. The runner uses `scripts/pack-mod.ps1` to build each required workspace mod once in a fresh trial directory. Use a trusted checkout and build the server and bot first. Client runs also need the harness. Pass a directory of trusted packages to test a particular build or a port outside the workspace.

Server scenarios can also require [reviewed test packages](../scripts/port_check_fixtures.py) from `tests/fixtures/`. For example, the Create goggles test uses an independent machine to check the tooltip. On Windows x64 the runner builds the fixture with its own locked manifest, passes Cargo's actual DLL to its local packer and checks the ID and dependencies before launch. Only the checked-in scenario can select a helper. A release, `--with-package` or retry report cannot supply a build path. Keep custom assets and dependencies in the fixture's packer. Use `--list-scenarios --json` to see the selected `fixtures` without compiling them.

With a release pair the default selection follows method, field and handler changes to the reviewed scenarios in `hook-checks.json`. With one release it considers every local binding. An explicit hook selector runs matching cases even if their Java methods did not change. Use an explicit scenario for mechanics outside the hook index.

```sh
python scripts/port_batch.py cache/releases.json --verify-actions --scenario "*" --list-scenarios --json
python scripts/port_batch.py cache/curios.jar --port-dir mods/curios --verify-actions --scenario create-goggles-curios
python scripts/port_batch.py cache/releases.json --verify-actions --scenario central-kitchen-recipe-config --scenario easy-villagers-config
python scripts/port_batch.py cache/changed.json --verify-actions target/mods
python scripts/port_batch.py cache/quark.jar --port-dir mods/quark --verify-actions target/mods --select "*EnhancedLaddersModule.onInteract*"
python scripts/port_batch.py cache/alexsmobs.jar --port-dir mods/alexs-mobs --verify-actions target/mods --scenario alexs-mobs-skreecher-bounds --no-cache
python scripts/port_batch.py cache/releases.json --verify-actions target/mods --scenario "*" --list-scenarios --json
python scripts/port_batch.py cache/ships.jar --port-dir mods/small-ships --verify-actions target/mods --scenario "*-cargo*"
python scripts/port_batch.py cache/releases.json --verify-actions target/mods --pack-boot --list-scenarios --json
python scripts/port_batch.py cache/releases.json --verify-actions target/mods --pack-boot --with-package curios --no-cache
python scripts/port_batch.py cache/cei.jar --port-dir mods/create-enchantment-industry --verify-actions target/mods --with-pack tests/fixtures/port-import/buja-integrated.json --scenario cei-printer-recipe --scenario cei-cutting-board
```

Both modes check dependencies for each selected package set. The source build reads `scripts/mod-dependencies.json` and checks the packaged manifests again before launch. The listing runs without Cargo or a server. Missing providers and failed builds block only the server cases using them. The report records which packages built, their hashes and the command to repeat the selection. To rerun the exact packages from a source build, give `--verify-actions` the trial's `mods` directory. Build logs sit beside `results.json`.

Use `--pack-boot` on current releases to test the selected packages together. It loads only the named
ports and explicit package additions. A neighboring archive never grants permission to run it.
For repeated server runs, `--with-pack` expands a trusted JSON list or a workspace
`packs/<name>/pack.toml` into `--with-package` arguments. Replay records the expanded names,
not the file. A workspace pack must use only local `path` entries matching the unique Cargo
package in `mods/*`. Paths are checked, not followed; registry sources are not supported.

- For the [public BUJA source pack](../packs/buja/pack.toml), use
  `--verify-actions --pack-boot --with-pack packs/buja/pack.toml --list-scenarios --json`
  after the release input. This checks the 32-package graph without building or starting a server.
- The [33-package integrated list](../tests/fixtures/port-import/buja-integrated.json) is a
  different selection, not a superset. It includes private packages and requires an assembled
  package directory. Either selection can also accompany a scenario that passed in isolation.

Use `--list-scenarios --json` first to read package IDs and dependencies without launching anything.
Missing providers, duplicate declarations, self-dependencies and cycles block the run. Supply missing
providers explicitly and inspect the reported graph before running trusted native code.

Add `--packaged-assets-only` to `--pack-boot` to check assets without original-release JARs.
The pinned host's package-only mode skips both explicit JAR sources and ancestor cache discovery.
The build uses the same selected native packages; input releases still identify those packages
and are never copied into the trial. Listing and results record `asset_mode`, and replay preserves
the flag. Without it, ordinary asset discovery and any existing environment overrides stay in
effect. A clean assisted boot does not prove package-only readiness.

The generated scenario requires every package to load on each of two boots. The same player joins
both times. Three marked emeralds must survive the stop and restart, with their data intact on the
server and the correct count in the client's hotbar. This check always runs fresh and
retains the raw server log as `server.log` beside the scenario transcript. Each boot must
stage the selected package hashes and report the same loaded IDs. New WARN, ERROR or FATAL
messages fail with the boot number and log line. The report retains both launches' hashes,
loaded IDs and warning/error counts even if the first boot produced a new warning. Review
the first eight unexpected messages per boot in the report and the full hashed log for the rest.
When the log marks shutdown, `shutdown` records the largest observed generation queue, counts
world-join timeouts and task wait notices separately, and cites save and stop lines when present.
An unobserved queue is unknown, not zero. A completed save does not waive shutdown warnings
or prove all world data is correct.
If an assertion aborts before capture, review of the retained log (up to 32 MiB) may record up to
two partial boot receipts and the log hash. The original failure remains the result, even if those receipts
contain both package lists. No served archive is inspected in this fallback.
For the host's missing-assets warning, `placeholder_refs` reports up to eight generated JSON
paths containing a literal placeholder reference, excluding the built-in placeholder model.
The reader checks the served SHA-1 against the exact local ZIP before the temporary world is
removed. Archive and aggregate JSON scans are each limited to 128 MiB, in addition to the
importer's entry and per-member limits. No archive bytes are saved. Missing, ambiguous,
invalid and over-limit evidence is reported as unavailable. Zero matches only means no
literal reference was found; the warning still fails the boot.
For a flagged `assets/<namespace>/models/item/<name>.json` path, optionally review its
source on the exact local release without replaying the server:

```sh
python scripts/port_boot_assets.py cache/release.jar --sha256 <release-sha256> <flagged-item-model-path>
```

Use the release digest from the verification inputs. This reuses the art resolver to report
missing named source dependencies (or unresolved metadata) for up to eight selected item models.
It reads model JSON, never copies texture bytes, and does not edit the boot result. The report
describes only the specified source JAR, not the asset provider the server chose or what ships
in the native package.

The reviewed exceptions cover Pumpkin's
development banner, noninteractive logging, creating the first world and one specific offline
key-fetch error for disabled Bedrock. They do not apply to other scenarios.
A pass checks startup and player persistence.
Run the individual mechanics and client checks separately.

Quote a wildcard to discover scenarios by the packages they actually load. A shared fixture runs once, even when several subjects or patterns match. `--list-scenarios` checks the fixture declarations and package availability without starting a server. A missing package or an old cache path leaves that discovered case blocked and returns a nonzero status. Other runnable cases still run when the listing flag is removed. An exact name must be a valid native fixture, and each pattern must match a subject. Use a current release manifest without `against` for scenario selection.

Each distinct scenario runs once, with the named packages from its `mods` line and any explicit `--with-package` additions. The runner stops a failed scenario at its first failed step and continues the batch. Inspect `cache/port-trials/actions-*/results.json` for the inputs, tested package hashes, fresh or cached outcome, first failure, nearby replies and client checks still to run. An empty selection, an affected handler without a linked server check or a failed scenario returns a nonzero exit. Review the source warnings and nested archives separately. A server pass makes no claim about client presentation.

For generated checks, selection applies to the reviewed family before filtering out missing fixtures.
A missing check inside the request returns `review` even if the other cases pass.
`--select` runs the requested species independently of the upstream diff.
The report separates requested, excluded and untested species. Movement covers lure items, juvenile escape,
parent following, water search and adapters with a check template. Other goals need separate evidence.

Read an earlier run without scanning the JARs or starting the server.

```sh
python scripts/port_batch.py --results cache/port-trials/actions-EXAMPLE/results.json
```

The summary lists failures first. Add `--json` for the recorded evidence and assessment.
Older reports with untested species need review because their original scope is unknown.
This reads historical evidence only. Compare hashes before relying on it for the current build.
Generated cases keep a `steps.json` beside each fixture. On failure inspect the phase, line,
species and action. A shared setup failure blocks dependent checks. An interrupted batch
cannot certify even the actions it reached. Reproduce one species with `--select`, then run
the full selection fresh using the recorded `replay` arguments and the same artifacts.

For a named or wildcard scenario batch, add `--retry-from` to the original selection to
recheck failed, blocked and pending cases. This works with both verification modes.

```sh
python scripts/port_batch.py cache/releases.json --verify-actions --scenario "*" --retry-from cache/port-trials/actions-EXAMPLE/results.json
python scripts/port_batch.py cache/releases.json --verify-client --release-art --scenario "create-new-age-*" --retry-from cache/port-trials/client-EXAMPLE/results.json
```

Use `--list-scenarios` to inspect the subset first. The report only filters the fixtures
you selected locally. It cannot supply commands, paths, packages or support dependencies.
To find server cases for an interaction across unrelated scenario names, use
`--scenario id:create:andesite_door` or `--scenario steps:create-track-and-bogey`.
Add `--list-scenarios` to preview the selection. Resource matches include literal
IDs in commands and assertions, including shared steps. Comments and longer IDs
are excluded. A mention alone says nothing about the behavior tested.

For moving blocks, `moddedmc displays create:andesite_door[open=true] 2450.5 101.5 2449.5 0.125`
counts matching native states in the overworld within the given radius. Use
this for server state that must stay the same when the pack assigns different
vanilla block IDs. To click a rotating part, use `bot use-display x y z local dx dy dz`.
The bot applies the tracked rotation to that offset. Use `offset` for the
literal translation sent by the server. See the [train door checks](../tests/scenarios/create-train-door-controls.txt)
and [rotating double doors](../tests/scenarios/create-moving-sliding-doors.txt).

The selection must include every unresolved name and match the original subject packages
and mode. The runner checks current dependencies and reruns the subset fresh. It saves
the previous report digest, each prior status and whether the fixture changed. Earlier
passes do not count toward the new result. Rerun the full selection without the filter
for acceptance after changing the runtime, packages or harness. Server failures include
the matching fixture line, preceding command and recent responses when available.

Share repeated gameplay setup with `steps create-track-and-bogey` as in the
[delay test](../tests/scenarios/create-train-wait-delay.txt). Each name selects
a local UTF-8 file under [scenario-steps](../tests/fixtures/scenario-steps/).
Keep package, config, start, crash and stop directives in the main scenario.
Shared files may use bot actions, console commands, waits and assertions. They
cannot include other files. A changed step file invalidates its consumers and
a failure points to the original step file and line.

The runner honors a fixture’s `# ... -Seed 20261120` comment and otherwise uses seed 12345. A direct `scenario.ps1 -Seed` overrides both. Its cache key includes the resolved seed, runtime, packages, fixtures, checkout and asset archive contents, including fallback JARs. Use `--no-cache` for a new observation. Generated trials and probes still run fresh.

## Run a batch on the real client

Use the same release manifest and trusted native packages as the server checks.
List the selection before spending time on client launches.

```sh
python scripts/port_batch.py cache/create.json --verify-client --scenario cei-machines --release-art
python scripts/port_batch.py cache/create.json --verify-client target/mods --scenario "cei-*" --scenario "*create-new-age*" --list-scenarios
python scripts/port_batch.py cache/create.json --verify-client target/mods --scenario cei-machines --scenario ponder-create-new-age-all --release-art --port-number 27960
python scripts/port_batch.py cache/port-jars/refinedstorage-fabric-3.2.1.jar --port-dir mods/refinedstorage --verify-client --scenario "refinedstorage/*" --list-scenarios
python scripts/port_batch.py --results cache/port-trials/client-EXAMPLE/results.json
```

Name a suite explicitly, for example `refinedstorage/grid-search` or `refinedstorage/*`.
Use forward slashes. A wildcard only matches the last part of the name. A bare
`*` stays at the top level. Hook bindings and `--retry-from` use the full name.
The harness opens the original fixture so relative world files still resolve.
Reports and logs mirror these names under `reports/` in the trial directory.

Wildcards match local `tests/client` fixtures whose commands reference a resource
namespace from a selected port. Name passive observations explicitly. Review the
selection if ports share a namespace. The runner never loads scenarios from JARs.
Include every dependency in the manifest or add it with `--with-package`.
Only the selected native packages run. A missing dependency or cycle stops the batch
before the first launch.

The preflight also checks direct `cmd setblock`, `fill`, `give`, `summon` and `item replace`
setup steps for cross-mod dependencies. A unique workspace asset namespace matching
the package name after removing hyphens and underscores identifies the likely owner.
If it is missing, that scene is blocked with its source line and a suggested
`--with-package` argument. Repeat with `--retry-from` to run just the unresolved scenes.
Conditional commands, shared namespaces and ambiguous owners still need a live check.
No extra libraries are enabled automatically.

Each case gets a fresh world and an isolated 26.3 client through the harness.
Run from the build gate with the client prerequisites in [Client harness](CLIENT-HARNESS.md).
Declare `# pack-screen: namespace:layout` in fixtures that require a specific Companion inventory screen. Repeat for additional screens. With an explicit kit, `mmc_port.py checks` and packaged stock admission inspect the screen catalog, background and atlas paths before launch. Missing textures can leave an ordinary container with working slots but no scroll handler. Keep the real screen and interaction assertions.

Checks use packaged art by default. Use `--release-art` for local inspection with
release assets and the host's local fallback search enabled. That run does not
prove the packages contain the artwork. The server still runs the native mods.

The runner saves the package, release, fixture and executable hashes, each full
harness report and its log. It continues after a failed case. Read `--results` for
the first failed step in each case and the number of steps that actually passed.
An incomplete run or a changed input cannot give a passing batch. Use the captures
to judge motion and appearance beyond the assertions in each fixture.

## Check installed native packages

All verification commands read the package name from the port's `Cargo.toml`, falling back to the folder name when there is no manifest. For a combined port such as `mods/compasses`, list each release JAR under the same port path. The probe loads the native package once and records both releases separately. Combined references must declare distinct mod IDs in Fabric, Forge or NeoForge metadata.

Use `--with-package NAME` once per additional native dependency without a reference JAR. The checker confirms that each one loaded and records its SHA-256 in `support_packages`. It ignores other packages in the directory. Java loader conditions still use the separate `--loaded-mods` list.

### Check item registrations and defaults

```sh
python scripts/port_batch.py cache/releases.json --verify-items target/mods --with-package curios
python scripts/port_batch.py cache/releases.json --verify-items target/mods --select "demo:fruit_*"
```

Use `--verify-items` to check existing ports, including handwritten code. A disposable console command looks up each recognized ID in the running server. For simple constructors it also checks the effective stack limit, food properties and other supported components. A missing ID leaves its dependent checks unavailable. The report distinguishes a registration check alone (`registered only`) from a property check (`match`). A custom constructor can pass registration with all gameplay still unverified.

For an already native item with an explicitly reviewed literal `Item.Properties.stacksTo` input, `item_stack_limits-rules.json` selects the exact primary release SHA-256, namespace, registration owner and field/ID, not the numeric limit. The bounded reader follows a direct Forge vanilla Item supplier, the admitted Create Registrate item/property transformer, or a Fabric direct ordinary/creative registration pair through the exact constructors and named identifier/holder bindings. It rejects repeated/computed property setters, unsupported callback/property chains, conditional or ambiguous registration, changed source and external API shadows. A reviewed NeoForge identifier factory may also pass fresh ID-bound Properties to the exact received constructor for one literal `stacksTo` update sent to an expressly external superclass; the external parent is not executed or inferred. The generated `src/release_item_stack_limits.rs` contains requested literal input constants, not inferred effective item behavior or a new registration. Native callers keep their existing item semantics (including unrelated IDs with their own defaults). Generate new reviewed bytes with the existing `--initial-modules item_stack_limits` exact pinned primary release or manifest, review and write, then `--modules --adopt item_stack_limits` for the same primary; ordinary full modules verification preserves all previously adopted rows. Scope equivalence and real relevant gameplay separately; no old green replays merely because an identical numeric input is now generated.

For existing primary-locked item stack operands, a reviewed `native_bindings` list names only previously selected profiles to emit exact registered-ID lookup rows. A paired Fabric profile contributes both its exact ordinary and creative ID; unknown IDs return `None` so the native caller preserves its own existing fallback. The explicit `--render-locked-native-stack-limits` port-only manifest mode uses the full verified prior protected Git commit, exact unchanged existing literal policy and output, and all raw locked siblings. It appends ID-to-constant bindings without changing numeric operands or registration. Preview, write and no-change are separate from ordinary archive qualification; the output records `fresh_archive_verified: false` and ordinary extraction must reproduce the same bytes when the exact original is available. No inherited external item behavior, stack admission or gameplay is inferred; validate native equivalence separately.

Inspect `cache/port-trials/items-*/results.json` for each ID, expected values, skip reasons and package hashes. Check conditional integrations, internal IDs and release pins before changing the port. Unknown registration schemes can leave a release with no entries. Use the generated Survival trial to exercise a new module and dedicated gameplay scenarios for interactions.

### Check living creatures and reuse native carriers

```sh
python scripts/port_batch.py cache/releases.json --verify-mobs target/mods
python scripts/port_batch.py cache/releases.json --verify-mobs target/mods --select "demo:bird*"
```

The checker freezes a disposable world and spawns up to 256 logical species
before their first AI tick. It measures body width and height, eye height
and each base attribute overridden by a supported release factory. It checks
explicit eye heights and the standing default for known vanilla parent classes.
An inherited pose override can explain a size difference. The report flags
that case for review and still reports independent attribute errors.

Inspect `cache/port-trials/mobs-*/results.json` for the release and package
hashes, measured values, override methods and unrecognized factories. A missing
spawn or difference returns a nonzero status. Multipart creatures can require
their parent to spawn first. This test bypasses eggs, natural spawning and AI.

The adjacent `drafts/<package>` directories contain proposed rules for
`--creatures`. Each draft joins the observed carrier to a release factory and
one common egg. For a port that already handles eggs, review the separate
`registration-rules.json` and use it as `entity-rules.json` with `--entities`.
This includes creatures without spawn eggs. Check any explicit eye height,
extra carrier attributes, goals and sound handling before reusing the rules.
Custom geometry needs its own policy. No installed package or port is edited.

### Check attack target priorities

```sh
python scripts/port_batch.py "cache/port-jars/legendary_monsters-2.2.4 MC 1.21.1.jar" --port-dir mods/legendary-monsters --verify-targets target/mods --select "legendary_monsters:haunted_*"
python scripts/port_batch.py cache/port-jars/alexscaves-2.0.2.jar --port-dir mods/alexscaves --verify-targets target/mods --select alexscaves:caniac
```

Inspect `--plan --json` under `goals.targets` for direct nearest-target priorities, flags and refusals. The probe spawns up to 32 species in a disposable world. It checks whether a Survival player takes priority over a nearer alternative and whether the mob returns to that alternative in Creative. For player-only rules it checks acquisition, release and reacquisition. Ties, custom predicates and indirect setup require review.

Inspect `cache/port-trials/targets-*/target-rules.json` for target registrations in Java order, even if the test failed. Review and merge the selected entries into the [goal policy](#generate-native-mob-goals) before generating. The test observes the actual mob target. A carrier can supply that behavior too. Check retaliation, timing, obstacles, other targets and attacks separately.

### Check thousands of recipe inputs in one server boot

```sh
python scripts/port_batch.py cache/releases.json --verify-recipes target/mods --port-number 25587
python scripts/port_batch.py cache/releases.json --verify-recipes target/mods --with-package curios
python scripts/port_batch.py cache/releases.json --verify-recipes target/mods --ingredient-tags cache/neoforge.jar
python scripts/port_batch.py cache/releases.json --verify-recipes target/mods --select "demo/recipe/*" --loaded-mods minecraft,create,demo
```

Use prebuilt, trusted native packages for the releases and their dependencies. The checker copies the named packages and builds a temporary console command under `cache/port-trials/recipes-*/`. Java jars supply reference data and local art. The command submits a sample from each supported release recipe to the running server's read-only matchers. It uses the first registered alternative or live tag member for each cell. It never creates an inventory or transfers an item.

Read `results.json` in the trial directory for package and release hashes, inputs, expected outputs, and results by path. Crafting checks compare recipe ID, item and count, separating first matches, selectable conflicts and the same output under a different ID. Smelting, blasting and smoking also compare time and experience. The stonecutter and smithing interfaces expose output stacks only, so these checks cover item and count. The checker also recognizes Refined Storage recoloring and container upgrades, and selected Sophisticated Core, Backpacks and Storage wrappers. It retains the Java serializer ID and marks these cases as base input and output checks. Preserving contents, dye data, per-stack settings and remainders still needs a separate test. Unrecognized serializers, component-bearing output definitions and double chests stay in review.

With `--ingredient-tags`, the checker also tries each direct alternative and each required item in tags supplied by the specified JAR. Repeated occurrences change together. The other ingredients keep their usual samples. The report records the JAR digest and each package's `changed_inputs` list. Start with that list to find a recipe that works with one material and fails or selects a different recipe with another. Optional, cyclic or incomplete tag definitions stay in review. Tags outside the supplied JAR keep the live sample. This check does not try every possible combination.

Pass the Java pack's mod IDs to evaluate supported loader conditions. The report lists known disabled recipes separately. An unresolved condition gets a conditional result even if the server matches the input. This leaves the original default for review. Differences, unresolved conditions and unsupported definitions return status 1. Filter with `--select` for a focused check. A match proves just that input. Use the Survival scenarios below to check alternative ingredients, consumption, remainders, output delivery and persistence.

### Check shared tags in the running pack

```sh
python scripts/port_batch.py cache/releases.json --verify-tags target/mods --port-number 25587
python scripts/port_batch.py cache/releases.json --verify-tags target/mods --select "c/tags/item/ingots*"
python scripts/port_jar.py cache/demo.jar --port mods/demo --select "c/tags/item/ingots*" --extend-tags --json
```

Build the trusted native packages first. Include each dependency in the manifest or pass it via `--with-package`. The check copies only the named `.mmc` files into a disposable workspace, adds a console probe and starts one server using the trial prerequisites above. Each JAR provides reference data and local assets. The probe queries the current release even if the manifest names an older JAR in `against`. It never edits ports or installs the probe in your pack.

Inspect `cache/port-trials/tags-*/results.json` for input hashes and individual checks. The probe checks registrations separately from membership. A required nested tag must resolve to registered members and each must belong to the parent. For an optional nested tag, `registered subset` means every registered member was checked and some names were unavailable. Empty or missing optional dependencies count as `optional absent`. Unknown required members, absent memberships, empty required tags and unsupported declarations return exit code 1. Check version renames and loader conditions before treating a difference as a bug. A pass establishes membership in this combination of packages. Another mod can provide the same membership. Test the actual mechanic separately.

For a reviewed selection, `--extend-tags` preserves extra local entries. Inspect `additions` in the JSON report, then add `--write` and repack. Use `--check` to require a superset. With `--against`, removals, changed requirements and missing old members need review. Replacement tags, invalid members and loader extensions require manual review before writing. Keep using the normal import for exact file matches.

When an older consumer still needs a Forge tag, run `--verify-tags` on the consumer and provider together. Use the provider's corresponding Forge build to recover only the original contributions the pack needs.

```sh
python scripts/port_jar.py cache/provider-forge.jar --port mods/provider --compat-tags cache/provider-current.jar cache/results.json --select "forge/tags/*"
```

This selects required nested members reported as unknown. Both JARs must declare the same single mod, and its direct item or block IDs must match across the original `forge` and current `c` declarations. The current tag must match the local file and every member must have passed the probe for that release. The report lists consumers and refused paths. Review the selection, repeat with `--write`, repack and rerun the probe and affected gameplay. The importer never aliases whole namespaces.

Tags may include a string `__comment`. An additive update preserves the local comment. Tag members and all other data still require unambiguous JSON keys.

## Restore ingredient choices in existing recipes

```sh
python scripts/port_ingredients.py cache/demo.jar --loader cache/neoforge.jar --port mods/demo --json
python scripts/port_ingredients.py cache/demo.jar --loader cache/neoforge.jar --port mods/demo --select "demo/recipe/*upgrade.json" --write
```

Use a verified loader JAR with the release's base item tags. Review the old and new choices, nested tag files and condition keys first. The tool updates existing shaped recipes with the same slot grouping, output and count, including audited wrappers. If the port stores recipe IDs under another namespace, pass an explicit mapping such as `--namespace-alias sophisticatedbackpacks=sophisticated-backpacks`. The tool checks the original path first and records the target path for each edit. It keeps the port's symbols, settings and conditions. It never enables a missing recipe. A changed tag reference can affect which other mods contribute ingredients at runtime, even if every local member is retained.

The command refuses unknown predicates, missing or optional tag members, cycles and incompatible local tag definitions. If any selected replacement needs review it writes nothing. Narrow the selection and rerun. Repack, run the live checker, and test both an original input and an alternative in Survival.

## Generate age-based crops

`port_batch.py --plan`, `port_suite.py` and `port_pack.py` pair a direct `CropBlock` subclass with its `ItemNameBlockItem`. The seed must name the same registered block that refers back to the seed. The importer checks every method, each age model and the original loot pools. It can read a fixed age property, inherited wheat shapes or full-width per-age outlines. Custom harvesting, additional state, ambiguous references and missing produce stay in review. The project lock protects both saved age states and the seed binding on updates.

Look for `crops` in the release evidence. These blocks have no separate block item. Their seeds are among `items`, including food components when a seed is edible. The generated Rust handles planting, light and farmland checks, crowding, random growth, player and dispenser bone meal, and support loss. Loot still comes from the release table. The shared project trial checks planting and debit in Survival, rejects stone, tests a bone meal increment and maturity, reads both immature and mature loot and fires a dispenser. It checks the bounds of a harvest. It does not measure the distribution of bonus drops, mob interactions or third-party soil extensions.

An installed port keeps its own crop code. Run `port_suite.py --verify-installed` against the release and installed packages to exercise the same checks. Farmer's Delight also has a [dispenser and restart test](../tests/scenarios/farmersdelight-dispenser-crops.txt). The reader recognizes onions and cabbages. Rice support and trellised tomatoes still use their own rules.

## Generate composting and fuel rules

The project and pack suites read NeoForge's `compostables` and `furnace_fuels` item data maps. They attach the supported entries to the owning generated items and block items. See `item_maps` and `review` in the evidence and `compostables` and `fuels` in the summary. Villager-only behavior, conditional values, unregistered items and fuel times outside the saved furnace range need review.

The three-port furnace policy in [Create](../mods/create/maps-rules.json), [Crafts & Additions](../mods/createaddition/maps-rules.json) and [Alex's Caves](../mods/alexscaves/maps-rules.json) selects the actual fuel authority, not a shared number guessed from an item name. A direct NeoForge data map, a final registered item's constant Forge method (or a block item delegating with the same stack and recipe), and direct additive membership in the original Forge 47 vanilla wood tags are distinct sources. The last uses [1.20.1's furnace table](https://github.com/MCFireworkDev/MinecraftDeobfuscated-Mojang/blob/39cf080c749058613d9456c53ccdbe74111345ef/minecraft/src/net/minecraft/world/level/block/entity/AbstractFurnaceBlockEntity.java#L112-L174) via [Forge's vanilla fallback](https://github.com/MinecraftForge/MinecraftForge/blob/1.20.1/src/main/java/net/minecraftforge/common/ForgeHooks.java#L1042-L1060). It excludes nonflammable members. The compiled profiles describe the selected release's default membership, not arbitrary changes to item tags on a running server. Refuse unknown registration factories, conditional tags and unsupported values. `held_above_u16` and `admitted_above_u16` partition the exact reviewed fuels above 65,535 ticks. The latter requires full signed-Int native duration and persistence through 2,147,483,647; the importer never substitutes a smaller duration. Native measurements keep the old unsigned Short image for smaller fuels and read the exact Int for longer ones.

For a handwritten port, add a reviewed `maps-rules.json` as in [Farmer's Delight](../mods/farmersdelight/maps-rules.json). List standalone fuels in `item_fuels`. Block fuels must have block states in the release. Only list tags with known, complete membership in this installation. The reader expands direct entries from the release's own tag and applies removals after additions. A different pack may extend that tag. Review its contents again on changes.

```sh
python scripts/port_item_maps.py cache/FarmersDelight.jar --port mods/farmersdelight --scenario cache/item-maps.txt
```

Review the output, then use `--write` without the scenario argument to create `src/release_item_maps.rs`. Call the generated `start` and `register` functions when present, registering after all subjects. Merge `item_fuel(id)` into standalone item defaults under `minecraft:cooking_fuel` at registration. Use `fastnbt` for fuel components. Adopt the reviewed module with [`--modules --adopt maps`](#update-generated-modules-inside-a-handwritten-port) for updates. Removed or reclassified entries require review.

For a reviewed standalone item fuel registration, opt in with
`"native_item_fuel_defaults": true` to generate the exact native cooking-fuel
component and optional carrier-default NBT encoding. A known item returns its
existing signed Int burn time; an unknown item returns no patch, so each caller
keeps its own ordinary fallback or required-item refusal. The caller still
chooses the carrier and retains its other components. Block fuel and compost
registration stay unchanged.

The distinct port-only manifest mode
`--render-locked-native-item-fuel-defaults <manifest> --prior-commit <full-protected-commit>`
can render these wire helpers from exact protected prior item fuel operands,
with unchanged prior rule body, Rust output prefix and locked siblings.
Preview, write and no-change reports explicitly state `fresh_archive_verified:false`.
No new fuel value, archive qualification or behavior is inferred. Ordinary
generation from the verified original must reproduce the same bytes; compare
existing native component and carrier-default semantics.

Run the generated scenario against a fresh native build. It checks hopper debits, composter acceptance, guaranteed successes, furnace burn times and exclusions. A first item always raises an empty composter, so this cannot measure random success rates. The [Survival check](../tests/scenarios/farmersdelight-item-maps.txt) covers a player deposit and finishing a smelt across restart.

## Generate native items

In an English language file, repeated identical translations count once. Conflicting translations prevent generation of the affected item or block. Repeated comments and unrelated labels leave other registrations usable.

```sh
python scripts/port_native.py cache/demo.jar --json
python scripts/port_native.py cache/demo.jar --port mods/demo --init --description "Demo 1.2.3" --partial --write --scenario cache/items.txt --eat
python scripts/port_native.py cache/demo.jar --port mods/demo --partial --check
python scripts/port_native.py cache/new.jar --against cache/demo.jar --port mods/demo --partial --write
```

The JDK reader parses class files as data. It recognizes literal Forge and NeoForge registrations, including `registerItem` constructor references, Create Registrate builders and Puzzles Lib v3 item suppliers. It recovers IDs, English labels, model references, stack limits, vanilla rarity, fire resistance and simple food properties. It follows small ingredient helpers and property modifiers only when their bodies match supported operations. Import the release's item tags separately.

Some registries pass a resource ID through a helper or also put every item in creative groups. The reader follows static final resource IDs back to the literal namespace and path. It accepts a group helper when it forwards the name and supplier, stores the returned holder in a collection and returns that same holder. It also recognizes plain block items constructed from the registered block's name and holder. Group membership, custom item methods and events still need separate checks.

For food, the reader distinguishes older saturation multipliers from the absolute saturation and eating duration in 1.21 records. It recognizes single-serving bowl returns and literal vanilla status effects, including simple effect suppliers. Legacy `meat()` foods contribute to `minecraft/tags/item/meat.json`. Check this file alongside the generated module. The writer refuses to replace local edits. The Survival trial checks tag membership and bowl returns. It checks guaranteed effects that last at least 100 ticks and leaves chance-based behavior to the component tests.

For a food that naturally grants an effect which permits eating at full hunger, also test the effect and untouched food stack across an ordinary restart:

```powershell
python scripts/port_food_gate.py --mod farmersdelight --item farmersdelight:beef_stew --effect farmersdelight:nourishment --remainder minecraft:bowl --out cache/beef-stew-gate.txt
```

Run the generated scenario with the corresponding native package. It checks refusal without the effect, one successful use of the original stack at full hunger after restart, exact container return, and refusal again after removing the effect. It does not treat provider-gated use as an always-edible item default or prove expiry timing.

A literal `craftRemainder(Items.…)` on a supported factory registers a crafting remainder for a reviewed named vanilla item such as a bottle, bucket or stick. Plain items do not inherit an eating return from that property. The reviewed Farmer's Delight `ConsumableItem` also returns its crafting remainder after eating; the importer records that separately as `minecraft:use_remainder`. Unmapped legacy symbols, dynamic remainder suppliers and other item subclasses stay in review.

A named food-builder `usingConvertsTo(Items.…)` on a plain item sets only its use remainder. If the item declares a separate crafting remainder, both returns keep their source values. Conflicting conversions, unrecognized targets and food classes that override use completion stay in review.

An effect supplier may forward literal integer arguments through one same-class static helper to a supported effect constructor. Computed arguments, multiple helper calls and unknown effect holders remain in review. Farmer's Delight 1.3.4's `RABBIT_STEW_BUFF` demonstrates both shapes: the explicit Bowl conversion and the literal 6,000-tick Nourishment declaration. Reading that source field does not port its vanilla stew hook or install the effect provider.

The reader also follows short chains of static property factories and direct Farmer's Delight `ConsumableItem` constructors. With a known vanilla crafting container, it registers both the crafting remainder and the item returned after eating. The server probe checks the crafting API. For stackable meals the bot eats twice, checks the remaining meal and counts the returned containers after each use. Subclasses, custom tooltip requests, unsupported effects and unrecognized containers stay in review. Check the client tooltip and any interactions supplied by other mods separately.

The reader stops before conditional or repeated registration code and skips unfamiliar constructors, builder operations and effects. The counts cover recognized registrations only. Check the original source for other registries, generated IDs, events, mixins, configuration and interactions. A successful trial establishes only the behavior its assertions cover.

Use repeated `--select "demo:fruit_*"` patterns for reviewed item IDs. Mixed selections require explicit `--partial`. On an existing port, add `fastnbt`, declare `mod release_items;` and call `release_items::start()` and `release_items::register(registry)` from the corresponding hooks. Keep handwritten IDs out of the selection. `--init` does this wiring for a new crate. Maintain custom behavior outside `src/release_items.rs`. An update needs the previous JAR and the same selection. Edited modules and lost IDs stop the write. Check the release pin and asset rights separately. Client appearance, drop behavior, timings and custom handlers need their own checks.

## Generate living entities and test spawn eggs

```sh
python scripts/port_native.py cache/new.jar --entities --json
python scripts/port_native.py cache/new.jar --entities cache/entities.json --port mods/demo --init --description "Demo 1.0" --write --scenario cache/demo-eggs.txt
python scripts/port_native.py cache/new.jar --entities mods/demo/entity-rules.json --port mods/demo --check
```

The JDK reader follows a Forge or NeoForge entity registry through its constructor and the exact holder passed to the attribute creation event. Two creatures can use the same builder. The pack plan uses these identities to suggest goals and sounds even when a class name differs from the species ID. Review the unsupported entries and any custom constructor, events, superclass defaults, networking options and mixins. A `factory_review` row records a proven factory and a complete literal Java attribute builder with a source-only operand. It is not selectable for generation. The recorded values are arguments to the Java builder, not observed in-game values; computed, repeated or unknown operands do not produce a reviewed factory row.

Keep the carrier choices in a JSON map. See [Alex's Caves](../mods/alexscaves/entity-rules.json) for a shipping example. Omit `eyes` when the release provides an explicit eye height or inherits the standing default from a recognized vanilla parent. For a custom body, review the class and its ancestors before supplying an override. Include an egg only after checking its upstream binding. The generator verifies its label and model presence. Use `extra_attributes` only for reviewed carrier adjustments. They cannot replace an upstream value.

[Legendary Monsters](../mods/legendary-monsters/entity-rules.json) keeps an independent egg module for custom items and rarities. Regenerate both modules when moving a species between policies. For shared species `release_entities` registers fire immunity and `release_eggs` handles only the egg. Registering the same egg in both is an error.

```json
{
  "demo:songbird": {
    "class": "demo/entity/Finch",
    "carrier": "minecraft:parrot",
    "eyes": 0.4,
    "egg": "demo:songbird_spawn_egg"
  }
}
```

For an existing port omit `--init`, declare `mod release_entities;`, call `release_entities::require()?` at startup and `release_entities::register(registry)?` before registering AI. On updates add `--against cache/old.jar` to `--write`. An edited output, missing definition or changed constructor stops the update.

Run the generated scenario against the built package. Each species gets a separate pen. A dispenser uses its reviewed egg if present. Otherwise the host summons the registered species directly. Checks cover the logical ID, carrier, release attribute bases and declared fire immunity. Geometry, AI, natural spawning, custom actions and client visuals still need their own checks.

For installed ports, run `python scripts/port_batch.py cache/releases.json --verify-actions target/mods --entities`.
This joins `entity-rules.json` with the port's separate `egg-rules.json` where present.
Use `--select demo:owl` for a focused check. A changed release rechecks every selected
species. The report records the server, package and scenario hashes for each run.

## Generate spawn eggs for existing mobs

The importer follows literal Forge and NeoForge egg constructors to their entity holders.
It keeps the item ID even when the creature has a different name. Run a survey before
giving it the list of native mobs and their client carriers.

```sh
python scripts/port_native.py cache/new.jar --eggs --json
python scripts/port_native.py cache/new.jar --eggs mods/demo/egg-rules.json --port mods/demo --write --scenario cache/eggs.txt
python scripts/port_native.py cache/new.jar --eggs mods/demo/egg-rules.json --port mods/demo --check
```

Map each existing logical mob ID to a vanilla spawn egg, for example
`{"demo:songbird":"minecraft:parrot_spawn_egg"}`. See [Legendary Monsters](../mods/legendary-monsters/egg-rules.json).
Declare `mod release_eggs;`, call `release_eggs::require()?` at startup,
`release_eggs::register_items(registry)?` with other items, then
`release_eggs::bind(registry)?` after registering the creatures. Non-common
rarities require the port's `fastnbt` dependency. Bind each egg once. A port that
already registers eggs through `--entities` only needs the palette.

`--eggs --port mods/demo --write` without a policy generates just
`release-egg-colors.json`. This includes all recognized eggs, including those
waiting for a native mob. Both modes support `--against cache/old.jar` and
`--check`. Review renamed, removed and retargeted eggs separately. Custom
constructors, dynamic colors and conditional bindings require source review.
Test dispenser identity and fire immunity with the generated scenario. Exercise
player use, spawners, restart and any mod-specific placement policy separately.
The bot accepts an optional rarity after a slot or cursor expectation, for example
`bot expect slot 36 minecraft:silverfish_spawn_egg 1 rarity epic`.

The local asset scripts verify the palette against the release hash. For Alex's
Mobs supply the original 1.20.1 client to `pack-alexs-mobs.ps1 -LegacyClient`
or `stage-alexs-mobs-assets.py --legacy-client` to include the two tinted layers.
Keep game assets and packages containing them local.

## Read food predicates and temptation goals

```sh
python scripts/port_native.py cache/mod.jar --diets --json
python scripts/port_native.py cache/mod.jar --diets mods/demo/diet-rules.json --port mods/demo --write
python scripts/port_batch.py cache/mod.jar --port-dir mods/demo --modules --adopt diet --write
```

Review the `suggestions` map and keep only the roles used in native callbacks.
For example, `{"demo:finch":{"class":"demo/Finch","use":["food","tempt"]}}`
selects two independent rules. The class must match the registered entity factory.
An English label alone cannot authorize generation. A block immunity option can
identify a factory for this purpose while still requiring manual entity and placement work.

The reader follows an exact `ItemStack.is(TagKey)` test or a vanilla
`TemptGoal` ingredient through static final fields to the item registry,
namespace and literal path. It preserves alternative tags within one ingredient.
It also verifies direct item comparisons, short-circuit alternatives and a
vanilla `isTame()` guard on the complete predicate. The reader checks the
branch targets and refuses overrides or a path that bypasses the guard.
Other branches, mutable fields, unknown helpers and multiple temptation
goals need review. The report retains source hashes, descriptors,
operands and nested tag contributions, including absent providers.
`--plan --against` lists changed species under `diets.changed`, even when only
a nested tag in the release changed. External providers still need live checks.

Select `taming` for an unconditional wild-only branch at the start of
`mobInteract`. The importer checks the held item, consumption call, bounded
random draw, owner assignment, both entity events and the success return.
`taming_bound(kind, item)` gives the denominator of the one-in-N roll.
Check the rest of the interaction and any `consume_override` before wiring
it. For example, a Raycat also plays a sound. The importer records the
override's method and digest so a release update can flag changes.

Select `pickup` for a separate `canTargetItem(ItemStack)` tag test and
`pickup_heal` for an `onGetItem(ItemEntity)` that only heals a positive
constant amount. Either can be used independently. Check inherited behavior,
search range, timing, consumption and any additional actions in the native goal.
A pickup rule does not authorize hand feeding or taming. To change the selection,
keep a copy of the previous rules and use `--write --against cache/old.jar
--against-diets cache/old-diet-rules.json`. The old output must still match.

Use `src/release_diets.rs` from the existing callbacks. Unguarded tags are in
`food::for_kind`. Literal items and tame-only predicates use
`matches_food(kind, item, tamed)`, as in [Alex's Caves](../mods/alexscaves/src/pet_commands.rs).
Supply the actual tame state, including for another player's pet. Keep original goal order,
query current item tags at use time and retain special movement or taming guards.
Never pass a tag to the literal-item goal API. A food predicate alone says nothing
about whether an interaction consumes food or produces offspring. Exercise the
wrong food, both hands, switching players, cooldown, reload and the actual feeding
action separately. Adopt the reviewed module only after wiring and testing it.

### Check adult feeding in Survival

Run `--verify-mobs` against the packaged mod. Its drafts directory includes
`diet-rules.json` and, where the probe found a carrier and an unconditional
food example, `diet-checks.json`. A nested vanilla tag can supply examples
from the target game's datapack. Release additions count alongside those
examples. A replacement or conditional tag requires review. The server
checks the actual tag with the positive and negative items.

By default an adult spends one item to enter love mode. If the first food
befriends the animal, add `"feed_twice": true`. For a species that eats but
only enters love mode with a disguised player, use `"helmet": "demo:mask"`
instead. Both checks spend one item without entering love mode, then feed
the same animal again. The helmet goes on between interactions.
For a tame-only predicate the scenario first feeds a wild adult, checks that
it stays out of love mode, then sets a different owner's UUID and repeats.
This checks the gate independently of the species' taming mechanic.
When the same item tames and feeds, the first interaction must spend one
item without entering love mode. For a separate taming item and an
unconditional diet the test feeds first, clears love mode and tries the
treat. These checks cover consumption and ordering. Exercise successful
ownership and commands separately, as in the [pet scenario](../tests/scenarios/alexscaves-pet-commands.txt).
Remove cases that also need healing, private tame state or other setup. Use an unrelated
carrier food for the negative example where possible. Some items have
separate uses, such as wheat gaining the trust of a rhinoceros.

Keep the selected checks beside the rules, as in [Alex's Mobs](../mods/alexs-mobs/diet-checks.json).

```sh
python scripts/port_batch.py cache/mod.jar --port-dir mods/demo --verify-actions target/mods --diets
python scripts/port_batch.py cache/mod.jar --port-dir mods/demo --verify-actions target/mods --diets --select demo:finch
python scripts/port_native.py cache/mod.jar --port mods/demo --diets mods/demo/diet-rules.json --select demo:finch --client-scenario cache/finch.txt
```

One server arena per package checks logical identity, live tag membership,
the negative control, love mode and exact inventory counts. The report lists
selected food predicates without an adult check. Use `--against` to narrow a
release update to changed predicates, resources and species classes. An explicit
`--select` overrides that filter. Run the whole selection after changing the
engine, the native implementation or an external tag provider.

Use `--scenario` to save the server script or `--client-scenario` to exercise
real clicks and capture the result with the client harness. Both use stationary
adults in a dry arena. Use separate checks for moving targets, offspring and
species with special environments.

## Generate aquatic travel and check swimming

```sh
python scripts/port_native.py cache/mod.jar --motion --json
python scripts/port_native.py cache/mod.jar --motion mods/demo/motion-rules.json --port mods/demo --write
python scripts/port_batch.py cache/mod.jar --port-dir mods/demo --modules --adopt motion --write
python scripts/port_batch.py cache/mod.jar --port-dir mods/demo --verify-actions target/mods --motion
```

Review `motion.species` in a pack plan or the standalone report. A candidate
has an exact conditional travel method and an unambiguous controller assignment.
Compare the actual controller with the native aquatic controller. Check its water
buoyancy, steering, special cases and default yaw. Bind its class digest and
select the verified species as in [Alex's Mobs](../mods/alexs-mobs/motion-rules.json).
The importer checks every constructor and the branch targets, drag, collision
step, idle sink and fallback. It refuses changed controller code, extra actions
and dynamic controller replacements. Review other tick effects and navigation
separately. The helper digest only covers that class.

If the controller matches but the travel method does extra work, keep the
method in handwritten Rust. Set the species entry to an object with `bind`
(the entity class), `sha256` (its class digest) and `rust` (the callback
path). Review the full method and its dependencies first. The importer still
checks the controller assignment and its digest. A changed entity class
stops generation until you review the callback. All species in the library
use a single registered travel callback, which dispatches to each profile.

Require mob physics, lifecycle, entity movement, water contact and
`mob_ai::require_aquatic_steering()?`. Include `mod release_motion;` and call
`release_motion::register(reg, travel_override)?` after registering the species.
This sets up the controller before any goals run on spawn or reload. Remove
the old first-tick installation. Call `release_motion::travel(world, kind, mob, input)`
from that callback. Returning false leaves movement to the carrier. For a clean
update use `--write --against cache/old.jar` with the original selection, adding
`--against-motion cache/old-motion-rules.json` when the selection changed.

The action check uses the single known egg through a dispenser, or a direct
registered summon if no egg was found.
It sets movement speed to zero to isolate one tick of buoyancy, drag and sinking
in water and, where supported, lava. A reviewed extra vertical multiplier in the
entity tick needs a class digest in [motion-checks.json](../mods/alexs-mobs/motion-checks.json).
For a handwritten callback, supply the same class digest and the expected
vertical `drag` and idle `sink` in that file for the water check. Test other
branches separately. The report lists species missing a check or with ambiguous
spawn eggs. Use `--select demo:fish` for one
species or `--against cache/old.jar` for changed species and controllers. Run
separate pursuit, obstacle and reload checks with normal steering enabled.

## Generate native mob goals

Use `moddedmc goals demo:river_fish` in the server console to inspect up to 16 loaded
members of one registered species in the Overworld. Each line gives the entity ID,
block position, last move-control target, whether the control still wants that
target, running goals, ground contact and navigation status. The navigator's
destination may be many waypoints away from the current move-control target.
It reads `none` when idle or before the path has a target.
If a generated distance check times out, the importer asks for the species
snapshot before stopping the server. This can show a running lure goal on
an airborne mob whose ground navigator never started. `running` includes common native goals
and `custom:<key>` for callbacks that expose a debug key. An empty list does
not prove that a goal is absent. The selector may be idle or the goal may have
no diagnostic name. Use a controlled setup and check the gameplay outcome as
well. The [water search scenario](../tests/scenarios/host-find-water.txt) checks
both the steering target and actual movement.

```sh
python scripts/port_batch.py cache/releases.json --goals
python scripts/port_native.py cache/new.jar --goals --json
python scripts/port_native.py cache/new.jar --goals mods/demo/goal-rules.json --port mods/demo --write
python scripts/port_native.py cache/new.jar --goals mods/demo/goal-rules.json --port mods/demo --check
python scripts/port_batch.py cache/new.jar --port-dir mods/demo --verify-actions target/mods --movement
python scripts/port_native.py cache/new.jar --goals mods/demo/goal-rules.json --port mods/demo --client-scenario cache/fox.txt --select demo:fox
```

The batch survey counts direct registrations, reports unsupported constructors and compares goal methods for release pairs. A JDK 25+ reads the class files without loading the mod. The single-release JSON includes `classes` with selector, priority, constructor and either an SDK operation or a reason to review it. The reader handles straight-line `registerGoals` and `m_8099_` methods. Branches, exception handlers, unrecognized subclasses, predicates and nonliteral arguments need review. An absent method may be inherited or use another mapping.

An older `TryFindWaterGoal(this)` and a 26.3 `TryFindLiquidGoal(this, FluidTags.WATER)` both use the native water search. Other fluid tags need review. The goal sets a movement target once, without reserving movement controls or starting navigation. The [host fixture](../tests/scenarios/host-find-water.txt) checks scan order, range and reload. Check the carrier before replacing its goals. For example, a dolphin can also supply breathing and its own fluid search.

Use `--movement` on a built package to check reviewed species with temptation, juvenile escape, parent following, water search or linked adapter checks. The water check summons each grounded species beside a pool, advances one tick and checks the running goal and exact requested position. It cannot establish that a stranded fish will reach the pool. Use `--motion` separately for swimming physics. A changed release rechecks all selected movement cases because helpers outside the registration method can affect them. Use `--select 'namespace:species'` for a focused run.

Use a host with registered mob commands. Feeding, breeding, movement and sound scenarios summon the registered species directly, for example `summon demo:owl ~ ~ ~ {NoAI:1b}`. This applies its attributes and geometry. The selector `@e[type=demo:owl]` finds members of that species across reloads. The bot still checks the carrier sent to the client. Keep dispenser checks for behaviors that depend on spawn eggs.

The goal policy can generate a server `--scenario` or a real `--client-scenario`
for an existing port. The client check covers temptation only. It tries every
selected food in Survival, alternating hands, and checks the logical species
and carrier seen by the companion. Animals that tolerate a sudden turn must
also follow the player back. Use a fresh output path. Selection filters apply
to checks only and cannot narrow a module write.

A direct `PanicGoal` subclass that only captures the animal and tests `animal.isBaby() && super.canUse()` can use `BABY_ESCAPE_DANGER`. Select the full internal class name from `suggestions` so an update must still match the same class. The reader checks both branches, the field, the speed passed to the parent and the absence of a custom age test. Extra overrides require review. The generated movement check exercises a juvenile after damage. The [host fixture](../tests/scenarios/host-juvenile-escape.txt) isolates the adult boundary after reload.

For `TemptGoal`, the reader accepts a literal `Ingredient.of(ItemLike...)` containing recognized vanilla items, direct deferred item registrations and paired block and item registrations with the same key. A tag, unknown field, mutable holder or custom predicate leaves the whole goal for review. The host combines all options for one priority, speed and scare flag. The importer rejects separate goals that the host would accidentally combine.

Append `--scenario cache/lures.txt` to a generation command to write a Survival check for each item. It verifies the inventory slot, summons the logical species and tests movement. Unless the release allows scaring, the player moves again and the mob must follow. Supply a `"carrier"` such as `"minecraft:wolf"` for the real-client bounds check. Test custom movement and rejection of the wrong item separately. See [the tree star restart check](../tests/client/alexscaves-tree-star-follow.txt).

For `NearestAttackableTargetGoal`, the importer accepts exact player, iron golem, snow golem and husk classes with literal visibility and reachability flags. It preserves the vanilla default interval of 10 or an explicit interval from 0 to 65535. An explicit predicate must be null. Logical mobs using these carriers are excluded. A `RandomStrollGoal` with a positive literal interval uses the timed SDK too.

For `FollowParentGoal`, the release supplies priority and speed. Set the species' `"carrier"` and use `--scenario cache/families.txt` to exercise the generated goal. A baby must walk past the choice of a closer adult of the carrier species and approach its own species. The check saves, restarts and repeats in the opposite direction. It uses a dry arena for land animals. Verify swimming, flight or custom movement separately.

Start with entries from `suggestions` whose class and entity label match. Check the actual species ID, selectors, superclass, mixins and any existing Rust registrations. Keep only the goals the port should own in a small JSON file.

```json
{
  "demo:river_fish": {
    "class": "example/entity/RiverFishEntity",
    "goals": ["RandomSwimmingGoal", "LookAtPlayerGoal", "target/HurtByTargetGoal"]
  }
}
```

List the selected constructor names in release order, including repeated registrations. Generation requires every occurrence of each selected constructor to match. It rejects changes to that sequence and equal-priority goals that the host would install in a different order. For `BreedGoal` check the carrier's growth and offspring behavior. Add `"carrier_breeding": true` only if the port uses the SDK's separate carrier age and breeding state. Implement feeding and offspring rules in the port.

The `controllers` report covers the same species. A direct water navigation factory can be selected with `"navigator": "WaterBoundPathNavigation"`. For a literal vanilla smooth swimming controller, select `"move_control": "SmoothSwimmingMoveControl"`. Both keys sit beside `goals`. The importer reads the turn limits, water and land speed multipliers and gravity flag. It leaves custom navigation, conditional assignments and conflicting constructors for review. Check inherited controllers and later changes in other classes before accepting a suggestion. A changed or missing selection stops regeneration.

For a shared direct subclass of `WaterBoundPathNavigation`, `--plan --goal-adapters`
groups exact factories under `selector: navigator`. Review the helper's node
evaluator, stability check, water penalty and waypoint rules. Copy its draft
into `goal-adapters.json` with a reviewed `navigator` value of `Swimming`,
`BreachingSwimmer` or `AmphibiousSwimmer`. See [Alex's Mobs](../mods/alexs-mobs/goal-adapters.json).
A changed helper digest, conditional factory, dynamic replacement or duplicate
profile stops generation. An anonymous subclass can change destination rules
and needs its own review.

For a custom goal with a `binding` in the report, implement `mob_ai::StatefulGoal` in the port. Check the constructor, initial fields and each phase against the release. In the `goals` list, put an object in place of the constructor name. Copy the full JVM class name from `constructor` to `bind`, the class digest from `binding.sha256` to `sha256` and set `rust` to the type path, for example `crate::aquatic::FindWater`. The generator reads priority, selector, control flags and tick cadence. It accepts direct subclasses with simple owner arguments and constant flags. It never infers the custom goal's behavior from the class name.

The class digest binds the reviewed Rust behavior to the exact Java class. A changed class prevents generation until you check the changes and update its digest. Recheck the parent entity, called helpers and mixins separately. With `--against`, the old class reconstructs the expected existing Rust file. A changed type path or list of selected constructors needs a manual migration.

### Share a custom goal across species

List helpers shared by several species, then select one by its Java name or a species ID.

```sh
python scripts/port_batch.py cache/releases.json --plan --goal-adapters
python scripts/port_batch.py cache/releases.json --plan --goal-adapters --select '*AnimalAISwimBottom' --json
```

The compact report keeps the release hash, all callers of each match, their priorities
and operands, and any outstanding plan drift. The `draft` is a starting point for one
entry in `goal-adapters.json`. Check its species against the port, then supply the
reviewed Rust implementation and controls. The report groups varying numeric literals
by overload and selector. Its ranges are observed extremes. Review which combinations
are safe before accepting them. Non-numeric arguments must match exactly.
Callers with ambiguous identities or repeated uses of the helper need individual review.

Read `families` from `--goals --json` or `goals.families` from the batch plan.
Each group lists callers and priorities for one helper, selector, constructor
descriptor and sequence of literal operands. Check the helper, inherited
controls, tick cadence and called methods once. Implement the shared
`StatefulGoal` in Rust. A group alone supplies no behavior.

Put the reviewed groups in a JSON array in `goal-adapters.json` beside
`goal-rules.json`. Copy `bind`, `sha256`, `descriptor` and `arguments` from
each group. Copy `parents` when present to pin inherited behavior from the
same release. `THIS` means the enclosing mob is passed again to the constructor.
Add the `rust` type path, `controls` array and an explicit
`species` list of IDs already in the goal rules. Include `REDUCED_TICK`
for alternate ticks and `TARGET` for the target selector. Leave these
constructors out of the individual goal lists. The generator inserts them
in release order, including when the ordinary list is empty.

For a helper whose numeric parameters vary by species, replace `arguments`
with `ranges`. Give each literal an inclusive minimum and maximum in
constructor order. For example, [Alex's Mobs](../mods/alexs-mobs/goal-adapters.json)
shares one walking goal with different intervals, speeds and search radii.
The generator adds `Self::release_parameters(kind)` on the Rust goal type.
It returns a typed tuple for the selected species. Only literal Java
`int`, `float` and `double` operands within the reviewed limits qualify.
For an anonymous subclass, the reader checks the enclosing instance before
matching numeric arguments. Keep both the subclass and parent hashes.
Review parameter changes in the generated diff when updating the release.

Some helpers ask the mob for a range or permission to act. The adapter draft
lists direct no-argument interface calls in `dispatch`, with exact signatures
and callers under each species. Check that the receiver is the registered
mob. Only direct, literal boolean or integer returns qualify automatically.
Review the integer bounds and the order of the new tuple fields. For a
state-dependent boolean, add a `callbacks` entry keyed by species with the
reviewed owner class `sha256` and a `rust` function path. The generated
parameters point at that function. The Rust implementation stays outside
generated files. A changed callback owner requires another review, as do
inherited methods and dynamic integers. Inspect changes to other classes
used by callbacks separately.

For a shared movement test, set `"check": "bottom-swimming"` on the
adapter or add another [local template](../scripts/port_goals/bottom-swimming.txt.in).
If a test applies only to some species, use a map such as
`"check": {"alexsmobs:murmur": "leave-water"}`. A species absent from this
map has no test from this adapter. Exercise conditional cases separately.
Both `--movement` and `--goals ... --scenario` run the setup once and expand
the lines between `# @each` and `# @end` for each selected species. Use
`{{kind}}` for its ID, `{{pattern}}` in a regular expression and `{{goal}}`
for the native goal key derived from the reviewed class. Use `{{egg}}` for a
single identified release egg. A template can prefix egg-only lines with
`# @egg ` and the alternative registered summon with `# @summon `.
This fallback requires a scanned release with no identified egg for that
species. Multiple eggs still require review. Both paths use the registered
attributes and geometry.

Changing the helper bytes, fixed arguments, overload, selector or number of calls
stops regeneration for that binding. New species need review. The goal
module lock includes both files. Check the generated diff and play the
affected scenarios before adopting the revised goal module. The plan counts
reviewed bindings separately from automatically translated goals.

Call `release_goals::require()?` at startup and `release_goals::register(registry, kind)?` for each selected species after adding it to the registry. By default this adds goals to the existing selectors. For species that must clear the entire carrier AI, review the removed goals and set `"replace_carrier_goals": true`. Register those species together with one `release_goals::register_replacements(registry)?` call after registering their items and species. Skip the individual calls for that group.

Check missing goals, priority ties with custom code, navigation, spawning and reloading in live gameplay. Before editing either goal policy, save `goal-rules.json` and the previous `goal-adapters.json` (if present) together in a fresh directory such as `cache/old-goals/`. Keep the adapter filename unchanged. Add `--against cache/old.jar --against-goals cache/old-goals/goal-rules.json` to `--write`. The importer looks for the old adapters beside the old rules and verifies the existing generated file before changing it.

### Check births and persistence

Use `--plan --json` to inspect `breeding.species`. The importer joins vanilla `BreedGoal` calls to the registered entity class, exact offspring method and registry holder. A direct return of the same registered type qualifies for a draft. A null return, a different holder, inherited behavior or custom initialization stays out of the breeding draft. The same class can serve two different species. Always compare the holder.

`--verify-mobs` adds the observed carrier to the goal draft even when pose-dependent geometry needs review. A bat, cod, frog or parrot needs `"carrier_breeding": true` for logical age and growth. Check other carriers against the target engine when upgrading. Keep every occurrence of `BreedGoal` in release order. A second identical search with strictly lower priority uses the first goal. Other duplicates require review.

For an existing port, select only reviewed goals in `goal-rules.json`. Keep custom initialization in the port's `on_bred` callback. After rebuilding the native package, run the following checks.

```sh
python scripts/port_batch.py cache/new.jar --port-dir mods/demo --verify-actions target/mods --breeding
python scripts/port_batch.py cache/new.jar --port-dir mods/demo --verify-actions target/mods --breeding --select demo:bird
python scripts/port_batch.py cache/new.jar --port-dir mods/demo --verify-actions target/mods --breeding --against cache/old.jar
```

Each run tests up to 64 pairs together. Adults start in contact and in love. The test requires two parents leaving love mode, one same-species baby and a juvenile after a server restart. A `review` factory with a manually selected goal tests the port's promise of a same-species birth. Its variant, inheritance or other custom behavior still needs separate evidence. Check feeding with `--diets` and test mate pursuit and special conditions separately. The [Seal client scenario](../tests/client/alexs-mobs-seal-pup.txt) covers both Survival interactions and the birth.

## Generate mob sounds and playback checks

```sh
python scripts/port_native.py cache/release.jar --mob-sounds --json
python scripts/port_native.py cache/release.jar --port mods/demo --mob-sounds mods/demo/sound-rules.json --write --scenario cache/voices.txt
python scripts/port_native.py cache/release.jar --port mods/demo --mob-sounds mods/demo/sound-rules.json --client-scenario cache/playback.txt
```

The planner and JDK 25+ reader follow straight-line overrides through a Forge or NeoForge registry helper and its sound supplier. They check the namespace, path, sound event and presence of local OGG entries. Conditional events, inherited behavior, external files, alternate pitch or timing and custom volume logic need review. A label match suggests a class. Check each ID, carrier and any existing sound registrations before accepting it.

```json
{
  "demo:owl": {"class":"example/OwlEntity", "events":["hurt","death"], "carrier":"minecraft:parrot"}
}
```

Include `volume` when the getter supplies a literal. Unselected events retain carrier behavior. A selected null getter mutes that event. At startup call `moddedmc_api::effects::require()?.require_mob_sound_profile()?`. Call `release_sounds::register(registry)?` after registering the mobs. A species can have one profile. Use `--check` for drift and `--against cache/old.jar --write` for safe regeneration.

The importer adds selected sound keys to each namespace's `moddedmc/local_sounds.json` and keeps existing entries. It never copies recordings. Set `"catalog_only":true` for a species whose Rust code already sets up its sounds. The planner also reports missing catalog entries.

Supply the local release through `MODDEDMC_ASSET_JARS` and run the server or client harness with the built package. The bot checks which hurt and death keys reach a nearby player. The real client checks playback. Verify ambient timing, silent cases, volume, special immunities and variants separately.

## Generate native biome spawns

The spawn inspection report (`--spawns --json`) lists `pool_tag_sources` when a literal Forge or NeoForge spawn modifier references a biome tag packaged in the same namespace. Each entry keeps both resource fingerprints and the explicit mob IDs and counts. Tag members remain direct declarations: an optional entry, nested tag or duplicate is not expanded or counted as a live biome. The MoAnimals release spells its raccoon registry ID `moanimals:racoon`; the report uses that actual ID, not the filename. A selector reference does not prove the mob can spawn, its environment predicate, tag resolution or data-pack priority, so these rows do not enable native generation.

Start with `python scripts/port_native.py cache/sample.jar --spawns --json`.
The reader joins Forge and NeoForge spawn events to the registered entity
holder, predicate and biome data. It understands vanilla monster darkness,
some literal random rolls and water checks with a strict sea-level offset.
It also reads unconditional `add_spawns` modifiers with explicit biome IDs and
a known entity category. Check `placements` for the method descriptors, source
hashes and recognized operands. Check `review` and `unresolved` before selecting.

Select a supported species with `"from_release": true` in `spawn-rules.json`.
This rechecks the predicate on each release. Unrecognized bytecode stops
generation. For a manually reviewed habitat, spell out its checks instead.

```json
{
  "sample:monster": { "from_release": true },
  "sample:eel": {
    "location": "in_water", "carrier_rules": false,
    "fluid_tag": "minecraft:water", "below_sea_level": 30
  }
}
```

```sh
python scripts/port_native.py cache/sample.jar --spawns mods/sample/spawn-rules.json --json
python scripts/port_native.py cache/sample.jar --spawns mods/sample/spawn-rules.json --port mods/sample --write
python scripts/port_native.py cache/sample.jar --spawns mods/sample/spawn-rules.json --port mods/sample --check
```

The rules select exact species. Set `location` to `in_water`, `in_lava`,
`on_ground`, `on_ground_default_mob` or `unrestricted`. Set `carrier_rules`
to true only when the native carrier's own checks should also run. Optional
conditions combine with AND. Use `fluid_tag` or an explicit `fluids` list
including any allowed flowing IDs. `below_sea_level` is a strict depth
threshold, `no_sky` rules out visible sky, and `full_water` requires the
water tag and at least eight units of water in the cell.

The writer owns only `src/release_spawns.rs`. Declare the module, call
`release_spawns::require(content)` on startup, then call
`release_spawns::register(registry, spawn_rule)` after the mob definitions.
The host shares one spawn callback per mod. Dispatch these species to
`release_spawns::allows(world, spawn)` there. Keep other rules and behavior
in handwritten modules. Use `--write --against cache/previous.jar` on updates.
If the selection changes, also pass `--against-spawns cache/old-rules.json`.
Local changes, disappeared entries, selected spawn costs, custom categories,
conditions and ambiguous data stop regeneration.

The pack plan compares the selected module and reports candidate species.
Review event wiring, other modifiers, spawn caps, creature generation
probability, AI and spawn effects separately. In particular, the carrier's
goals may be wrong for a new species. Check suitable and unsuitable habitats
and restart, as in [Magnetic Caves](../tests/scenarios/alexscaves-magnetic-spawns.txt)
and [Chorusling](../tests/scenarios/legendary-monsters-natural-chorusling.txt).

## Check generated terrain across restart

Use `--plan --json` to find placed IDs in `worldgen`. The scan follows local configured references, both registry folder names and inline definitions. It reports placement steps, candidate block states and unsupported providers. It recognizes ores, single-block replacements, simple blocks and supported [plant patches](#import-plant-patches-into-native-biomes).

```powershell
python scripts/port_batch.py cache/port-jars/alexscaves-2.0.2.jar --port-dir mods/alexscaves --verify-worldgen target/mods --sample alexscaves:radrock_uranium_ore 2512 -32 2224 --sample alexscaves:flytrap 6080 16 -4592
python scripts/port_batch.py "cache/port-jars/legendary_monsters-2.2.4 MC 1.21.1.jar" --port-dir mods/legendary-monsters --verify-worldgen target/mods --dimension minecraft:the_end --sample legendary_monsters:enderitium_ore_placed -32 32 -32
```

Each `--sample PLACED_ID X Y Z` scans a 32-block cube from its minimum corner on seed 12345 by default. Use up to 16 samples per dimension and `--seed` to replay another world. The probe reads fresh chunks, saves and restarts, then compares the positions and full states of every matching block. An empty sample fails. See `results.json` for counts, hashes and the first match. This checks presence and persistence. Another generator can place the same block. Verify attribution, frequency, biome rules and exclusions separately.

## Import underground ores

`port_batch.py --plan` traces NeoForge underground ore modifiers through placed/configured features. Reports give source/native paths, output IDs, local status, absolute `heights` or `height_anchor: "above_bottom"` with `height_offsets`. Unsupported selectors, placements or configs need review.

For a native port with the output blocks already registered, inspect a selected group first.

```sh
python scripts/port_ores.py cache/release.jar --port mods/legendary-monsters --select "legendary_monsters/neoforge/biome_modifier/add_*.json" --json
```

Add `--write` to install the group or `--check` to fail on pending files or review entries. For an update, include `--against cache/previous.jar`. The importer checks all three files even if the modifier did not change. It writes configured features under `worldgen/feature`, the engine's name for the registry. A conflicting local edit, missing link, retired addition or changed output stops the selected group. No file is deleted.

Placements need count/rarity, in-square spread, absolute constant or uniform/trapezoid same-anchor heights (absolute or above-bottom offsets -32000..32000), and biome filter. Use `--placement-filter create:config_filter` only for the registered native filter; staged filter stays unchanged. Review native IDs, substrates/tags, mod overrides and enabling config.

Test fresh chunks on a fixed seed. Check the target and a different dimension, then save and reload. The [End ore scenario](../tests/scenarios/legendary-monsters-end-ores.txt) compares each deposit's positions across restart. Existing generated chunks keep their terrain.

## Import plant patches into native biomes

Use the named placed features in the plan. Preview their states first.
For a supported group, print a draft and review the block classes before
putting it in the port. Example commands for [Alex's Caves](../mods/alexscaves/patch-rules.json)
use the 2.0.2 JAR.

```sh
python scripts/port_patches.py cache/caves.jar
python scripts/port_patches.py cache/caves.jar --draft alexscaves:underweed alexscaves:forlorn_hollows_brown_mushroom alexscaves:flytrap --watch com/github/alexmodguy/alexscaves/server/block/CavePlantBlock.class --watch com/github/alexmodguy/alexscaves/server/block/FlytrapBlock.class
python scripts/port_patches.py cache/caves.jar --port mods/alexscaves --check
python scripts/port_patches.py cache/new.jar --port mods/alexscaves --against cache/caves.jar
```

Fill the blank `supports` entries in `patch-rules.json` for each reviewed
single-block state. Use `sturdy_up` for a full top face below, `bush` for the
dirt tag or farmland and `native` only for a vanilla block with a verified
engine survival check. Check extra replacement blocks such as light columns.
Pin the registry and supporting classes with repeated `--watch` arguments.
The importer preserves the state draw before checking support. Multi-block
plants and custom placement code need separate handling.

Review the preview before using `--write`. The importer derives feature files,
normalizes old uniform counts and inserts only selected IDs into the original
steps of existing native biomes. It preserves the native order of other features.
An ambiguous insertion, conflicting state, changed watched class or edited output
blocks the group. For updates use `--against` with the previous release.
Existing terrain stays unchanged. Run [fresh chunk and restart checks](../tests/scenarios/alexscaves-biome-patches.txt)
on a fixed seed. Check the biome, support and state, then break a support and
verify persistence.

## Trace Jigsaw structures and stage local templates

Use the structure inventory in `port_batch.py --plan` to choose a release. For a full scan, the JDK 25+ reader follows references in raw and gzip NBT without loading any mod classes. Keep the engine submodule available so the scan can check references to built-in resources.

```sh
python scripts/port_structures.py cache/release.jar --json
python scripts/port_structures.py cache/release.jar --report cache/before-minecraft-update.json
python scripts/port_structures.py cache/release.jar --against-report cache/before-minecraft-update.json --json
python scripts/port_structures.py cache/release.jar --against cache/old.jar --select "example/worldgen/structure_set/town.json" --json
python scripts/port_structures.py cache/release.jar --select "example/worldgen/structure_set/town.json" --stage cache/town.zip
python scripts/port_structures.py cache/release.jar --select "example/worldgen/structure_set/town.json" --check cache/town.zip
```

Each structure set lists its reachable definitions and templates. Look for `review` on the set and `changed` or `retired` on updates. This includes secondary pools named only inside a template, processor lists, required biome tags and loot tables. Local JSON comparisons ignore formatting. NBT comparisons use the original bytes. Before changing Minecraft versions, save a report. Repeat the same selection with `--against-report` afterwards. Each set's `engine_changed` lists direct built-in resources added, removed or changed since the snapshot. Both scans of `--against` use the current engine. Check palette blocks and placed entities against the native registrations separately.

Staging writes a new local resource ZIP. Without `--port` it contains the selected JSON and templates. It has no mod library or pack metadata. With `--port` the reviewed native JSON selects the original NBT and only templates go into the ZIP. Package these with `pack-mod.ps1 -AssetPack ... -IncludeStructureTemplates`. Check the resulting package using the same `--port` and release. The check includes both the port's JSON and the release templates. With `--port --against` both scans use today's native definitions. Compare the original archives separately to catch changes in upstream JSON.

The Alex's Caves Magnetic and Toxic ruins are configured **features**, not structure-set roots. Their checked-in `worldgen/feature` definitions name the local 2.0.2 templates. Stage the matching `data/alexscaves/structures/*.nbt` members from an owner's release JAR under the modern singular `data/alexscaves/structure/` paths, and pass that local ZIP to `pack-mod.ps1 -Crate alexscaves -AssetPack ... -IncludeStructureTemplates`. Keep the original NBT out of Git. In Magnetic Ruins the missing `magnetic_ruins_4` slot remains in the selection without a substitute. A missing or unrecognized template is not replaced with a guessed layout.

Gingerbread Town uses the same local-template packaging as the ruins. Stage exactly
`gingerbread_town_center.nbt` and `gingerbread_house_0.nbt` through
`gingerbread_house_9.nbt` from Alex’s Caves 2.0.2 under
`data/alexscaves/structure/` in the local asset ZIP. The Rust graph, structure
placement and translated loot table ship without these eleven NBT assets.
If a required template is missing or rejected, Town generation does not guess
a building or produce empty loot. The natural Town scenarios use this local
package; merely setting `MODDEDMC_ASSET_JARS` supplies client art, not these
server datapack entries.

Custom placement and generation, dynamic pool aliases, overridden biome or placed feature definitions and unavailable files stop staging for the affected set. A resource check cannot establish placement, valid block states, mob behavior, loot rolls or persistence. Test these in a fresh world. Respect the source licenses and keep restricted files and derived packages out of Git and public builds.

For Legendary Monsters, supply the original 2.2.4 NeoForge release and the original 1.21.1 client JAR. The wrapper stages the licensed local resources and the templates used by the native definitions together.

```powershell
scripts/pack-legendary-monsters-release.ps1 -ReleaseJar cache/release.jar -ClientJar cache/client.jar -OutDir cache/local
python scripts/port_structures.py cache/release.jar --port mods/legendary-monsters --check cache/local/legendary-monsters.mmc
```

Use seed 4267 for [Overworld, Nether and End encounters](../tests/scenarios/legendary-monsters-encounter-structures.txt), [Cloudy Temple](../tests/scenarios/legendary-monsters-cloudy-temple-mobs.txt) and [chest loot](../tests/scenarios/legendary-monsters-loot-catalog.txt). Keep Collapsed Kingdom and Space Station separate. Both use the release's own Jigsaw generator.

## Maintain related block variants

When several blocks share one Rust implementation, record the audited naming rules once. For example, Quark's ordinary and trapped Lootr chests use the same material names and separate textures, tags and source blocks.

```powershell
python scripts/port_family.py cache/new.jar --rules mods/lootr/quark-chests.json --port mods/quark --table mods/lootr/src/quark_chests.rs.in --against cache/old.jar --check --template mods/lootr/tests/fixtures/quark-conversion.txt.in --scenario cache/check-chests.txt
```

The reader matches each `block` wildcard against release blockstates. It requires all related variants for each key, their source blocks, item models, English names and declared sprites. It generates a Rust slice for `include!`, optional cross-mod tag entries and local asset references. Textures stay in the local JAR. The report compares block IDs, labels, source mappings, models, states and sprite hashes. Review Java changes separately with `port_jar.py`. A matching ID alone says nothing about its behavior.

Omit `--check` to preview pending changes. Use `--write` on a reviewed definition to create missing files or update clean generated copies from `--against`. Existing manifest entries are kept. A retired block, unpaired family or edited table needs review. The optional scenario uses a trusted local template and repeats its `# @each` through `# @end` body for each pair. Only validated IDs, keys and a one-based index are substituted. Run the resulting scenario with the corresponding native packages on a disposable world.

## Generate building blocks

Use a checkout with `engine/pumpkin` populated. Block defaults, map colors and sounds come from its vanilla data. The reader follows Forge and NeoForge registrations for ordinary cubes, rotated pillars, slabs, stairs and walls. It accepts supported `ofFullCopy` chains and explicit materials with a known map color, strength and instrument. A model shared by several axes does not remove their placement behavior.

When the block reader reports an unresolved or weighted model, audit the exact local release without generating anything. Pass one or more explicit block IDs:

```sh
python scripts/port_model_variants.py cache/create-1.21.1-6.0.10.jar create:asurine create:limestone
```

The JSON keeps each selector's ordered model choices, default or declared weights, rotations and UV locks. Multiple choices are marked weighted-review-only. Missing or malformed requested blockstates fail rather than producing partial output. This check does not establish native placement, runtime model selection, connected textures, or rendered parity; normal block generation still refuses weighted model lists.

For NeoForge helpers that register a block and its item together, the reader follows comparisons between known, distinct final block fields. It requires a plain block item on the matching branch. A slab or wall can copy a known cube's material even when that cube needs a custom item. Check separate hooks such as fire spread and stripping, which constructors alone cannot establish.

`port_blocks.py RELEASE.jar --simple-terrain SHA256 --check TAG.json` emits optional
camp-terrain members from exact base `Block` or `GrassBlock` factories. The reader
also follows a real Registrate block holder and direct properties constructor;
the item factory is deliberately independent. Only proven tag/item-model
builder transforms and typed data-generation callbacks can be traversed. An
add-on that calls the core Create transform implementation can pass
`--registrate-provider CREATE.jar SHA256` for the explicitly pinned sibling JAR.
Unknown transforms, multiple candidates and subclasses are not published. The
Backpack camp still refuses an accessible-looking surface with a native block
entity or inventory; a release class identity alone cannot grant that bypass.
Use `--entityless-rust` with the same release pin to emit the owning port's
registration constants. Create, Crafts & Additions and New Age publish their
exact base blocks as entityless, not as Host's lazy default block entity.
Review every consuming port's runtime callbacks before adopting this output.
Their generated camp tags are combined with the existing Forge sources.

For Puzzles Lib v3 families, the reader can also follow a NeoForge loader through `ModConstructor` to the registration loop. It expands finite enum tables, captured suppliers, vanilla replacements and supported material helpers without loading Java classes. It requires an unambiguous entry point and a corresponding ordinary block item for every generated holder. An unknown branch, mutable field, unsupported supplier or size limit leaves the table under review. Labels, models, supported block states and self-drop loot still have to pass the per-block checks. Inspect custom callbacks and configuration separately.

Forge registries sometimes choose a block item by an integer switch. The reader follows the selected arm, including its captured holder, and accepts plain block items and Citadel's ordinary supplier form. It also reads supported Forge 1.20.1 property names, shared builders, single-assignment strength defaults and constant light functions. A state-dependent light function, a builder with unaccounted reads or a custom item on the selected branch stays under review. Check whether other mods or configuration change those defaults.

```sh
python scripts/port_native.py cache/demo.jar --blocks --json
python scripts/port_batch.py cache/releases.json --trial --blocks --port-number 25586
python scripts/port_batch.py cache/releases.json --verify-blocks target/mods --select "demo:slate*"
python scripts/port_native.py cache/demo.jar --blocks --select "demo:slate*" --port mods/demo --init --description "Demo 1.2.3" --write --scenario cache/demo-blocks.txt
python scripts/port_native.py cache/demo.jar --blocks --select "demo:slate*" --port mods/demo --check
```

The trial builds disposable packages. It checks each registered state count and places each block in Survival. It tests all three pillar axes and merges slabs. It also checks item consumption, evaluates the live loot table with a netherite pickaxe and verifies the placed states after restart. Run generated scenarios only in a disposable world. These checks do not exercise every state combination, break time, wrong tools or client rendering.

The project and pack suites also run a material probe before gameplay. Use `--verify-blocks` to run it on trusted existing packages. It places up to 1,024 default states in a fresh world above the terrain, 16 blocks apart. It measures hardness, blast resistance and light with the sky channel masked. It compares pickaxe, shovel, axe and hoe membership and the stone, iron and diamond tool tiers with the release, including unintended tags inherited from a vanilla template. An unresolved nested tag prevents a negative assertion for that tag. Inspect `expected`, `observed` and `differences` in the report. The probe covers supported declarations only. Skipped constructors appear separately under `review`.

To check a block family even when the constructor is unknown, compare the release selectors with a fresh server registry.

```powershell
python scripts/port_batch.py cache/port-jars/FarmersDelight-1.21.1-1.3.4.jar --port-dir mods/farmersdelight --verify-states target/mods
python scripts/port_batch.py cache/releases.json --verify-states target/mods --select "quark:*_stairs" --select "alexscaves:*_slab"
```

`--verify-states` reads variant keys and positive multipart conditions, including flat `OR` and `|` alternatives. Each combination must exist on one native state. Extra properties such as waterlogging are allowed. A missing block, property, value or combination fails the check. Inspect `available` in `results.json` for native alternatives. A bare selector checks registration only. Unsupported conditions stay in `review`. This does not test placement, hidden properties, gameplay or whether a module is enabled.

Review the selected IDs and their release code before writing. Output includes `src/release_blocks.rs`, supported self-drop loot tables and selected mining and tool-tier members, including those reached through local nested tags. Import additional tags and recipes separately. Keep the original assets available to the host. A write refuses conflicting files, including mining tags shared with existing blocks. Use `--against` with the previous JAR and the same selection to update clean outputs. A changed template, a removed resource or a local edit needs review.

For existing crates, call `release_blocks::start()?` at startup and `release_blocks::register(registry, release_blocks::place)?` during registration. The SDK shares one placement callback per mod. If a port already has one, pass that callback and dispatch the generated pillars to `release_blocks::place` from it. Keep special mechanics outside the generated module.

## Check a smithing table

`--smith` tests a smithing transform in Survival. It inserts a template, base and addition, takes the result and checks the ID and count in a fresh player slot. All three input slots must be empty. Use `--ingredient` for a tag example and inspect `smiths` and `skipped` in the JSON report. The generated test uses plain inputs. Check custom components and inheritance from the base item separately. Trims and component-bearing outputs remain outside this driver.

Add `--polymorph` to select a transform by release ID after the three inputs are in place. The server still crafts the item in Survival. Keep a separate run without this option to test which recipe wins by default.

## Check a stonecutter

`--stonecut` generates Survival checks from the selected release recipes. The importer translates legacy string results and moves a top-level count into the result stack. The `converted` list records each translation. Conflicting counts, ambiguous output IDs and component-bearing results require review. A mixed selection needs `--partial`. Inspect `skipped` as well as `cuts` in the JSON report.

The bot reads the choices sent to Java, selects a result by model and count, and takes it from slot 1. Up to 27 choices share an input stack. Each result goes to a separate inventory slot. The scenario checks that the cutter used all inputs and that the server stored the exact item IDs and counts in those slots. A matching output proves the transformation is available. Two recipes with identical inputs and outputs are indistinguishable in the menu.

Use `--ingredient` for a tag example. When an old concrete input has changed names in the port, pass a reviewed `--item-alias quark:polished_tuff=minecraft:polished_tuff`. This changes only the scenario input and records `original_input` beside `input`. Outputs and port files are untouched. An unused alias fails generation. Use a fresh `--filtered-pack` after repacking a mod that filters resources. The crafting retry and Polymorph options apply only to crafting tables.

## Check cooking times

`--cook` generates checks for smelting, blasting, smoking and campfire cooking. Run the scenario in a fresh disposable world. It replaces blocks and clears dropped items in the test area. It sets up the input stacks and fuel directly and advances the real stations in batches of up to 25 with the same duration. It never sets the expected progress or creates the output stack.

One tick before completion the input must still be present. For multi-tick recipes the stored progress and duration must also agree with the release. One tick later the input must be gone. Furnaces, blast furnaces and smokers must store the exact result and credit the original recipe ID once. Each campfire must drop one matching stack beside its own block. The generated checks cover station behavior. Menu interaction, experience awards, player pickup and mod-specific machines need separate scenarios.

Use `--ingredient`, `--item-alias` and `--filtered-pack` as for the stonecutter. Inspect `cooks` and `skipped` in the report. A legacy result string becomes a stack with that ID. Complex outputs and cooking times outside the supported range need review.

With `--cook --polymorph`, the bot opens one furnace, blast furnace or smoker at a time. The script requires the selected ID and intact ingredient before the first tick, then checks the timer, consumption, result and recipe credit. Campfires have no recipe menu. Test them without `--polymorph` or inspect the skipped rows with `--partial`.

## Check Create mechanical crafting

```sh
python scripts/port_jar.py cache/addon.jar --port mods/addon --select "addon/recipe/mechanical_crafting/*" --mechanical cache/grid.txt
```

The suite and pack trials run this check automatically with a trusted Create dependency. For a shipping port run the generated scenario in a disposable world. It builds a powered grid up to nine by nine, loads the cells through hoppers, triggers the craft and checks the output barrel. Blank borders are trimmed. Internal gaps remain empty. Asymmetric patterns that allow mirroring run both ways. Joint trials flag competing example grids, including allowed reflections.

The importer translates both spellings of the mirror flag and requires an explicit boolean. Use `--ingredient` for unresolved tags. Check other alternatives, rejected orientations, timing and presentation separately.

## Check Create presses, saws and Deployers

```sh
python scripts/port_jar.py cache/addon.jar --port mods/addon --select "addon/recipe/deploying/*" --select "addon/recipe/cutting/*" --depot cache/depot.txt --partial
```

Run the scenario in a disposable world with Create and the add-on. The importer understands `pressing`, `cutting`, `deploying`, `item_application` and `sandpaper_polishing` with a single guaranteed stack. It translates legacy result, time and retention fields. It feeds actual depots, powers the machines, sets the saw filter through a player and supplies Deployer tools through chutes. It checks output counts and whether the held item stays or is consumed. Polishing also requires one point of sandpaper damage. Applying an item by hand, other tool damage, timing and random or multiple outputs need separate checks.

For a hand application on a placed block, select only `create:item_application` recipes.
Supply shared properties when the conversion must retain them. The generated
Survival check verifies the destination state and whether the held item was
consumed or kept. Placement and the resulting block entity's behavior need
separate checks, as in the [hatch scenario](../tests/scenarios/cei-fluid-hatch.txt).

```sh
python scripts/port_jar.py cache/cei.jar --port mods/create-enchantment-industry --select "create_enchantment_industry/recipe/item_application/*" --mod create-dragons-plus --shared-state facing=west,waterlogged=true --apply-block cache/hatch.txt
```

The suite also checks the selected machine inputs and outputs against available registrations. In a joint trial, different Deployer tools and different saw filter outputs can select distinct recipes. When stonecutting and Create cutting share a tested input and filter, the saw cycles through both. The trial checks each delivery on a fresh depot without resetting the saw. Competing Create recipes for the same selection go to review.

## Import sequenced assembly recipes

Select the released `create:sequenced_assembly` serializer, not just a directory name. The recipe importer translates the old `transitionalItem` and nested `{item: ...}` result spellings along with modern stacks. It keeps weighted final outputs (for example 120, not a 100% roll), stage order, whole item predicates, the source's tool-retention flag, fluid units and the declared external stage parameters. An explicitly empty final `results: []` is preserved for a successful no-product completion in Create, Crafts & Additions charging and New Age energising. A missing or invalid final list, unknown processors, ambiguous field aliases and unsupported item NBT still go to review. External machines must opt in to the empty finish contract at load; a legacy add-on does not start a recipe it cannot complete. Ordinary loader conditions still apply; optional track materials are not made unconditional.

For example, run against an existing exact local archive:

```sh
python scripts/port_jar.py cache/railways.jar --port mods/railways --select 'railways/recipe/sequenced_assembly/*' --recipe-type create:sequenced_assembly
```

The generated Create reader owns the common stage envelope. The generated Crafts & Additions and New Age payment readers are shared between standalone and nested stages: Tesla requires both FE and charge rate, while the Energiser defaults an omitted FE cost to zero. An external machine must still register its processor and make its own payment. A passing import does not establish that the item's release, the external machine or its energy network is available in the pack.

## Check Create basins

```sh
python scripts/port_jar.py cache/addon.jar --port mods/addon --select "addon/recipe/mixing/*" --recipe-type create:mixing --basin cache/mixer.txt
python scripts/port_jar.py cache/addon.jar --port mods/addon --select "addon/recipe/compacting_*" --recipe-type create:compacting --basin-bucket 81000 --basin cache/press.txt --partial
```

Use the same selection and reviewed recipe types with `--write` to import and `--check` to compare. The importer translates wrapped results, legacy item fields, processing times, heat and fluid amounts with declared units. It preserves the paint color on Steam 'n' Rails inputs and results. For separate `fluid_ingredients` arrays or inline Fabric fluids, verify the release's units per bucket and pass `--basin-bucket 81000` or `--basin-bucket 1000`. Other inline stacks use millibuckets unless the stack declares a unit. Fractional millibuckets, unknown NBT and ambiguous fields require review.

`--basin` generates a scenario that loads Create and the port. Run it in a disposable world. It puts ingredients in fresh basins, powers real mixers and presses, supplies heat where needed and checks that the inputs are gone and the expected items and fluids are present. Up to 64 item ingredients can share nine input slots. Use `--ingredient` to specify an item or block tag example and `--fluid c:milk=minecraft:milk` for a fluid tag. The report lists all cases and skips. For random products the check requires real inputs, consumption and guaranteed products on every attempt, plus at least one hit per random item across the sample. Duplicate output IDs need separate checks. A successful transformation covers the supplied combination. It does not establish exact processing time, all tag variants or interactions with other packs.

For deterministic cooled or frozen recipes, supply `--basin-thermal` with a reviewed JSON mapping from `cooled` and/or `frozen` to a provider's `block`, literal `properties` and optional scalar `nbt`. The [CMR example](../tests/fixtures/port-import/cmr-basin-thermal.json) binds two Snowman Cooler states to finite fuel. The generator requires actual machine RPM and the exact seeded item/tank image, then checks consumption and exact outputs against a separately powered insufficient-heat control. The latter uses the cooled provider for a frozen recipe when supplied, or no provider otherwise. Missing providers stay unsupported. The [CMR regression](../tests/scenarios/cmr-basin-thermal.txt) applies this to both ice recipes, frozen cake and the smithing press. It tests the chosen provider states, not how players fuel them or whether the result survives restart.

## Retry conflicting recipes

Keep the console output of `scripts/scenario.ps1`, including lines starting with `> ` and the final summary. In PowerShell, redirect the script's streams with `*> cache/first.out`. The server's `scenario.log` alone lacks the test results.

```sh
python scripts/port_jar.py cache/new.jar --port mods/demo --select "demo/recipe/*" --craft cache/retry.txt --retry-failed cache/first.out --polymorph
```

Repeat the original selection, tag examples, filtering and dependency flags. `--retry-failed` checks the input slots, expected IDs and counts in order and regenerates only failing grids from the JAR. A partial run or changed grid requires a fresh sweep. A previous match describes the old run only. Rerun the whole selection when the installed mods or recipes change.

Use `--polymorph` when multiple recipes share a grid. Include a current Polymorph package and bot in the test setup. The bot asks the open table for the recipe by ID, waits for the server to list it and takes the result in Survival. Two seconds between cases keep the player within the default command rate. A successful selection verifies that a player can obtain the item with Polymorph. It does not change the default recipe.

## Trace vegetation source resources without enabling them

Run `python scripts/port_worldgen_sources.py PATH_TO_RELEASE.jar` to inspect exact NeoForge vegetation modifiers that reference a named local placed feature and a named local configured feature. The report keeps each resource's byte fingerprint and the declared selector and placement types. It does not expand tags or interpret a custom feature or filter. This separates the Veggies Delight modifiers that refer to Farmer's Delight filters and wild-crop features from the MoAnimals duckweed patch that still needs rotated-provider and placement review. The command is read-only and does not alter the pack importer, native trial selection or any generated data.

## Trace a special crafting recipe to its Java constructor

In the factory report, `crafting_serializer_factories` links an owned recipe resource to a literal serializer ID, the registration field and the recipe class. The reader recognizes a direct `SimpleCraftingRecipeSerializer` constructor reference from NeoForge's DeferredRegister or Chameleon's typed recipe registry. For example, the locked Veggies Delight release points to Sweet Potato Dough, and Storage Drawers points to five classes for upgrades and keys. The four-release replay records both the counts and source fingerprints.

This is source evidence only. A same-key registration in the inspected initializer, a versioned class shadow or a computed factory leaves the case in review. The report records the packaged recipe and class bytes; it does not decide whether the recipe loads, infer its ingredients or payment, or generate a native recipe.

A `retained_remainder` review entry identifies a tag-guarded copy of the original input to the same remainder slot. It requires the exact public typed callback loop and its public forwarding method, and records a tag field reference rather than assuming which items are in the tag. This spots cases like Veggies Delight's filled catalyst that must not be tested as an empty-bucket remainder. First supply a compatible native recipe and verify a single marked catalyst, actual ingredient debit and output. Match rules, stacked inputs and live conservation stay in review.

A `stateful_crafting_result` entry identifies a different shape: the public assembly callback copies a stack from a context object and returns that same copy after a component update. The locked Storage Drawers Add Upgrade case writes `minecraft:block_entity_data` when that data exists; otherwise it reads or defaults `minecraft:custom_data` and writes that component. Both paths pass a copied tag and the lookup provider to the same context encoder call. This is a reason to keep the recipe in review, not a generated output or proof of the encoder's payload, selected input, matcher or debit. The context helper and encoder are identified by their call sites and declarations; their behavior is not modeled. Before enabling a native recipe, verify both branches with marked source metadata and account separately for what the craft consumed and returned.

## Generate crafting finishers that keep a paid ingredient's state

A released serializer can use an ordinary crafting grid but still need native code to select the input whose state goes into the output. The finisher pass extracts that selection rather than reconstructing a recipe ID from item names. Its Rust selectors run **after** the host matches an existing recipe: they do not register a recipe, enable a disabled item or pay a second result.

- Next-tier wrappers select the one declared mod item used once in the shaped pattern. The input is not inferred from the result name: the two Magnet routes select different paid upgrades. A reviewed plain ingredient such as the Backpack upgrade base does not gain a state-copy callback. The original matching item-enabled condition must be present; this pass does not reinterpret Sophisticated Core configuration.
- Recoloring uses the original input tag and copies only block-entity data. It groups observed colors, without inventing absent variants or interpreting every default tint as a separate item.
- A storage upgrade declares its allowed source items, the paid part, and the destination. Its port retains the contents and returns the **source** tier's part. Enchanted-book upgrades carry the exact released enchantment and level, including zero.

Run `python scripts/port_recipe_shapes.py PATH_TO_EXACT_GAMEPLAY_JAR --port mods/PORT` to compare, or add `--write` to update only `src/release_finishers.rs`. A port's `finish-rules.json` records the gameplay source separately when its ordinary `module-lock.json` deliberately tracks a different release's configuration. For a shared release the standard `port_batch.py --modules --adopt finish` and `--regenerate finish` flow also works. Ambiguous inputs and unknown conditions are not generalized. The native port still owns duplicate-input protection, disabled recipes, contents transfer and slot remainders.

### Released scalar item component registrations

A reviewed `scalar_components-rules.json` selects actual registered Java item components and their supported persisted scalar codec widths. The selected registry field, literal path, builder/callback, codec and released network codec must agree. It recognizes the original fresh builder supplier, the registered builder operator/captured result, and the Fabric direct native registry callback. An unrelated or shadowed type, different registry, computed name, changed scalar codec or missing actual callback is outside this binding. The generated module `src/release_scalar_components.rs` supplies the source ID and exact typed native compound accessors, distinguishing absent from malformed values. It does not replace native custom-data custody, class loading, the original Java network protocol, or caller-owned legacy/default policy. Generate the initial file with `python scripts/port_factories.py <jar> --port mods/<port> --scalar-components --write` (without `--write` checks the exact existing output; the initial writer refuses local edits). Adopt only the exact hashed source and reviewed generated bytes through `--modules --adopt scalar_components`; changed IDs or codec profiles require review before migrating saved stacks. The initial actual adopters are Create Backtank air, Refined wireless item energy, Sophisticated Backpacks Sleeping Upgrade color and Sophisticated Storage flat-top barrel selection. Check real paid charge/FE, dye and flat-top interactions and cold persistence.

Optional `native_stack_bindings` selects only an already proved named scalar, with an explicit native write path. `existing_only` (Create Backtank) requires both stack compounds and never creates or removes anything except the selected scalar. `ensure_preserve` (Refined wireless energy) creates absent compounds, refuses malformed ones and preserves the removed-custom-data marker; its optional `read: "optional_compounds"` distinguishes absent from malformed compounds and the scalar codec. `ensure_revive` (Sophisticated Backpacks Sleeping Upgrade) creates absent compounds and removes the explicit removed-custom-data marker before checking the inner compound, exactly like the original native caller. These bindings do not choose an item, synthesize counts, clamp values, make a payment, or take ownership of warnings, session data, recipe defaults or legacy custody. Other scalar users remain unchanged.

For these receipt-owned bindings, initial real archive generation uses `--initial-modules scalar_components` followed by `--modules --adopt scalar_components`; use the exact reviewed alternate archive explicitly for a separately pinned family. Reproducing a prior protected module without an available original archive is a separate narrow render, not source extraction or release verification:

```text
python -B scripts/port_batch.py --render-locked-native-scalar-stack-bindings <port-only-manifest> --prior-commit <verified-full-protected-commit> --json --receipt-patch
python -B scripts/port_batch.py --render-locked-native-scalar-stack-bindings <port-only-manifest> --prior-commit <verified-full-protected-commit> --json --receipt-patch --write
```

Review the preview (exit 1 for expected changes); write must report the same selected generated Rust and lock pair; a repeated preview must be empty. Only the exact protected recorded primary, original scalar policy/source pin (including a separately recorded gameplay archive), canonical prior generated bytes and immutable sibling receipts are admitted. The generated scalar prefix is byte-identical; the optional bounded patch reports only the changed generated pair. No fresh archive is claimed. Keep ordinary archive-based verification on the normal module path, and require the actual selected native typed stack/whole NBT equivalence tests before delivery.

### Released block item components

A committed `block-components-rules.json` identifies one exact gameplay JAR, reviewed block
families, block-entity save keys, and the remaining functions implemented by the port. To
regenerate `src/release_block_components.rs`, pass the local release and that policy to
`python scripts/port_loot_injections.py <jar> --block-components <policy>`. It emits the
Rust allow-list to stdout; pass `--check <module>` to compare without writing. It does not
redistribute release tables. The same selector handles
entry-level Forge-style `copy_name`, pool modifier `copy_components`, and table functions.
Only ordinary, single, same-item drops are eligible; the normal loot roll (including
survives-explosion) happens first. A condition on the function, an alternative item, a
changed release, or an unowned function stops generation. The Rust operation only projects
explicit fields onto an existing item/placement. Storage packing, Toolbox inventory and
Controller energy remain separate native operations. Placement is enabled only after
checking the original block entity's item-component reader, not inferred from loot alone.

To regenerate standalone native tool properties for an unreceipted port, run `python scripts/port_factories.py PATH_TO_PINNED_JAR --port mods/PORT --tools --write`; omit `--write` for a byte-exact comparison. Receipt-owned native armor output instead uses `--modules` so its selected lock row remains consistent. Each `tool-rules.json` names the actual gameplay archive, registration owner, and selected IDs, not their durability numbers. This matters for Sophisticated Storage, whose gameplay and configuration releases differ. The pass follows typed item-property transformers, Forge fresh/default versus explicit durability setters, and NeoForge constructor parameters into their actual setters; a separate returned boolean controls Packing Tape foil. Unrecognized transformations, conditionally registered IDs, unsupported parent constructors and out-of-range native limits remain manual. Native consumers still own item behavior and the real stack transaction.

The same `--tools` pass can generate exact armor defaults. The `armor` policy names the release-local field for an old material constructor or a deferred vanilla material. The `armor_pieces` policy selects actual item IDs and follows each configured piece's registered slot, material, constructor and matching defaults. The compiler accepts primitive and boxed slot arrays, checks that both durability and protection reach the selected equipment slot, and preserves the float values and original equip cue. Unknown factory branches and equipment slots stay out; user overrides, repair policy, special effects and assets remain owned by the port. Alex's Caves 2.0.2 adopts all six materials, Create 6.0.10 consumes its Cardboard and Copper definitions (including the existing Copper Backtank enchantability), and Epic Knights 10.18 uses the stable NeoForge 26.1.2 release for all 70 humanoid pieces. The Epic resource preparer uses the same generated slots for worn models and recipe eligibility. The [native](../tests/scenarios/released-armor-materials.txt) and [stock Java](../tests/client/released-armor-materials.txt) fixtures equip pieces from all three ports together and check wear and cold reload.

The optional `native_armor_components` policy binds the native component encoder
to the same released material or configured-piece facts, including explicit
modifier identity (logical item, logical item/attribute, or vanilla armor slot),
zero-defense/empty-list admission and damage initialization. The caller retains
exact runtime/configured amounts, durability, repair, display overrides, special
attributes and item/asset identity. The selected `tool` module is receipt-owned;
existing standalone tool policies are not promoted by ordinary planning.

The first retained-only adoption is restricted to the exact three standalone
rule/output blobs from the protected, previously archive-regenerated
[armor proof #4662](https://github.com/devmogged/moddedMC-rust/pull/4662).
The current protected main and source must retain those exact prior blobs and
primary archive pins. Create and Alex's Caves retain every existing lock row;
Epic Knights has no prior module lock, so its exact protected stock-kit primary
pin and package are required before making its first canonical receipt.
The reviewed policy pins the full compiled proof commit and both raw digests.
Use the existing port-only manifest (exact three port paths, no archive):

```sh
python -B scripts/port_batch.py --render-locked-native-armor-components <port-only-manifest> --prior-commit <verified-full-protected-commit> --json
# Review the exact two-path-per-port preview, then:
python -B scripts/port_batch.py --render-locked-native-armor-components <port-only-manifest> --prior-commit <verified-full-protected-commit> --json --write
```

Repeat for a no-change receipt. A missing prior lock is not an exact old byte
pair; do not use `--receipt-patch` for the initial three-port adoption. The
result records no fresh archive proof, and later ordinary `--modules` with
the exact primary archive must emit the identical native encoder. Require the
selected raw generated-lock guard, scoped strict checks and all three real
native full-component NBT equivalence tests; registration/equipment gameplay
and fresh original extraction remain separate.


Adopt the `comparator` module when the block's exact release reads a multiblock controller and scales its current storage into an analogue redstone level. The Create 6.0.10 and Crafts & Additions 1.7.2 profiles require the same controller, zero fallback, capacity/amount storage, and single-precision division before widening into Create's clamped double helper. Use `--modules --adopt comparator` with the corresponding JAR and the reviewed `comparator-rules.json`. Sophisticated Storage takes the primary tank instead and uses wide integer multiplication and division rather than the Create helper. Its gameplay and settings JARs differ; compare the generated code with `python scripts/port_blocks.py GAMEPLAY.jar --comparator mods/sophisticated-storage/comparator-gameplay.json --check mods/sophisticated-storage/src/release_comparators.rs`. The projection is generated; each native port still owns the live controller and world invalidation.

`--item-properties` is the same command. An optional `fire_opt_ins` group names the released item factories whose own settings request fire resistance: a fresh Forge builder, a NeoForge BlockItem factory, or an applied typed operator. A similarly named block registration is not an item, and a callback that is merely constructed is not evidence. Output identifies explicit original opt-ins, not arbitrary modded damage tags or later equipment behavior. The native item defaults preserve each port’s other components.

The same policy can name `enchantability` sources: selected fresh allocations
with literal getters and a single-item admission guard, wrapped armor-material
registrations, or a module event whose installed item delegates to a vanilla item.
The reader follows the integer through constructor wrappers and checks both arms
of a nullable item-getter delegate. A delegate emits the original item ID so the
native port reads that item's real enchantability instead of duplicating a
vanilla constant. The same registration can preserve an explicit named support
addition without widening the item to every enchantment in the donor's category.
This does not generate enchantment effects or establish book eligibility,
tradeability, or loot rules.

For a release that keeps its weapon enchantments off ordinary books, contribute
their IDs to `#moddedmc:enchanting/no_plain_book_acquisition`. The server checks
that tag before choosing a table offer on a plain book, an enchanting-with-levels
loot roll on a plain book, or a librarian's enchanted-book offer. It does not
block a weapon roll, explicit enchantment, or anvil transfer of an existing
enchanted book. In Alex's Caves 2.0.2 the startup setting
`[vanilla-changes].enchantments_in_loot = true` swaps its own exclusion contribution
for its own librarian trade-pool contribution. The catalogue treats absent
weapon definitions as optional rather than invalidating the tag. See
[Forge's 1.20.1 Book eligibility patch](https://github.com/MinecraftForge/MinecraftForge/blob/1.20.1/patches/minecraft/net/minecraft/world/item/enchantment/EnchantmentHelper.java.patch).

Released loot tables use the same native decoder as vanilla. The existing JAR
pass upgrades a legacy `enchant_randomly.enchantments` list to an explicit
`options` selection without adding the modern compatibility filter to a
nonempty authored list. An empty legacy list stays implicit rather than
becoming an empty candidate set; modern direct/tag choices and other loot
modifiers remain intact.
Native `enchant_randomly` uses the effective registry, filters plain Book
eligibility before making one random choice, and leaves the original stack
untouched if no candidate is eligible. Native `set_damage` operates on the
remaining durability fraction before later modifiers, preserving the roll and
the same stack's other components. A registered tool with a maximum durability
and an omitted zero-damage default starts unworn; an explicit removed damage
component or Unbreakable still refuses the wear modifier.

Run `python scripts/port_factories.py GAMEPLAY.jar --port mods/PORT --repair` to compare the released repair selectors, or add `--write` to regenerate `src/release_repair.rs`. The same selector represents a literal item (`namespace:item`) or a live tag (`#namespace:tag`); these are not interchangeable. The pass recognizes a registered item’s complete direct repair predicate, an armor-material constructor’s actual ingredient supplier, and paired handheld and inventory item tests in a reviewed Fabric method. Unknown parents, reordered operands, ambiguous callbacks, and different selection/debit predicates remain manual. Small Ships owns its physical two-slot payment and repair math; the extractor does not synthesize either. For Fabric 1.20.1 names the field mappings are from Yarn’s [Items](https://maven.fabricmc.net/docs/yarn-1.20.1+build.10/net/minecraft/item/Items.html) and [ItemTags](https://maven.fabricmc.net/docs/yarn-1.20.1+build.10/net/minecraft/registry/tag/ItemTags.html).

### Released placement directions
Run `python scripts/port_blocks.py <local-gameplay-jar> --placement mods/<port>/placement-rules.json --check mods/<port>/src/release_placement.rs`. Without `--check` it prints the generated Rust. These selectors belong to the gameplay release, not to an unrelated configuration-source lock.

A selected property must receive the original look direction and inversion, directly or through the selected placement argument. Limited Barrel has both a horizontal property and a separately derived vertical enum. Backpack retains its own actual hand, placement authorization and inventory. Refined Storage's selected Manager must declare the actual orientation implementation; its pitch cutoffs, named directions and Wrench successors come from that implementation and its original switch tables. Unrecognized delegates, ambiguous fields and other switch handlers fail rather than becoming guessed placements. This does not generate physical models, payments or the remainder of a block's placement method.


## Fast multi-worker inner loop (Linux / WSL)

`--capacity` reports available CPU, memory and disk and the estimated widths before contention. Independent release scans, eligible module work, read-only suite generation, native batches and importer tests default to automatic sizing. A paired method comparison keeps its shared reader. Live action and client checks and suite writes default to one worker. Use `-j auto` to opt in on the batch and suite commands. A numeric `MMC_PORT_JOBS` opts those commands into automatic sharing with that upper bound. A command-line `-j` takes precedence and an explicit number overrides sizing. Cohorts use their own slot options.

Automatic sizing respects CPU affinity and Linux cgroup v2 limits. Working sets in `scripts/port_capacity.py` are estimates. A foreground worker can always proceed. Linux processes sharing a user and temporary directory borrow spare CPU slots with nonblocking file locks. Native batches and test modules reassess capacity after completions. Other programs and manually sized runs may still compete for resources. Automatic cohort dispatch keeps the reviewed job count as a ceiling. An explicit `--native-slots N` must fit every task's requested width.

Automatic client parallelism uses existing `MMC_CLIENT_SLOTS` on Linux, defaulting to one. For reviewed cohorts, `--stock-slots N` opts into multiple displays and measured overlap with Native tasks. Each qualified case needs its own complete gameplay, retained report and package boot logs; an earlier case's launcher log does not prove a reused client. Warm reuse needs separately qualified per-case launch authority and fresh equivalence. Direct `--warm-client` / `MMC_PORT_WARM_CLIENT=1` multi-case runs retain diagnostics only and return nonzero rather than report a qualified warm pass; singular fresh cases keep their existing authority. For Linux without audio hardware, use the explicit owned [PulseAudio software playback mode](CLIENT-HARNESS.md) on independent fresh stock cases. It checks the live JVM stream without recording. The pinned Linux native mirror is likewise explicit.

- Set `MMC_PORT_CARGO_PROFILE=dev-pack` for fast incremental mod builds (`opt-level = 1`, `debug = false`, `codegen-units = 256`).
- `port_trial` automatically dispatches `pack-mod.ps1` and `scenario.ps1` to `scripts/pack_mod.py` and `scripts/fast_scenario.py` (set `MMC_PORT_USE_PWSH=1` to opt out) and batches multi-crate workspace mod builds into a single parallel `cargo build`.
- Reviewed app workspace builds sharing an explicit external `CARGO_TARGET_DIR` with profile `pack` guard the dependency-free SDK source identity before building. Identical SDK source and relevant workspace inputs across worktrees retain warm artifacts; a missing or changed source receipt invalidates only `moddedmc-api` in the pack profile, not the target or server. The packer and workspace trial batch use the same effective Cargo environment, including optional fast-linker flags. Cargo's own per-unit fingerprints continue to handle requested features and compiler flag changes; flag-only environment differences do not cause an extra cross-worktree SDK clean, but the invocation reports a separate hashed build context. For an explicit Cargo sequence, run `python3 -B scripts/pack_mod.py --guard-shared-sdk-cache --profile pack` from the selected app worktree before the first scoped Cargo command, inside the existing sole shared writer. This guard uses the caller's environment without injecting fast-linker flags; if desired, set the same explicit `RUSTFLAGS` for both it and the subsequent Cargo commands. The receipt is not an artifact or gameplay proof. Local targets, other profiles, isolated trial manifests and `--no-build` remain unchanged; unguarded concurrent writers and other stale crates are outside this scope.
- When composing a clean selected app checkout from already-qualified source donors, check the direct tracked compile-time test fixtures before the first scoped strict Cargo command, in the same existing sole writer. For example, `python3 -B scripts/pack_mod.py -c create -c createaddition -c create-new-age --check-test-fixture-includes` (use only the crates actually selected). This reads the selected Git HEAD's tracked Rust sources in the normal crate source/test/example/bench/build paths and reports each recognized simple quoted `include_bytes!` or `include_str!` path into `tests/fixtures`, its source and line, Git blob and byte digest. Missing, untracked, linked, nonregular or changed tracked bytes fail before Cargo; restore the exact selected donor's missing tracked fixture as part of source composition, never synthesize or auto-copy it. The JSON reports unsupported macro arguments separately; this is not a complete Rust macro, feature, indirect source or Cargo dependency closure, not a test result, and does not replace normal scoped strict/unit checks. It requires exact checkout bytes and does not mutate source, caches, targets or packages. The same selected preflight reads existing tracked `module-lock.json` records and checks the declared generated Rust and raw policy digests using the existing LF-normalized lock digest, not a new archive, resource or partial-projection check. Optional absent or untracked locks are not declarations in the selected commit; an explicitly missing or mismatched locked Rust or rule fails. Other families are reported as excluded. If formatting changed a generated output, use its existing exact emitter and lock refresh before Cargo, never change the digest by hand. Default packing, isolated manifests and `--no-build` are unchanged.
- Run server scenarios directly with `python3 scripts/fast_scenario.py -j 4 <scenarios...>` and importer unit tests with `python3 scripts/run_port_tests.py -j 8`.
- **Persistent warm server pool (Tier 1 vs Tier 2)**: Start the shared daemon with `python3 -B scripts/mmc_port.py queue pool start` (or run `python3 -B scripts/fast_scenario.py --warm <scenarios...>`) to reuse persistent modded Java oracle and native `pack-dev` servers keyed by binary/mod content hash across spatially isolated chunk-aligned plots. Multi-boot persistence, crashes, custom configs/datapacks, explicit seeds, and `--strict-proof` automatically route to Tier 2 cold boot.
- **Zero-touch stock asset auto-recovery**: Set `MMC_STOCK_GRADLE_HOME`, `MMC_STOCK_ASSETS_SHA256`, and a private source (`MMC_STOCK_ASSETS_ARCHIVE`, `MMC_STOCK_ASSETS_DRIVE_ID`, `MMC_STOCK_ASSETS_URL`, or `MMC_STOCK_ASSETS_PARTS_DIR`) so `scripts/vm-setup.sh`, `mmc_port.py stock-inputs --gradle-home HOME --auto-recover`, and stock queue preflight automatically verify, repair corrupted files, and install pinned assets atomically across VM resets without committing credentials or private filenames.
- **Incremental verified Stock code inputs**: keep the original Linux x64 JDK 25.0.5+8, Gradle 9.9.1 ZIP, PowerShell 7.4.6 tarball, previously verified PF-EMI GMv7pih4 JAR/POM bundle, original exact Minecraft server executable, original immutable version metadata and exact Linux Rustup installer separate from the game asset archive. After acquiring and verifying each original input, run `python3 -B scripts/colab_bootstrap.py --skip-stock --skip-pip --stock-code-inputs jdk --stock-code-input-dir PRIVATE_DIR --modal-profile PROFILE --stock-code-modal-workspace WORKSPACE --backup-stock-code-inputs` (choose `jdk`, `gradle`, `pwsh`, `pf-emi`, `minecraft-server`, `minecraft-version-info` or `rustup` explicitly; supported Modal SDK 1.7.1). This separate code-only invocation expects an already authorized explicit profile; it does not restore general credentials or write the compute routing policy. Install/check the pinned SDK separately before this invocation; the code transfer will not change package installations. The existing private volume defaults to `mmc-stock-assets`; no volume is created and no named object is overwritten. Each per-item byte pin, companion SHA-256 sidecar and complete remote readback are required. If a previous reset left a partial named pair or corrupt input, stop rather than overwrite it. For restore, use the same arguments **without** `--backup-stock-code-inputs` and a fresh private directory; select multiple names explicitly if needed. Missing named pairs are reported, never retrieved from an arbitrary URL. The directory must be outside a Git checkout or under its verified ignored storage. On POSIX it must be owned by the current user with no group or other permissions (create a new 0700 directory if needed; existing permissions are never changed). Publication uses a unique verified staged copy, not the original archive path; a changed original refuses readiness. Explicit profile and hydrated expected workspace are mandatory; clear ambient Modal token/server/environment overrides, and use only an authorized configuration. The operation restores original input archives only, not executable files, Gradle metadata or a configured/tested Stock runtime. Perform the normal same-version tool installation and strict offline launcher/runtime checks before qualifying a client; game assets and their recovery marker remain separate. The code-only stage reports `runtime_ready: false` even after successful recovery.
- **Separate verified offline Stock runtime code cache**: follow the pinned private staging and independent fresh ordinary offline runtime proof described above (do not confuse original code input archives with executable metadata readiness).
- **Exact immutable Linux common kit**: from the repository root, use `python3 -B scripts/verify_runtime_receipt.py - --linux-common-destination NEW_PRIVATE_DIR --linux-common-modal-volume VOLUME --linux-common-modal-profile PROFILE --linux-common-modal-workspace WORKSPACE --linux-common-modal-volume-id ID` for the already published reviewed common Rust kit. The existing isolated SDK reads only the exact archive, sidecar and external producer receipt from the hydrated authorized private volume; it creates no volume or compute task. A local archive uses its exact external receipt as the positional argument and `--linux-common-archive ARCHIVE` instead. Keep inputs and the new output parent owner-private, canonical and outside tracked paths. The verifier independently checks all three pinned binaries, ELF interpreter, libraries and required versions, and atomically publishes a new immutable directory without replacing an existing one. Optional `--linux-common-check-source --base COMMIT` requires the exact locally available compiled source/API/owner inputs and clean relevant index; it never fetches source or accepts arbitrary newer revisions. `runtime_ready` and `shared_ready` remain false: retain actual matching Native/Stock qualification, never symlink mutable build outputs or infer a prebuild cache hit.
  The historical kit remains the default. Explicit `--linux-common-kit mmc-backlog-common-cooking-v2-1416-dec28-a4` selects the separately verified current Cooking V2 common kit (compiled source `315f324a156e35c3c06831c638caa9a215326388`, owner `8619917b0f2ba9c49119889b81b03e6a001c09d1`). For remote restore this explicit kit uses only its nonoverwriting independently verified copy in the existing `mmc-stock-assets` volume at `common-prebuilt/common-cooking-v2-1416-8619917/`: archive `common-cooking-v2-1416-8619917.tar` (110,100,480 bytes, SHA-256 `9836652bd4e57b08b3dbb1ef7e3d0890b631d4bca84e92aa5088ac877483b4e0`), canonical sidecar and `terminal-external-readback.json`. Its embedded exact manifest, source/owner custody, ordered 25 actual successful stages and 50 independently read-back stream pins are required; the existing local ELF/dependency and optional source gates still apply. Do not silently select another kit or infer cross-host, shared runtime or product gameplay readiness from the producer's same-image proof.
- **Async 2-3 mechanic pipelining & queue metrics**: Submit non-blockingly and call `python3 -B scripts/mmc_port.py queue pipeline --lane LANE --target-depth 3 --ack` instead of blocking on `queue wait`. Inspect `queue status` for `utilization` (`active_pct`, `empty_pct`, `failure_burn_pct`, `warm_pool.warm_hit_rate_pct`, `preflight_rejections`, `under_pipelined_lanes`, and `lane_policy`).
- **Fast source preflight and ordinary packing**: `queue submit --cohort` and `mmc_port.py preflight <plan_or_scenarios>` validate fixtures, matchers, teleport centering, UUID shapes, kits, and screen art synchronously before entering the VM queue. The packer's prebuild `.mmc` cache remains disabled: per-crate keys do not prove transitive local sources, effective Cargo inputs or batch feature unification. The ordinary Cargo build and existing SDK guard remain required.
- **High-ROI lane policy & backlog sweep**: Keep at most 1 dedicated `importer` lane on multi-mod generalizers or cycle-time work while the other 5 lanes port and qualify mechanics (`mmc_port.py queue lanes`). Run `python3 -B scripts/mmc_port.py sweep --backlog --prs` to plan batched stock qualification sweeps and audit open draft PRs.
- **Local-only queue by default**: Ordinary workers and status use the existing local CPU, RAM, port, build and client reservations without reading remote backend configuration, discovering accounts or initializing a remote pool. Set `MMC_PORT_BACKEND=local` explicitly on a controlled local worker to make that restriction clear; per-job hints cannot override it. The separately opt-in worker modes `auto`, `modal` and `ssh` enable the existing remote router, so do not set these modes, deploy remote workers or forward checkout/assets unless the exact destination, data, command and cost have been authorized and the remote path has been qualified. A configuration file or available account is not authorization. Local-only heavy work is refused on a laptop unless the existing explicit `MMC_ALLOW_LOCAL_LAPTOP` permission is set; ordinary light work remains local. Run controlled CI and Colab workers with the existing explicit host role. Keep the ordinary cold qualification and existing stock-input guards.
- **Explicit public-only Modal check**: After authorization for one exact public Rust source manifest and workspace, use `python3 -B scripts/modal_proxy.py public-check --root ROOT --manifest PLAN --manifest-sha256 SHA --profile PROFILE --workspace WORKSPACE` (add `--sdk-site SITE` for the verified isolated SDK and `--execute` to admit the one check). The plan contains the exact public Git commit/tree, sorted regular blob rows (`path`, `mode`, `git_blob`, `bytes`, `rowsSHA`), pinned toolchain and `cargo check --locked --tests -p CRATE --message-format=json`. Any selected public compile-time JSON/NBT needs an additional independently approved `--compile-data-sha256` over exactly its sorted rows; unsupported files or missing inputs fail closed. This path reads Git objects only, validates public GitHub metadata and exact lock/toolchain, and uses the pinned Rust image and one explicit workspace with registry-only egress, no volumes/secrets/dirty files, no automatic fallback or ordinary queue change. It is a fresh **check-only** receipt, not Clippy, unit, package, Native, Stock, runtime artifact or general remote acceleration proof. If the provider terminal result is unconfirmed, do not retry automatically.
- **Selected public donor object preflight**: Before applying a separately reviewed source cofit, use `python3 -B scripts/mmc_port.py preflight PLAN.json --root ROOT --public-source-plan-sha256 SHA`. The independently reviewed plan is {"version":1,"repo":"devmogged/moddedMC-rust","head":COMMIT,"rootTree":TREE,"rows":[{"path":PATH,"mode":"100644","git_blob":OID,"bytes":SIZE,"sha256":BODY_SHA256},...]} with sorted selected tracked Rust source, scenario text, fixture JSON/text or a literal nested fixture `pack.mcmeta`, and/or the mechanics ledger (no release archives/media/private inputs). The default performs only original-object reads: exact commit/tree, literal path membership, selected blob size and SHA-1/SHA-256, reporting missing local objects. Add `--provision-public-source` only for an authorized exact approved plan on the owned canonical public shallow/partial store: verify repository/commit/tree, fetch missing donor metadata with blob:none/depth1 and only exact missing selected blob OIDs, verify again. No implicit lazy fetch, source application/checkout, ref/index change, provider call or replacement for scoped qualification. Stop if metadata, identity or terminal fetch is unconfirmed.
- Author the already selected exact donor rows before admission with `python3 -B scripts/mmc_port.py preflight CANDIDATE.json --draft-input-sha256 RAW_CANDIDATE_SHA --draft-public-source-plan PLAN.json`. It writes only a new canonical sorted standard plan (duplicate/unsafe/conflicting input refused), reports `canonical_plan_raw_sha256` for separate independent review and the ordinary strict preflight above, and does not read Git, provision objects or establish source authority. Optionally pass `--cofit-inventory ROWS.json --cofit-inventory-sha256 RAW_INVENTORY_SHA` for explicit regular mod Git rows `{path,mode,git_blob,bytes}` (legacy uniform `blob` key also accepted). The expected inventory reports distinct `git_tree_metadata_tsv` (mode/kind/OID/size/path), `git_content_oid_size_tsv` (path/mode/OID/size), `crate_path_mode_blob_json` and `crate_path_mode_blob_size_json` byte counts and SHA-256. Never substitute one digest domain for another or treat them as actual evidence: the materializer must independently verify actual blob OIDs, sizes and membership, then use the same `port_delta.cofit_git_row_digests` on its observed selected rows. This is no resource selection, body fetch, source application or provider call.
  For an explicit local public cofit, the same draft accepts `--cofit-scope SCOPE.json --cofit-scope-sha256 RAW_SCOPE_SHA --cofit-scope-root ROOT`. The pinned scope has `version:1, repo, head, rootTree, control_custody, product_roots, selected_rows`: the custody is the independently verified separate control snapshot's `{head,tree,rows:[[path,oid,bytes,sha256]]}`, product roots are explicit `mods/<crate>` paths, and the selected union rows are `{path,mode,oid}`. With local exact Git already available, `port_delta.cofit_scope_receipt` derives `control_full`, `control_scripts`, and `control_non_scripts` from the same production-control selection and reports the custody's path/mode/OID/size TSV as `git_content_oid_size_tsv`; never compare the whole custody count with the scripts count. The separate `selected_union.path_mode_oid_json` uses sorted compact path/mode/OID JSON, not the crate JSON with a blob field. The selected product's ordinary Rust paths and literal recursively referenced standalone `shared/*.rs` must match exactly; do not inherit an earlier product's standalone helpers or relabel them as common. Nested shared crate inputs remain separate. Optional mod inventory pins must match explicit selected product rows and keep the four named domains above. The explicit scope only reads existing exact local Git metadata and selected Rust/Cargo source; it neither fetches nor applies objects, establishes reviewed source authority or verifies all content. Future materializers compare the same helper's named values after independently verifying their actual full custody and selected source. Without the explicit scope, the draft still does not read Git. Neither report is admission, package, runtime or gameplay proof.
  If a separately reviewed selected union contains tracked nested ordinary Git text controls, optionally declare `selected_git_text_controls:[{path,mode:"100644",oid}]` on that same cofit scope. Only exact nested .gitignore or .gitattributes leaves with ordinary nonhidden ancestors outside the old scripts/control domain are accepted; match their selected union rows and direct donor Git mode/blob/OID metadata exactly. The distinct `selected_git_text_controls` report does not alter the old C or selected union encoding, and verifies no body, general hidden path, product membership, package or admission. Without the explicit list, those nested paths remain rejected.
  If the exact product donor also changes the mechanics ledger while the independently verified old control snapshot remains intact, optionally add `selected_product_ledger: {path:"docs/MECHANICS.md",mode:"100644",oid,bytes,sha256}` to the explicit scope. It must be the exact separately reviewed candidate donor row at the same head/tree; the local selected union and donor Git metadata/body must agree. The `selected_product_ledger` report keeps old C and new selected body pins distinct, and the three control domains remain the old independently verified C. All other control rows still match exactly, an unchanged or missing explicit ledger is not an exception, and the ordinary no-option mode rejects divergence. This supports the exact ledger only, not arbitrary document or control overrides; preserve independent actual donor admission and the separately pinned expected source report.
- For a fresh scoped controller, bind repeated metadata assertions once before freezing the controller/runner. Use existing standalone `port_delta.scoped_controller_metadata_contract(ROOT, EXPECTED, expected_sha256=REVIEWED_SHA, receipt_bytes=RAW_RECEIPTS)`. Review and pin `canonical_scoped_metadata(EXPECTED)` first; it rejects Python-only tuples and non-JSON values. `EXPECTED` is `{version:1,repo:"devmogged/moddedMC-rust",git:{role:{head,tree,parents:[...],subtrees:{path:tree}}},receipts:{label:{bytes,sha256,fields:{name:{path:[...],equals:VALUE}}}}}`. Bind actual exact local Git direct parent/root/dependency tree IDs, not inferred ancestry; fields use literal JSON object keys and typed equality. Use independently selected complete receipt bytes from `read_exact_receipt` (remote equality and provenance remain separate). A field `{path:["rows"],count:true}` derives the count from the independently pinned full plan array; never copy an earlier plan count or confuse the scripts count with the full controls count. Use ROOT=None for receipt-only bindings. Reuse the returned canonical JSON's named git roles and receipt values directly for both the intent and runner, rather than repeating parent/tree/receipt keys or counts in separate assertions; review the digest and keep all original actual source/auth/cap/runtime/terminal gates. This checks named metadata only, not complete source membership or package/runtime readiness. No fetch, write, provider or live controller modification; adopt on the next genuinely clean scope.
- For a new scoped materializer/plan/controller/runner/status, additionally use `port_delta.scoped_controller_authoring_binding(EXPECTED, expected_sha256=REVIEWED_SHA, donor_plan_bytes=ORIGINAL_PLAN)`. Review `canonical_scoped_metadata(EXPECTED)`: explicit version/repo/module/topic (exact old ledger caption or stable @key), donor_head/tree, donor_plan {bytes,sha256}, source_head/tree, selected_domain_name and its exact selected_domain {rows,bytes,sha256}, independently reviewed normalized absolute POSIX cache_root and exact child source_receipts, and commands {next/slice:{name,prefix,options}} (both or neither). Derive the donor row count from the original exact plan; generate the outer plan source_receipts and stage argv from the binding, never patch a copied positional vector. Generate the identical top-level `SCOPED_AUTHORING = json.loads(CANONICAL_ASCII_LITERAL)` in all four Python roles; use its identity/count/domain directly in the materializer’s existing assertions, the donor plan head/rootTree and `len(plan["rows"])`, `Path(SCOPED_AUTHORING["source_receipts"][i])` and exclusive open for its result, exact plan source_receipts assertion in controller/runner, and bound `source_readbacks[i]` in the existing status get/retain (direct or one unambiguous named alias). The separate local-only plan check `verify_scoped_controller_authoring_plan` takes exact outer plan/source bytes and independent pins; it does not verify four roles. After the ordinary source/plan review, use `verify_scoped_controller_authoring` with the same declaration/donor bytes, exact outer_plan_bytes, role_sources and independent file_pins for plan/source/controller/runner/status. The bounded literal/AST checks reject copied count, module/topic vector and source path drift before admission; no source execution, arbitrary evaluation, Git/provider calls, file writes or proof of Python control flow/reachability. Other roles keep their original independently pinned #5914/current source receipt identity/domain gates; do not duplicate a different domain. Keep all actual original gates, only next clean scopes.
- **Prepare an explicit public check manifest (no execution)**: Use `python3 -B scripts/modal_proxy.py public-check-manifest --root ROOT --commit PUBLIC_SHA --package CRATE --compile-data EXACT/PATH.json > PLAN` (repeat only separately approved compile-data paths; omit for no data). This reads the pinned public Git metadata and exact workspace manifests, targets, selected local dependency roots, Rust sources and licenses. Literal relative `include*` paths and supported literal `concat!` inputs must match the explicit compile-data set. Direct top-level literal `#[path]` modules stay within their owning Rust closure or an exactly referenced standalone `shared/*.rs` file; those files are scanned recursively. Uncertain local dependencies, unsupported module/alias or include trivia, missing declared licenses, selected build scripts or unlisted data fail closed. Inspect the sorted rows, selected roots and `compileDataSHA`, and hash the saved plan's actual bytes before the separate explicitly authorized `public-check`. Preparing a manifest does not admit a provider job or authorize its inputs.
- **Explicit single-writer build CPU headroom**: At a clean local-only worker start, set `MMC_PORT_BUILD_SLOTS=1` and optionally `MMC_PORT_BUILD_CPU_CAP=N` (for example `4` on a measured 8-CPU host). The worker uses the same reduced reservation for a pure build and its nested Cargo, Rayon and importer jobs, retains the one unchanged shared target writer, and can admit independent Native or Stock jobs only within the existing capacity and ownership gates. Unset, invalid, multi-slot, remote and mixed-cohort settings keep the former reservation; unknown memory or tight disk cannot open new overlap. This is a worker-startup setting, not a submission hint or OS CPU quota; keep the ordinary reviewed commands without larger explicit nested job overrides. Never change a live worker or its claims to apply it.
- Set `MMC_PORT_JOBS=4` for up to four shared workers in `scripts/port_suite.py` and `scripts/port_batch.py --verify-actions` / `--verify-client`. Use `-j 4` for a manual width on a dedicated machine.
- For real-client runs on Linux, set `MMC_CLIENT_SLOTS=4` and `MMC_CLIENT_GRADLE_DAEMON=1`, and use `moddedmc-harness client-batch <s1> <s2> ...` to reuse one warm Minecraft 26.3 client JVM across compatible scenarios.
