# Run the same graphical scenario sequentially against the native and Java servers.
# The harness owns each server, client, token, lock and retained report.
[CmdletBinding(DefaultParameterSetName='Run')]
param(
    [Parameter(ParameterSetName='Run')] [string]$Harness = 'engine/target/pack/moddedmc-harness.exe',
    [Parameter(ParameterSetName='Run', Mandatory)] [string]$Subject,
    [Parameter(ParameterSetName='Run', Mandatory)] [string]$SubjectMods,
    [Parameter(ParameterSetName='Run')] [string]$OracleDescriptor,
    [Parameter(ParameterSetName='Run')] [ValidateRange(1024,65534)] [int]$Port = 25650,
    [Parameter(ParameterSetName='Run')] [ValidateRange(1000,1800000)] [int]$StartupTimeoutMs = 300000,
    [Parameter(ParameterSetName='Run')] [switch]$Uncapped,
    [Parameter(ParameterSetName='Compare', Mandatory)] [string]$SubjectReport,
    [Parameter(ParameterSetName='Compare', Mandatory)] [string]$ReferenceReport,
    [string]$Scenario = 'tests/client/create/differential-kinetics-toolbox.txt',
    [string]$MenuTitlePattern = '(?i)toolbox$',
    [string]$MenuItem = 'minecraft:iron_ingot',
    [ValidateRange(0,2147483647)] [int]$MenuCount = 5,
    [ValidateRange(0,1)] [double]$MeanTolerance = 0.15,
    [ValidateRange(0,1)] [double]$ChangedTolerance = 0.35,
    [ValidateRange(0,255)] [int]$ChannelTolerance = 32
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location -LiteralPath $root
$Scenario = (Resolve-Path -LiteralPath $Scenario).Path
$scenarioLines = @(Get-Content -LiteralPath $Scenario)
$ids = @{}
$inverse = @{}
foreach ($line in $scenarioLines) {
    if ($line -match '^\s*idmap\s+(\S+)\s+(\S+)\s*(?:#.*)?$') {
        if ($ids.ContainsKey($Matches[1]) -or $inverse.ContainsKey($Matches[2])) { throw 'Duplicate idmap' }
        $ids[$Matches[1]] = $Matches[2]; $inverse[$Matches[2]] = $Matches[1]
    }
}
function CanonicalId($Value) {
    if ($Value -is [string] -and $inverse.ContainsKey($Value)) { return $inverse[$Value] }
    return $Value
}
function CanonicalResult($Value) {
    if ($Value -is [array]) {
        $items = [Collections.Generic.List[object]]::new()
        foreach ($item in $Value) { $items.Add((CanonicalResult $item)) }
        return ,($items.ToArray()) # Keep empty, singleton, and nested arrays as arrays.
    }
    if ($Value -is [pscustomobject]) {
        $fields = [ordered]@{}
        foreach ($field in $Value.PSObject.Properties) {
            $fields.Add($field.Name, (CanonicalResult $field.Value))
        }
        return [pscustomobject]$fields
    }
    # The harness's reference id map rewrites exact string values, not object keys.
    if ($Value -is [string] -and ($inverse.Keys -ccontains $Value)) {
        return $inverse[$Value]
    }
    return $Value
}
function Read-Report([string]$Path) {
    $resolved = (Resolve-Path -LiteralPath $Path).Path
    $report = Get-Content -LiteralPath $resolved -Raw | ConvertFrom-Json
    if (!$report.directory -or !$report.scenario -or !$report.status) { throw 'Invalid harness report' }
    if ((Resolve-Path -LiteralPath $report.directory).Path -ne (Split-Path $resolved -Parent)) { throw 'Report directory does not match report location' }
    if ((Resolve-Path -LiteralPath $report.scenario).Path -ne $Scenario) { throw 'Report belongs to a different scenario' }
    return $report
}
function Invoke-ClientRun([string]$Program, [string]$Launcher, [string]$RunRoot, [string]$Mods) {
    $cli = @('client',$Scenario,'--subject',$Program,'--client-launcher',$Launcher,
        '--run-root',$RunRoot,'--port',[string]$Port,'--startup-timeout-ms',[string]$StartupTimeoutMs,'--json')
    if ($Mods) { $cli += @('--subject-mods',$Mods) }
    if ($Uncapped) { $cli += '--uncapped' }
    $old = $ErrorActionPreference
    try {
        $ErrorActionPreference = 'Continue'
        $raw = & $Harness @cli | Out-String
        $code = $LASTEXITCODE
    } finally { $ErrorActionPreference = $old }
    if ($code -notin @(0,1,2)) { throw "Harness exited $code ($Launcher)" }
    try { $report = $raw | ConvertFrom-Json }
    catch { throw "Harness did not produce a JSON report ($Launcher)" }
    if (!$report.directory -or !$report.status) { throw 'Invalid harness report' }
    return Read-Report (Join-Path $report.directory 'report.json')
}
if ($PSCmdlet.ParameterSetName -eq 'Run') {
    $Harness = (Resolve-Path -LiteralPath $Harness).Path
    $Subject = (Resolve-Path -LiteralPath $Subject).Path
    $SubjectMods = (Resolve-Path -LiteralPath $SubjectMods).Path
    $common = & git -C $root rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE -ne 0) { throw 'Cannot locate shared oracle cache' }
    $pinnedDescriptor = Join-Path (Split-Path $common -Parent) 'cache/harness-oracle/create-neoforge-1.21.1/oracle.json'
    if (!$OracleDescriptor) { $OracleDescriptor = $pinnedDescriptor }
    $OracleDescriptor = (Resolve-Path -LiteralPath $OracleDescriptor).Path
    # The reference launcher pins this same descriptor. Do not allow a server
    # from a different cache to be silently paired with the default client.
    if ($OracleDescriptor -ne (Resolve-Path -LiteralPath $pinnedDescriptor).Path) { throw 'Use the pinned Create oracle descriptor for this launcher' }
    $assetJar = Join-Path (Split-Path $OracleDescriptor -Parent) 'mods/create-1.21.1-6.0.10.jar'
    if ((Get-FileHash -LiteralPath $assetJar -Algorithm SHA256).Hash -ne 'EF87FE5709F1BA1F5B8BB20A2925B5AFB4669E178FD6D8BF10C167759EEFE37A') { throw 'Create asset jar does not match the pinned oracle' }
    $oldAssets = $env:MODDEDMC_ASSET_JARS
    try {
        # Prefer the exact same release assets used by the reference client.
        $env:MODDEDMC_ASSET_JARS = $assetJar
        $native = Invoke-ClientRun $Subject 'scripts/client.ps1' 'target/client-differential/subject' $SubjectMods
    } finally { $env:MODDEDMC_ASSET_JARS = $oldAssets }
    $java = Invoke-ClientRun "oracle:$OracleDescriptor" 'scripts/reference-client.ps1' 'target/client-differential/reference' ''
} else {
    $native = Read-Report $SubjectReport
    $java = Read-Report $ReferenceReport
}

