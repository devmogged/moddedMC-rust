# Synthetic report controls only; this does not launch Minecraft or claim parity.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$root = Split-Path $PSScriptRoot -Parent
$base = Join-Path $root ('cache/client-compare-test-' + [Guid]::NewGuid().ToString('N'))
[IO.Directory]::CreateDirectory($base) | Out-Null
$scenario = Join-Path $base 'fixture.txt'
$lines = @(
    'idmap create:moddedmc/display/shaft/2 create:block/shaft',
    'client assert_model {"expected":"create:moddedmc/display/shaft/2"}',
    'client assert_render_state_changes {}',
    'client assert_result {"pointer":"/observed_change","equals":true}',
    'client read_screen',
    'client screenshot {"name":"test","hide_hud":true}',
    'live 1000',
    'freeze'
)
[IO.File]::WriteAllLines($scenario, $lines)
$paths = @{}
function Save-Frame([string]$Path, [Drawing.Color]$Color) {
    $frame = New-Object Drawing.Bitmap 1280,720
    try {
        $graphics = [Drawing.Graphics]::FromImage($frame)
        try { $graphics.Clear($Color) } finally { $graphics.Dispose() }
        $frame.Save($Path)
    } finally { $frame.Dispose() }
}
foreach ($side in @('subject','reference')) {
    $dir = Join-Path $base $side
    [IO.Directory]::CreateDirectory((Join-Path $dir 'client/screenshots')) | Out-Null
    $paths[$side] = Join-Path $dir 'report.json'
    Save-Frame (Join-Path $dir 'client/screenshots/test.png') ([Drawing.Color]::FromArgb(100,100,100))
    $id = if ($side -eq 'subject') {'create:moddedmc/display/shaft/2'} else {'create:block/shaft'}
    $steps = @(
        @{line=2;step=$lines[1];status='PASS';result=@{model=$id;missing=$false}},
        @{line=3;step=$lines[2];status='PASS';result=@{observed_change=$true}},
        @{line=4;step=$lines[3];status='PASS';result=$true},
        @{line=5;step=$lines[4];status='PASS';result=@{title='Toolbox';container_id=1;slots=@(@{item='minecraft:iron_ingot';count=5});cursor=@{item='minecraft:air';count=0}}},
        @{line=6;step=$lines[5];status='PASS';result=@{path='screenshots/test.png';hide_hud=$true;terrain=@{ready=$true};camera=@{pos=@(0.5,151.62,-3.5);yaw=0;pitch=15.64}}},
        @{line=7;step=$lines[6];status='PASS';result=@{timeout_ms=1000}},
        @{line=8;step=$lines[7];status='PASS';result=@{live_ticks=if ($side -eq 'subject') {10} else {15}}}
    )
    @{scenario=$scenario;directory=$dir;status='PASS';steps=$steps;artifacts=@('client/screenshots/test.png');metrics=@{}} | ConvertTo-Json -Depth 15 | Set-Content -LiteralPath $paths[$side] -Encoding UTF8
}
function Test-Compare([int]$ExpectedCode) {
    $raw = & powershell -NoProfile -File (Join-Path $PSScriptRoot 'client-compare.ps1') -Scenario $scenario -SubjectReport $paths.subject -ReferenceReport $paths.reference
    if ($LASTEXITCODE -ne $ExpectedCode) { throw "Expected $ExpectedCode; got $LASTEXITCODE; $raw" }
    return (Get-Content (Join-Path (Split-Path $paths.subject -Parent) 'differential/comparison.json') -Raw | ConvertFrom-Json)
}
function Save-Report($Report, [string]$Side) {
    $Report | ConvertTo-Json -Depth 15 | Set-Content -LiteralPath $paths[$Side] -Encoding UTF8
}
$pass = Test-Compare 2
if ($pass.status -ne 'MANUAL_REVIEW' -or $pass.semantic_status -ne 'PASS' -or !$pass.frames[0].within_tolerance -or $pass.frames[0].mean_absolute_rgb -ne 0) { throw 'Equal evidence did not compare' }
$reference = Get-Content $paths.reference -Raw | ConvertFrom-Json
$reference.steps[6].result.live_ticks = 0; Save-Report $reference reference
$bad = Test-Compare 1
if (($bad.comparisons | Where-Object command -eq 'freeze').match) { throw 'Empty live window passed' }
$reference.steps[6].result.live_ticks = 15; Save-Report $reference reference
$reference.steps[0].result.model = 'create:block/cogwheel'; Save-Report $reference reference
$bad = Test-Compare 1
if ($bad.comparisons[0].match) { throw 'Wrong model passed' }
$reference.steps[0].result.model = 'create:block/shaft'; Save-Report $reference reference
$subject = Get-Content $paths.subject -Raw | ConvertFrom-Json
$subject.steps[0].result.model = 'create:block/shaft'; Save-Report $subject subject
$bad = Test-Compare 1
if ($bad.comparisons[0].match) { throw 'Reference model on subject passed' }
$subject.steps[0].result.model = 'create:moddedmc/display/shaft/2'; Save-Report $subject subject
$subject.steps[3].result.slots[0].count = 0; Save-Report $subject subject
$reference.steps[3].result.slots[0].count = 0; Save-Report $reference reference
$bad = Test-Compare 1
if ($bad.comparisons[3].match) { throw 'Missing expected inventory stack passed' }
$subject.steps[3].result.slots[0].count = 5; Save-Report $subject subject
$reference.steps[3].result.slots[0].count = 5; $reference.steps[4].result.camera.yaw = 10; Save-Report $reference reference
$bad = Test-Compare 1
if ($bad.frames[0].camera_match) { throw 'Wrong camera passed' }
$reference.steps[4].result.camera.yaw = 0; Save-Report $reference reference
 $reference.steps[4].result.terrain.ready = $false; Save-Report $reference reference
$bad = Test-Compare 1
if (!$bad.errors -or $bad.frames.Count) { throw 'Unready terrain passed' }
$reference.steps[4].result.terrain.ready = $true; Save-Report $reference reference
Save-Frame (Join-Path $reference.directory 'client/screenshots/test.png') ([Drawing.Color]::White)
$different = Test-Compare 2
if ($different.frames[0].within_tolerance -or $different.frames[0].changed_fraction -ne 1) { throw 'Gross visual difference missed' }
Write-Host "Synthetic comparison controls passed: $base"
