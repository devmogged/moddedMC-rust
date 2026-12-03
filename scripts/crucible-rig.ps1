# Convert the approved release's block geometry and Java animation keyframes locally.
function Add-CrucibleRig($files, [string] $assets, [string] $sourceRoot) {
    $animationFile = Join-Path $sourceRoot 'java/com/leon/saintsdragons/client/model/block/DraconicCrucibleAnimations.java'
    $modelFile = Join-Path $sourceRoot 'resources/assets/saintsdragons/models/block/draconic_crucible.json'
    if (!(Test-Path -LiteralPath $animationFile) -or !(Test-Path -LiteralPath $modelFile)) {
        Write-Warning 'Crucible rig source absent; retaining static block display.'
        return
    }
    $animations = [ordered]@{}
    foreach ($line in [IO.File]::ReadLines($animationFile)) {
        if ($line -match 'AnimationDefinition (OPEN|CLOSE) = AnimationDefinition.Builder.withLength\(([\d.]+)F\)') {
            $clip = $Matches[1].ToLowerInvariant()
            $animations[$clip] = [ordered]@{ loop = 'hold_on_last_frame'; animation_length = [double]$Matches[2]; bones = [ordered]@{} }
        } elseif ($line -match 'addAnimation\("([^"]+)", new AnimationChannel\(AnimationChannel.Targets.ROTATION') {
            $bone = $Matches[1]
            $animations[$clip].bones[$bone] = @{ rotation = [ordered]@{} }
        } elseif ($line -match 'new Keyframe\(([\d.]+)F, KeyframeAnimations\.degreeVec\((-?[\d.]+)F, (-?[\d.]+)F, (-?[\d.]+)F\), AnimationChannel.Interpolations.LINEAR') {
            $animations[$clip].bones[$bone].rotation[$Matches[1]] = @{ vector = @([double]$Matches[2], [double]$Matches[3], [double]$Matches[4]) }
        }
    }
    foreach ($clip in @('open','close')) {
        if ($animations[$clip].bones.Count -ne 2) { throw "Unexpected crucible $clip animation." }
        $idle = [ordered]@{ loop = $true; animation_length = 1.0; bones = [ordered]@{} }
        foreach ($bone in $animations[$clip].bones.Keys) {
            $frames = $animations[$clip].bones[$bone].rotation
            if ($frames.Count -lt 2) { throw "Missing crucible $clip/$bone keyframes." }
            $last = $frames[[string](@($frames.Keys)[-1])]
            # Java clamps to the last keyframe even when the channel ends
            # before the one-second animation (CLOSE ends at 0.4167 s).
            $frames['1.0'] = $last
            $idle.bones[$bone] = @{ rotation = @{ '0.0' = $last } }
        }
        $animations["${clip}_idle"] = $idle
    }
    $model = Get-Content -LiteralPath $modelFile -Raw | ConvertFrom-Json
    $root = $model.groups[0]
    $bones = @(@{ name = $root.name; pivot = @(0,0,0) })
    foreach ($group in $root.children) {
        $p = $group.origin
        $cubes = @()
        foreach ($index in $group.children) {
            $element = $model.elements[$index]
            $a = $element.from; $b = $element.to
            $uv = @{}
            foreach ($face in $element.faces.PSObject.Properties) {
                $f = $face.Value.uv
                $uv[$face.Name] = @{ uv = @(($f[0]*8),($f[1]*8)); uv_size = @((($f[2]-$f[0])*8),(($f[3]-$f[1])*8)) }
            }
            $cube = @{ origin = @(($a[0]-8),($a[1]-8),($a[2]-8)); size = @(($b[0]-$a[0]),($b[1]-$a[1]),($b[2]-$a[2])); uv = $uv }
            if ($element.rotation -and $element.rotation.angle -ne 0) {
                $o = $element.rotation.origin
                $cube.pivot = @(($o[0]-8),($o[1]-8),($o[2]-8))
                $r = @(0,0,0)
                $r[@{x=0;y=1;z=2}[$element.rotation.axis]] = $element.rotation.angle
                $cube.rotation = $r
            }
            $cubes += $cube
        }
        $bones += @{ name = $group.name; parent = $root.name; pivot = @(($p[0]-8),($p[1]-8),($p[2]-8)); cubes = $cubes }
    }
    if ($bones.Count -ne 4) { throw 'Unexpected crucible bone hierarchy.' }
    $geometry = @{ format_version = '1.12.0'; 'minecraft:geometry' = @(@{
        description = @{ identifier = 'geometry.draconic_crucible'; texture_width = 128; texture_height = 128; visible_bounds_width = 3; visible_bounds_height = 3; visible_bounds_offset = @(0,0,0) }
        bones = $bones
    }) }
    $files["$assets/geckolib/models/block/draconic_crucible.geo.json"] = $geometry | ConvertTo-Json -Depth 20 -Compress
    $files["$assets/geckolib/animations/block/draconic_crucible.animation.json"] = @{ format_version = '1.8.0'; animations = $animations } | ConvertTo-Json -Depth 20 -Compress
    for ($index = 0; $index -lt 8; $index++) {
        $lit = $index -ge 4
        $rig = @{
            geometry = 'saintsdragons:block/draconic_crucible'; animations = 'saintsdragons:block/draconic_crucible'
            texture = $(if ($lit) { 'saintsdragons:textures/block/draconic_crucible_active.png' } else { 'saintsdragons:textures/block/draconic_crucible.png' })
            clip = $(if ($lit) { 'close_idle' } else { 'open_idle' }); transition_ticks = 0; author = 'Leon Saint'
        }
        if ($lit) { $rig.loop_sound = @{ id = 'saintsdragons:draconic_crucible_smelting'; volume = 0.65; pitch = 1.0 } }
        $files["$assets/moddedmc/rigs/moddedmc/display/draconic_crucible/$index.json"] = $rig | ConvertTo-Json -Depth 10 -Compress
    }
}