Add-Type -AssemblyName System.Drawing
if (-not ('ModdedMc.ClientImageDiff' -as [type])) {
    Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.Drawing.Imaging;
namespace ModdedMc {
    public sealed class ClientImageDiff {
        public double MeanAbsoluteRgb { get; private set; }
        public double ChangedFraction { get; private set; }
        public static ClientImageDiff Compare(string subject, string reference, string output, int channelTolerance) {
            using (var a = new Bitmap(subject)) using (var b = new Bitmap(reference)) {
                if (a.Width != 1280 || a.Height != 720 || b.Width != 1280 || b.Height != 720)
                    throw new ArgumentException("Expected two 1280x720 frames");
                long sum = 0, changed = 0, count = (long)a.Width * a.Height;
                for (int y = 0; y < a.Height; y++) for (int x = 0; x < a.Width; x++) {
                    Color p = a.GetPixel(x,y), q = b.GetPixel(x,y);
                    int r = Math.Abs(p.R-q.R), g = Math.Abs(p.G-q.G), z = Math.Abs(p.B-q.B);
                    sum += r+g+z;
                    if (Math.Max(r,Math.Max(g,z)) > channelTolerance) changed++;
                }
                using (var side = new Bitmap(a.Width+b.Width, a.Height+32)) using (var graphics = Graphics.FromImage(side)) {
                    graphics.Clear(Color.FromArgb(30,30,30));
                    graphics.DrawString("SUBJECT - Minecraft 26.4.1",SystemFonts.DefaultFont,Brushes.White,8,8);
                    graphics.DrawString("REFERENCE - Minecraft 1.21.1 / Create 6.0.10",SystemFonts.DefaultFont,Brushes.White,a.Width+8,8);
                    graphics.DrawImageUnscaled(a,0,32); graphics.DrawImageUnscaled(b,a.Width,32);
                    side.Save(output, ImageFormat.Png);
                }
                return new ClientImageDiff { MeanAbsoluteRgb = sum/(count*3.0*255), ChangedFraction = changed/(double)count };
            }
        }
    }
}
'@
}
function FramePath($Report, $Step) {
    if ($Step.result.path -notmatch '^screenshots/([A-Za-z0-9_-]{1,80})\.png$') { throw 'Invalid screenshot path' }
    $name = $Matches[1]
    $requested = ($Step.step.Substring($Step.step.IndexOf('{')) | ConvertFrom-Json).name
    if ($name -cne $requested) { throw 'Screenshot path does not match scenario request' }
    $relative = "client/screenshots/$name.png"
    if (($Report.artifacts -replace '\\','/') -notcontains $relative) { throw "Unretained screenshot: $relative" }
    return (Resolve-Path -LiteralPath (Join-Path $Report.directory $relative)).Path
}
function CameraDistance($A, $B) {
    if (@($A.pos).Count -ne 3 -or @($B.pos).Count -ne 3 -or $null -eq $A.yaw -or $null -eq $B.yaw -or $null -eq $A.pitch -or $null -eq $B.pitch) { throw 'Camera evidence missing' }
    $sum = 0.0
    for ($i=0; $i -lt 3; $i++) { $sum += [Math]::Pow([double]$A.pos[$i]-[double]$B.pos[$i],2) }
    $yaw = [Math]::Abs(([double]$A.yaw-[double]$B.yaw) % 360)
    return [ordered]@{ position_blocks=[Math]::Sqrt($sum); yaw_degrees=[Math]::Min($yaw,360-$yaw); pitch_degrees=[Math]::Abs([double]$A.pitch-[double]$B.pitch) }
}
function InventoryTotals($Menu, [bool]$Reference) {
    $counts = @{}
    foreach ($slot in $Menu.slots) {
        if ($slot.count -gt 0) {
            $id = if ($Reference) { CanonicalId $slot.item } else { $slot.item }
            $counts[$id] = [int64]$counts[$id]+[int64]$slot.count
        }
    }
    return $counts
}
function SameTotals($A,$B) {
    if ($A.Count -ne $B.Count) { return $false }
    foreach ($key in $A.Keys) { if (!$B.ContainsKey($key) -or $A[$key] -ne $B[$key]) { return $false } }
    return $true
}

