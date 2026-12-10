# Verify opaque release pixels at the actual 1280x720, GUI-scale-2 heart slots.
# The original art is read locally, never stored in the repository.
param(
    [Parameter(Mandatory)][string]$RunDir,
    [Parameter(Mandatory)][string]$ReleaseJar,
    [switch]$Hardcore,
    [switch]$ExtendedReconnect,
    [switch]$Damage
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem,System.Drawing
if ((Get-FileHash -LiteralPath $ReleaseJar).Hash -ne '131E205CE3EED384D701B336D8A0D4A671108ED56B6EFF6014F0E407DB2997F0') {
    throw 'Expected pinned Alexs Caves 2.0.2 release JAR'
}
$zip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $ReleaseJar).Path)
$stream = $zip.GetEntry('assets/alexscaves/textures/misc/potion_effect_hud_overlays.png').Open()
$atlas = [Drawing.Bitmap]::new($stream)
try {
    if ($atlas.Width -ne 32 -or $atlas.Height -ne 32) { throw 'Unexpected atlas dimensions' }
    function Open-Frame([string]$Name) {
        $path = Join-Path $RunDir "client/screenshots/$Name.png"
        $frame = [Drawing.Bitmap]::new((Resolve-Path -LiteralPath $path).Path)
        if ($frame.Width -ne 1280 -or $frame.Height -ne 720) {
            $frame.Dispose()
            throw "Unexpected framebuffer size: $Name"
        }
        return $frame
    }
    function Add-Tile($Mask, [int]$X, [int]$Y, [int]$U, [int]$V, [switch]$Interior) {
        for ($dy = 0; $dy -lt 9; $dy++) {
            for ($dx = 0; $dx -lt 9; $dx++) {
                if ($Interior -and ($dx -eq 0 -or $dx -eq 8)) { continue }
                if ($V + $dy -ge 32) { continue }
                $color = $atlas.GetPixel($U + $dx, $V + $dy)
                if ($color.A -eq 0) { continue }
                if ($color.A -ne 255) { throw 'Expected opaque or transparent release pixels' }
                $Mask[($Y + $dy) * 640 + $X + $dx] = $color.ToArgb()
            }
        }
    }
    function Add-Heart($Mask, [int]$X, [int]$Y, [int]$Halves, [int]$V, [switch]$Interior) {
        Add-Tile $Mask $X $Y 0 ($V + 18) -Interior:$Interior
        if ($Halves -gt 0) {
            $u = if ($Halves -eq 1) { 9 } else { 0 }
            Add-Tile $Mask $X $Y $u $V -Interior:$Interior
        }
    }
    function Count-Mismatch($Frame, $Mask) {
        $bad = 0
        foreach ($key in $Mask.Keys) {
            $x = 2 * ($key % 640)
            $y = 2 * [Math]::Floor($key / 640)
            for ($dy = 0; $dy -lt 2; $dy++) {
                for ($dx = 0; $dx -lt 2; $dx++) {
                    if ($Frame.GetPixel($x + $dx, $y + $dy).ToArgb() -ne $Mask[$key]) { $bad++ }
                }
            }
        }
        return $bad
    }
    function Assert-Overlay([string]$Name, [int]$MaxHealth, [int]$Health, [int]$Absorption, [int]$V) {
        $frame = Open-Frame $Name
        try {
            $regular = [int][Math]::Ceiling($MaxHealth / 2.0)
            $total = $regular + [int][Math]::Ceiling($Absorption / 2.0)
            $rows = [int][Math]::Ceiling($total / 10.0)
            $spacing = [Math]::Max(3, 10 - ($rows - 2))
            $mask = @{}
            for ($i = $total - 1; $i -ge 0; $i--) {
                $x = 229 + 8 * ($i % 10)
                $y = 321 - $spacing * [int][Math]::Floor($i / 10)
                $halves = if ($i -lt $regular) { $Health - 2 * $i } else { $Absorption - 2 * ($i - $regular) }
                Add-Heart $mask $x $y ([Math]::Max(0, [Math]::Min(2, $halves))) $V
            }
            $bad = Count-Mismatch $frame $mask
            if ($mask.Count -eq 0 -or $bad -ne 0) { throw "$Name mismatched $bad of $($mask.Count * 4) opaque pixels" }
            # Opaque matches alone miss texture wrap or drawing across empty atlas cells.
            # The radiation-specific colors may only occur at their expected coordinates.
            $top = 2 * (321 - $spacing * ($rows - 1))
            for ($y = $top; $y -lt 660; $y++) {
                for ($x = 458; $x -lt 620; $x++) {
                    $rgb = $frame.GetPixel($x, $y).ToArgb() -band 0xffffff
                    if ($rgb -in @(0xDDD60E, 0xD9B10E, 0x705B07)) {
                        $key = [int][Math]::Floor($y / 2) * 640 + [int][Math]::Floor($x / 2)
                        if (!$mask.ContainsKey($key)) { throw "$Name has stray release color at $x,$y" }
                    }
                }
            }
            Write-Host "$Name matched $($mask.Count * 4) release pixels"
        } finally { $frame.Dispose() }
    }
    function Assert-Clear([string]$Name) {
        $frame = Open-Frame $Name
        try {
            $colored = 0
            for ($y = 642; $y -lt 660; $y++) {
                for ($x = 458; $x -lt 620; $x++) {
                    $rgb = $frame.GetPixel($x, $y).ToArgb() -band 0xffffff
                    if ($rgb -in @(0xDDD60E, 0xD9B10E, 0x705B07)) { $colored++ }
                }
            }
            if ($colored -ne 0) { throw "$Name still has $colored radiation pixels" }
            Write-Host "$Name matched the unirradiated control"
        } finally { $frame.Dispose() }
    }
    function Assert-LowHealth {
        $frame = Open-Frame 'radiation-low-health'
        try {
            # Neighboring 9x9 tiles overlap one column; test only each interior.
            for ($i = 0; $i -lt 10; $i++) {
                $best = [int]::MaxValue
                foreach ($jitter in @(0, 1)) {
                    $mask = @{}
                    Add-Heart $mask (229 + 8 * $i) (321 + $jitter) ([Math]::Max(0, [Math]::Min(2, 3 - 2 * $i))) 0 -Interior
                    $best = [Math]::Min($best, (Count-Mismatch $frame $mask))
                }
                if ($best -ne 0) { throw "Low-health heart $i did not match either native jitter position" }
            }
            Write-Host 'Low health: all ten heart interiors matched one of the native jitter positions'
        } finally { $frame.Dispose() }
    }
    if ($Damage) {
        Assert-Overlay 'level-two-protected' 20 20 0 0
        Assert-Overlay 'level-two-nine-half-hearts' 20 19 0 0
        Assert-Overlay 'level-three-eight-half-hearts' 20 17 0 0
    } elseif ($Hardcore) {
        Assert-Overlay 'radiation-hardcore-half' 20 11 0 9
    } elseif ($ExtendedReconnect) {
        Assert-Clear 'unirradiated-full'
        Assert-Overlay 'radiation-full' 20 20 0 0
        Assert-Overlay 'radiation-half' 20 11 0 0
        Assert-Clear 'radiation-cleared'
        Assert-Overlay 'radiation-three-rows' 40 23 4 0
        Assert-Overlay 'radiation-three-rows-restored' 40 23 4 0
        Assert-LowHealth
    } else {
        Assert-Clear 'unirradiated-full'
        Assert-Overlay 'radiation-full' 20 20 0 0
        Assert-Overlay 'radiation-half' 20 11 0 0
        Assert-Overlay 'radiation-half-restored' 20 11 0 0
        Assert-Clear 'radiation-cleared'
        Assert-Overlay 'radiation-three-rows' 40 23 4 0
        Assert-LowHealth
    }
} finally {
    $atlas.Dispose()
    $stream.Dispose()
    $zip.Dispose()
}
