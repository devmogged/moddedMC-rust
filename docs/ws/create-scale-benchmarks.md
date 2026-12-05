# Historical Create scale benchmarks

Historical measurements, not current performance or release acceptance. Commands below record the original experiment; use the current shared build gate for new runs.

### P1 Create scale benchmarks

Windows 11 on an i9-13900HX with 32 logical CPUs. Release server and Create archive from
`682eb404`, with the benchmark bot counter and Pumpkin `70453d595`. One stationary
26.3 bot, seed `20261126`, view distance 4, no Java packet compression. The MSPT readings
come from a complete 1,200-tick window after setup. RSS is the working set at the end of
the 60-second sample. CPU is server process time divided by wall time and 32 logical CPUs.
The bot counts TCP payload bytes including Minecraft packet framing.

| Workload | p50 MSPT | p95 MSPT | p99 MSPT | RSS (MiB) | CPU | Bytes per bot in 60 s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,000 windmill blocks at 1 RPM | 4.124 | 8.381 | 16.245 | 421.6 | 0.15% | 44,821,615 |
| 1,000 windmill blocks at 1 RPM with interpolation | 3.571 | 7.248 | 13.980 | 421.6 | 0.15% | 11,499,835 |
| 304 factory blocks at 32 RPM, eight belts carrying items | 3.023 | 5.882 | 11.376 | 422.1 | 0.12% | 3,583,256 |
| Ten scheduled carriages on a four-curve loop | 3.834 | 5.630 | 10.340 | 405.2 | 0.31% | 726,931 |

From the repository root, use the release binaries and rebuilt Create archive.

```powershell
$env:CARGO_TARGET_DIR = 'N:\mmc-target\shared'
scripts\engine.ps1 build -Profile release
scripts\pack-mod.ps1 -Crate create
$env:MODDEDMC_TICK_STATS = '1200'
$env:MODDEDMC_BOT_BENCH = '1'
$bin = Join-Path $env:CARGO_TARGET_DIR 'release'
foreach ($rig in 'windmill-1000', 'factory-304', 'train-10') {
    $name = "p1-create-$rig"
    scripts\scenario.ps1 -Scenario "tests\bench\$name.txt" -RunDir "run\$name" -Seed 20261126 -Fresh -Keep -Exe "$bin\pack-dev.exe" -BotExe "$bin\moddedmc-bot.exe"
}
```

SHA-256 for the measured artifacts

- Server `3c23ba497325c1d68815ce2e7184031fbd034ac1c3d90579eaafcf4a44adb78a`
- Bot `3a7850f231bf5117003ea5971c5e92bf33d9bba6d744fbf9ffe0938a30e7d566`
- Create archive `689ebd892f6bfc0a2406edcd20d8e6bb723e5c026534a525fe1458c03000ff3d`

A separate four-second pack-profile capture contained 82,016 Set Entity Data packets,
99.3% of the captured payload. Skipping unchanged display poses saves traffic while a
contraption is parked. At steady 1 RPM every display changes each tick. Longer display
interpolation can send fewer updates for a fixed-axis windmill, with a small chord error
between endpoints and a brief lead for players who start tracking it mid-rotation. A
companion renderer could send the block palette once and then send one pose per
contraption, with client work for rendering and the join and unload lifecycle.

At 1 RPM the windmill sends up to four ticks of rotation in each display update. The
server still advances collision every tick and sends a correction on speed changes or
stalls. The interval shrinks for faster or wider windmills to keep the predicted
endpoint within half a block of the current position. Windmills with interactive parts
and separate item displays keep their per-tick updates.

The interpolated run used the same release server and bot binaries with the updated
Create archive from `94a3f6a9` plus the interpolation change. That base adds stationary
Create content since the first sample. The rig uses none of those blocks. Both runs
tracked 1,000 displays. The bot received 74% fewer bytes per minute, with the same
measured RSS and CPU. The sample does not establish a CPU or tick-time improvement.
See the [client checklist](CLIENT-CHECKS.md#create-windmill-display-interpolation-benchmark-6b6df2ab)
for visual checks. The updated archive SHA-256 was
`9ceecd9c581d0708cdd845c8f43a931681f7a220f1ba712e21b1dd27b017866a`.

A cross-version Java baseline remains open. The 26.3 bot cannot join the NeoForge
1.21.1 Create 6.0.10 reference server with the same workload and viewer.