$output = Join-Path $native.directory 'differential'
New-Item -ItemType Directory -Path $output -Force | Out-Null
$comparisons = @(); $frames = @(); $errors = @()
if ($native.status -ne 'PASS' -or $java.status -ne 'PASS') {
    $errors += "Run statuses: subject=$($native.status), reference=$($java.status)"
}
if (@($native.steps).Count -ne @($java.steps).Count) { $errors += 'Step counts differ' }
$expectedLines = @()
for ($i=0; $i -lt $scenarioLines.Count; $i++) {
    if ($scenarioLines[$i].Trim() -match '^(start|stop|restart|cmd|probe|expect|tick|bot|client|client-step|live|freeze)(?:\s|$)') { $expectedLines += ($i+1) }
}
if ((@($native.steps.line) -join ',') -ne ($expectedLines -join ',') -or (@($java.steps.line) -join ',') -ne ($expectedLines -join ',')) { $errors += 'Reports do not cover every executable scenario line exactly once' }
$limit = [Math]::Min(@($native.steps).Count,@($java.steps).Count)
for ($i=0; $i -lt $limit; $i++) {
    $a=$native.steps[$i]; $b=$java.steps[$i]
    if ($a.line -ne $b.line -or $a.step -cne $b.step) { $errors += "Step identity differs at index $i"; continue }
    if ($a.line -lt 1 -or $a.line -gt $scenarioLines.Count -or $a.step -cne $scenarioLines[$a.line-1].Trim()) { $errors += "Retained step no longer matches scenario at line $($a.line)"; continue }
    if ($a.status -ne 'PASS' -or $b.status -ne 'PASS') { $errors += "Step $($a.line): subject=$($a.status), reference=$($b.status)"; continue }
    if ($a.step -ceq 'freeze') {
        $same = ($a.result.live_ticks -gt 0 -and $b.result.live_ticks -gt 0)
        $comparisons += [ordered]@{line=$a.line;command='freeze';match=[bool]$same;detail=@{subject_live_ticks=$a.result.live_ticks;reference_live_ticks=$b.result.live_ticks}}
        if (!$same) { $errors += "Missing positive live tick counts at line $($a.line)" }
        continue
    }
    if ($a.step -notmatch '^client(?:-step\s+\d+)?\s+(\w+)') { continue }
    $command=$Matches[1]; $same=$true; $detail=$null
    switch ($command) {
        'wait_resource_pack' {
            # The native subject depends on a downloaded pack, the reference
            # has local mod assets. Reload completion is comparable; loaded
            # is deliberately not the same across these adapters.
            $same = ($a.result.reload_completed -eq $true -and $b.result.reload_completed -eq $true -and $a.result.loaded -eq $true)
            $detail = @{subject_loaded=$a.result.loaded;reference_loaded=$b.result.loaded;subject_pack_ids=$a.result.pack_ids;reference_pack_ids=$b.result.pack_ids}
        }
        'wait_chunks' {
            $same = ($a.result.ready -eq $true -and $b.result.ready -eq $true)
            $detail = @{subject=$a.result;reference=$b.result}
        }
        'camera' {
            try {
                $detail=CameraDistance $a.result $b.result
                $same=($detail.position_blocks -le 0.15 -and $detail.yaw_degrees -le 1.0 -and $detail.pitch_degrees -le 1.0)
            } catch { $same=$false; $detail=$_.Exception.Message }
        }
        'assert_model' {
            $expected = if ($a.step.Contains('{')) { ($a.step.Substring($a.step.IndexOf('{')) | ConvertFrom-Json).expected } else { $null }
            $expectedReference = if ($expected -and $ids.ContainsKey($expected)) { $ids[$expected] } else { $expected }
            $same = ($a.result.missing -eq $false -and $b.result.missing -eq $false -and $a.result.model -and ($a.result.model -ceq (CanonicalId $b.result.model)) -and (!$expected -or ($a.result.model -ceq $expected -and $b.result.model -ceq $expectedReference)))
            $detail = @{subject=$a.result.model;reference=$b.result.model}
        }
        'assert_render_state_changes' {
            $same = ($a.result.observed_change -eq $true -and $b.result.observed_change -eq $true)
            $detail = @{subject=$a.result.observed_change;reference=$b.result.observed_change}
        }
        'assert_result' {
            $left = ConvertTo-Json -InputObject $a.result -Depth 20 -Compress
            $right = ConvertTo-Json -InputObject (CanonicalResult $b.result) -Depth 20 -Compress
            $same = ($left -ceq $right)
            $detail = @{subject=$a.result;reference=$b.result}
        }
        'read_screen' {
            $left=InventoryTotals $a.result $false; $right=InventoryTotals $b.result $true
            $same=($a.result.title -match $MenuTitlePattern -and $b.result.title -match $MenuTitlePattern -and $null -ne $a.result.container_id -and $null -ne $b.result.container_id -and $a.result.slots.Count -gt 0 -and $b.result.slots.Count -gt 0 -and (SameTotals $left $right) -and $null -ne $a.result.cursor -and $null -ne $b.result.cursor -and $a.result.cursor.item -ceq (CanonicalId $b.result.cursor.item) -and $a.result.cursor.count -eq $b.result.cursor.count -and [int64]$left[$MenuItem] -eq $MenuCount -and [int64]$right[$MenuItem] -eq $MenuCount)
            $detail=@{subject_title=$a.result.title;reference_title=$b.result.title;subject_slots=$a.result.slots.Count;reference_slots=$b.result.slots.Count;subject_items=$left;reference_items=$right}
        }
        'screenshot' {
            try {
                $left=FramePath $native $a; $right=FramePath $java $b
                $request=($a.step.Substring($a.step.IndexOf('{')) | ConvertFrom-Json)
                if ($request.hide_hud -eq $true -and ($a.result.hide_hud -ne $true -or $b.result.hide_hud -ne $true)) { throw 'Requested HUD suppression not observed' }
                if ($request.wait_chunks -ne $false -and ($a.result.terrain.ready -ne $true -or $b.result.terrain.ready -ne $true)) { throw 'Terrain readiness missing from capture evidence' }
                $camera=CameraDistance $a.result.camera $b.result.camera
                $cameraOk=($camera.position_blocks -le 0.15 -and $camera.yaw_degrees -le 1.0 -and $camera.pitch_degrees -le 1.0)
                $file="frame-$($a.line).png"
                $diff=[ModdedMc.ClientImageDiff]::Compare($left,$right,(Join-Path $output $file),$ChannelTolerance)
                $frames += [ordered]@{line=$a.line;subject=$left;reference=$right;side_by_side=$file;camera=$camera;camera_match=$cameraOk;mean_absolute_rgb=$diff.MeanAbsoluteRgb;changed_fraction=$diff.ChangedFraction;within_tolerance=($cameraOk -and $diff.MeanAbsoluteRgb -le $MeanTolerance -and $diff.ChangedFraction -le $ChangedTolerance);status='MANUAL_REVIEW'}
                if (!$cameraOk) { $errors += "Camera mismatch at line $($a.line)" }
            } catch { $errors += "Screenshot line $($a.line): $_" }
            continue
        }
        default {
            if ($command.StartsWith('assert_')) { $same=$false; $detail='No cross-version comparison implemented for this assertion' }
            else { continue }
        }
    }
    $comparisons += [ordered]@{line=$a.line;command=$command;match=[bool]$same;detail=$detail}
    if (!$same) { $errors += "Semantic mismatch at line $($a.line): $command" }
}
if (!$comparisons.Count) { $errors += 'No paired semantic observations' }
if (!$frames.Count) { $errors += 'No paired screenshots' }
$status = if ($native.status -eq 'FAIL' -or $java.status -eq 'FAIL') {'FAIL'} elseif ($native.status -ne 'PASS' -or $java.status -ne 'PASS') {'BLOCKED'} elseif ($errors.Count) {'FAIL'} else {'MANUAL_REVIEW'}
$report = [ordered]@{
    scenario=$Scenario; scenario_sha256=(Get-FileHash -LiteralPath $Scenario -Algorithm SHA256).Hash
    subject_report=(Join-Path $native.directory 'report.json');reference_report=(Join-Path $java.directory 'report.json')
    subject_status=$native.status; reference_status=$java.status; status=$status
    semantic_status=if ($errors.Count) {'NOT_PASSED'} else {'PASS'}
    errors=$errors; comparisons=$comparisons; frames=$frames
    tolerance=@{mean_absolute_rgb=$MeanTolerance;changed_fraction=$ChangedTolerance;channel_difference=$ChannelTolerance;position_blocks=0.15;angle_degrees=1.0}
    subject_metrics=$native.metrics; reference_metrics=$java.metrics
}
$json=$report | ConvertTo-Json -Depth 20
$path=Join-Path $output 'comparison.json'
[IO.File]::WriteAllText($path,$json,[Text.UTF8Encoding]::new($false))
Write-Output $json
Write-Host "Comparison: $path"
if ($status -eq 'FAIL') { exit 1 }
exit 2 # Successful semantic comparison still needs visual review.
