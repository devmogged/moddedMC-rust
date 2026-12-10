# Compare actual post-composited 1280x720 screenshots from the fixed-camera scenario.
# The head is below the sampled rectangle, so a flat recolor cannot satisfy it.
param([Parameter(Mandatory)][string]$RunDir)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$screens = Join-Path $RunDir 'client/screenshots'
function Open-Frame([string]$Name) {
    $frame = [Drawing.Bitmap]::new((Resolve-Path -LiteralPath (Join-Path $screens "$Name.png")).Path)
    if ($frame.Width -ne 1280 -or $frame.Height -ne 720) {
        $frame.Dispose()
        throw "Unexpected framebuffer size: $Name"
    }
    return $frame
}
function Compare-Region($Frame, $Baseline, [int]$X0, [int]$Y0, [int]$X1, [int]$Y1) {
    $sum = @(0.0, 0.0, 0.0)
    $changed = 0
    $count = 0
    $maxDelta = 0
    for ($y = $Y0; $y -le $Y1; $y++) {
        for ($x = $X0; $x -le $X1; $x++) {
            $p = $Frame.GetPixel($x,$y)
            $q = $Baseline.GetPixel($x,$y)
            $dr = [int]$p.R - [int]$q.R
            $dg = [int]$p.G - [int]$q.G
            $db = [int]$p.B - [int]$q.B
            $sum[0] += $dr; $sum[1] += $dg; $sum[2] += $db
            $delta = [Math]::Max([Math]::Abs($dr), [Math]::Max([Math]::Abs($dg), [Math]::Abs($db)))
            $maxDelta = [Math]::Max($maxDelta, $delta)
            if ($dg -gt 5) { $changed++ }
            $count++
        }
    }
    return [pscustomobject]@{ R=$sum[0]/$count; G=$sum[1]/$count; B=$sum[2]/$count; Fraction=$changed/$count; MaxDelta=$maxDelta }
}
$baseline = Open-Frame 'glow-baseline'
try {
    foreach ($name in @('green','blue','cleared')) {
        $frame = Open-Frame "glow-$name"
        try {
            # 2,000 background pixels directly above the head, not on the model.
            $halo = Compare-Region $frame $baseline 600 150 679 174
            $far = Compare-Region $frame $baseline 400 180 479 229
            if ($far.MaxDelta -gt 1) { throw "$name altered pixels outside the local glow" }
            switch ($name) {
                'green' {
                    if ($halo.G -lt 8 -or $halo.Fraction -lt 0.5 -or [Math]::Abs($halo.B) -gt 1 -or $halo.R -le 0 -or $halo.R -gt $halo.G * 0.35) {
                        throw "Missing green additive halo outside the silhouette: $halo"
                    }
                }
                'blue' {
                    if ($halo.G -lt 20 -or $halo.B -lt 20 -or $halo.Fraction -lt 0.5 -or [Math]::Abs($halo.G - $halo.B) -gt 1 -or [Math]::Abs($halo.R) -gt 1) {
                        throw "Missing high-amplifier cyan additive halo: $halo"
                    }
                }
                'cleared' {
                    if ($halo.MaxDelta -gt 1) { throw 'Cleared effect still changes the background' }
                }
            }
            Write-Host ("{0}: halo mean RGB delta ({1:F3},{2:F3},{3:F3}), positive-green fraction {4:P1}; distant max delta {5}" -f $name,$halo.R,$halo.G,$halo.B,$halo.Fraction,$far.MaxDelta)
        } finally { $frame.Dispose() }
    }
    # The solid wall must be pixel-identical with or without the hidden effect.
    $occluded = Open-Frame 'glow-occluded'
    $control = Open-Frame 'glow-occluded-clear'
    try {
        if ((Get-FileHash -LiteralPath (Join-Path $screens 'glow-occluded.png')).Hash -ne
            (Get-FileHash -LiteralPath (Join-Path $screens 'glow-occluded-clear.png')).Hash) {
            $delta = Compare-Region $occluded $control 0 0 1279 719
            if ($delta.MaxDelta -ne 0) { throw "Occluded effect changed the wall: $delta" }
        }
        Write-Host 'All 921,600 wall pixels are identical with and without the hidden effect.'
    } finally { $occluded.Dispose(); $control.Dispose() }
} finally { $baseline.Dispose() }
