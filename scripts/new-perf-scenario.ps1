# Materialize a deterministic load scenario and its setup function under cache/perf.
param(
    [Parameter(Mandatory)] [ValidateSet('bots', 'tnt', 'items', 'mobs', 'hoppers', 'redstone', 'chunks', 'create-windmills', 'create-factories', 'create-trains')]
    [string]$Workload,
    [Parameter(Mandatory)] [ValidateRange(1, 50000)] [int]$Count
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$relative = "cache/perf/scenarios/$Workload-$Count"
$directory = Join-Path $root $relative
$lines = [Collections.Generic.List[string]]::new()
$setup = [Collections.Generic.List[string]]::new()
$probe = [Collections.Generic.List[string]]::new()
$x0 = 4096
$z0 = 4096
$y = 300

if ($Workload -like 'create-*') {
    if ($Count -gt 100) { throw 'The Create benchmark supports up to 100 copies of the rig' }
    $fixture, $xMin, $zMin, $xMax, $zMax = switch ($Workload) {
        'create-windmills' { 'p1-create-windmill-1000.txt', 2298, 2290, 2322, 2329 }
        'create-factories' { 'p1-create-factory-304.txt', 2198, 2184, 2249, 2201 }
        'create-trains' { 'p1-create-train-10.txt', 2432, 2434, 2520, 2466 }
    }
    $source = @(Get-Content -LiteralPath (Join-Path $root "tests/bench/$fixture") | Where-Object { $_ -and -not $_.StartsWith('#') })
    $first = [array]::IndexOf($source, 'cmd gamemode creative bench') + 1
    $last = [array]::IndexOf($source, ($source | Where-Object { $_ -match '^await \d+ tick-stats ' } | Select-Object -First 1))
    if ($first -lt 2 -or $last -le $first) { throw "Missing setup or measurement steps in $fixture" }
    foreach ($line in $source[0..($first - 1)]) {
        if ($line -notmatch '^mods ') { $lines.Add($line) }
    }
    $coordMin = [Math]::Min($xMin, $zMin)
    $coordMax = [Math]::Max($xMax, $zMax)
    for ($i = 0; $i -lt $Count; $i++) {
        # Translate both axes by the same amount so setup commands and their assertions stay paired.
        # Force the whole rig to keep ticking when the viewer moves to set up the next copy.
        $offset = 128 * $i
        $lines.Add("cmd forceload add $($xMin + $offset) $($zMin + $offset) $($xMax + $offset) $($zMax + $offset)")
        foreach ($line in $source[$first..($last - 1)]) {
            $translated = [regex]::Replace($line, '(?<!\d)\d{4}(?!\d)', {
                param($match)
                $value = [int]$match.Value
                if ($value -ge $coordMin -and $value -le $coordMax) { [string]($value + $offset) } else { $match.Value }
            })
            $lines.Add($translated)
        }
    }
    $lines.Add('wait 10')
    foreach ($line in @('bot bytes', 'await 10 \[bot\] bytes received: \d+', 'measure 60', 'bot bytes', 'await 10 \[bot\] bytes received: \d+')) { $lines.Add($line) }
} elseif ($Workload -eq 'bots') {
    if ($Count -gt 100) { throw 'The standard server fixture supports at most 100 connected players' }
    $lines.Add('start')
    for ($i = 0; $i -lt $Count; $i++) {
        $name = "bench$i"
        $x = $x0 + 512 * ($i % 10)
        $z = $z0 + 512 * [int][math]::Floor($i / 10)
        $lines.Add("botstart $name")
        $lines.Add("await 120 \[bot\] joined as $name\b")
        $lines.Add("cmd gamemode creative $name")
        $lines.Add("cmd tp $name $x $y $z")
        $lines.Add("await 60 \[bot\] teleported to .*$x.*$y.*$z")
    }
    $lines.Add('wait 20')
    for ($i = 0; $i -lt $Count; $i++) { $lines.Add("botselect bench$i"); $lines.Add('bot bytes') }
    $lines.Add('measure 60')
    for ($i = 0; $i -lt $Count; $i++) { $lines.Add("botselect bench$i"); $lines.Add('bot bytes') }
    $lines.Add('await 10 \[bot\] bytes received: \d+')
} elseif ($Workload -eq 'chunks') {
    $side = [int][math]::Sqrt($Count)
    if ($side -gt 16 -or $side * $side -ne $Count) { throw 'Chunk sweep count must be a square of 1 through 16' }
    $xEnd = $x0 + 16 * ($side - 1)
    $zEnd = $z0 + 16 * ($side - 1)
    $probe.Add('scoreboard players set loaded perf_chunks 0')
    for ($i = 0; $i -lt $Count; $i++) {
        $x = $x0 + 16 * ($i % $side)
        $z = $z0 + 16 * [int][math]::Floor($i / $side)
        $probe.Add("execute if loaded $x $y $z run scoreboard players add loaded perf_chunks 1")
    }
    $probe.Add("execute if score loaded perf_chunks matches $Count run say perf-chunks-ready")
    foreach ($line in @("datapack $relative/fixture perf", 'start', 'cmd scoreboard objectives add perf_chunks dummy',
        "timer-start generate-$Count-chunks", "cmd forceload add $x0 $z0 $xEnd $zEnd", 'await-cmd 180 perf-chunks-ready && function perf:probe',
        "timer-stop generate-$Count-chunks", 'measure 10')) { $lines.Add($line) }
} else {
    $width = 128
    $limit = if ($Workload -eq 'redstone') { 4096 } elseif ($Workload -eq 'hoppers') { 8192 } else { 50000 }
    if ($Count -gt $limit) { throw "$Workload fixture supports up to $limit units" }
    $xEnd = $x0 + $width - 1
    $zEnd = $z0 + $width - 1
    $border = [int]($Workload -eq 'mobs')
    $loadX0 = $x0 - $border
    $loadZ0 = $z0 - $border
    $loadXEnd = $xEnd + $border
    $loadZEnd = $zEnd + $border
    foreach ($line in @("datapack $relative/fixture perf", 'start', 'cmd gamerule minecraft:spawn_mobs false',
        "cmd forceload add $loadX0 $loadZ0 $loadXEnd $loadZEnd", "await-cmd 120 Test passed && execute if loaded $loadX0 $y $loadZ0 if loaded $loadXEnd $y $loadZ0 if loaded $loadX0 $y $loadZEnd if loaded $loadXEnd $y $loadZEnd",
        "cmd fill $x0 299 $z0 $xEnd 299 $zEnd minecraft:bedrock", 'await 60 Successfully filled',
        'cmd function perf:setup', 'await 180 \[.*\] perf-fixture-ready')) { $lines.Add($line) }

    if ($Workload -in 'tnt', 'items', 'mobs') {
        $type, $nbt = switch ($Workload) {
            'tnt' { 'tnt', '{fuse:200s,Tags:["perf_load"]}' }
            'items' { 'item', '{Item:{id:"minecraft:iron_ingot",count:1},Age:-32768s,PickupDelay:32767s,Tags:["perf_load"]}' }
            'mobs' { 'cow', '{PersistenceRequired:1b,Tags:["perf_load"]}' }
        }
        if ($Workload -eq 'mobs') {
            $setup.Add('gamerule minecraft:max_entity_cramming 0')
            $wallTop = $y + 2
            $setup.Add("fill $loadX0 $y $loadZ0 $loadXEnd $wallTop $loadZ0 minecraft:barrier")
            $setup.Add("fill $loadX0 $y $loadZEnd $loadXEnd $wallTop $loadZEnd minecraft:barrier")
            $setup.Add("fill $loadX0 $y $z0 $loadX0 $wallTop $zEnd minecraft:barrier")
            $setup.Add("fill $loadXEnd $y $z0 $loadXEnd $wallTop $zEnd minecraft:barrier")
        }
        for ($i = 0; $i -lt $Count; $i++) {
            $x = $x0 + 0.5 + ($i % $width)
            $z = $z0 + 0.5 + ([math]::Floor($i / $width) % $width)
            $dx = $x.ToString([Globalization.CultureInfo]::InvariantCulture)
            $dz = $z.ToString([Globalization.CultureInfo]::InvariantCulture)
            $setup.Add("summon minecraft:$type $dx $y $dz $nbt")
        }
        $lines.Add("await-cmd 10 count: $Count\b && execute if entity @e[type=minecraft:$type,tag=perf_load]")
    } elseif ($Workload -eq 'hoppers') {
        for ($remaining = $Count; $remaining -gt 0; $remaining -= $width) {
            $z = $z0 + [int][math]::Floor(($Count - $remaining) / $width) * 2
            $end = $x0 + [Math]::Min($width, $remaining) - 1
            $setup.Add("fill $x0 $y $z $end $y $z minecraft:hopper[facing=east]")
            $setup.Add("setblock $x0 301 $z minecraft:barrel{Items:[{Slot:0b,id:`"minecraft:iron_ingot`",count:64}]}")
        }
        $lines.Add("await-cmd 10 Test passed && execute if block $x0 $y $z0 minecraft:hopper[facing=east]")
    } else {
        for ($i = 0; $i -lt $Count; $i++) {
            $x = $x0 + 2 * ($i % 64)
            $z = $z0 + 2 * [int][math]::Floor($i / 64)
            $setup.Add("setblock $x $y $z minecraft:observer[facing=east]")
            $setup.Add("setblock $($x + 1) $y $z minecraft:observer[facing=west]")
        }
        $lines.Add("await-cmd 10 Test passed && execute if block $x0 $y $z0 minecraft:observer[facing=east,powered=true]")
    }
    $setup.Add('say perf-fixture-ready')
    $lines.Add('measure 60')
    if ($Workload -eq 'tnt') {
        $lines.Add('await-cmd 10 Test passed && execute unless entity @e[type=minecraft:tnt,tag=perf_load]')
    } elseif ($Workload -in 'items', 'mobs') {
        $lines.Add("await-cmd 10 count: $Count\b && execute if entity @e[type=minecraft:$type,tag=perf_load]")
    }
}
$lines.Add('stop')

if ($setup.Count -or $probe.Count) {
    $functions = Join-Path $directory 'fixture/data/perf/function'
    New-Item -ItemType Directory -Force -Path $functions | Out-Null
    [IO.File]::WriteAllText((Join-Path $directory 'fixture/pack.mcmeta'), '{"pack":{"description":"Local performance fixture","min_format":[104,0],"max_format":[104,0]}}')
    if ($setup.Count) { [IO.File]::WriteAllLines((Join-Path $functions 'setup.mcfunction'), $setup) }
    if ($probe.Count) { [IO.File]::WriteAllLines((Join-Path $functions 'probe.mcfunction'), $probe) }
} else {
    New-Item -ItemType Directory -Force -Path $directory | Out-Null
}
$scenario = Join-Path $directory 'scenario.txt'
[IO.File]::WriteAllLines($scenario, $lines)
Write-Output $scenario
