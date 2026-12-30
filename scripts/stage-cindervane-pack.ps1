# Build a local 26.4.1 companion resource pack from the approved Saint's Dragons release.
param(
    [Parameter(Mandatory)] [string] $Jar,
    [string] $OutFile,
    [switch] $AllDragons,
    [string] $ReleaseSource,
    [string] $LegacyClient
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
. "$PSScriptRoot/ivy-house-legacy.ps1"
. "$PSScriptRoot/nucleus-rig.ps1"
. "$PSScriptRoot/crucible-rig.ps1"
. "$PSScriptRoot/saints-asset-notices.ps1"

# DragonRoostPoolElement.place adds a resident at the template's sleep marker.
# The native jigsaw places both entries with the same rotation and chunk clipping.
$roosts = @{
    'data/saintsdragons/structures/igni_roost_top_left.nbt' = 'saintsdragons:ignivorus'
    'data/saintsdragons/structures/varasuchus_roost.nbt' = 'saintsdragons:varasuchus'
}
function Add-RoostResident([string] $nbt, [string] $dragon) {
    # Match the pinned release's one marker. Copy only blockPos and pos, never its
    # UUID, tags or saved entity data. Latin-1 keeps each NBT byte in one char.
    $pattern = '(?s)(\x09\x00\x08entities\x0a\x00\x00\x00)\x01' +
        '(\x0a\x00\x03nbt.{0,512}?\x08\x00\x02id\x00\x10minecraft:marker' +
        '\x0b\x00\x04UUID\x00\x00\x00\x04.{16}\x09\x00\x04Tags\x08\x00\x00\x00\x01' +
        '\x00\x1asaintsdragons\.sleep_anchor\x00' +
        '(\x09\x00\x08blockPos\x03\x00\x00\x00\x03.{12}\x09\x00\x03pos\x06\x00\x00\x00\x03.{24}\x00))' +
        '(?=\x09\x00\x06blocks)'
    $markers = [regex]::Matches($nbt, $pattern)
    if ($markers.Count -ne 1) { throw "Unexpected sleep marker in $dragon roost" }
    $groups = $markers[0].Groups
    $resident = [string][char]10 + [char]0 + [char]3 + 'nbt' +
        [char]8 + [char]0 + [char]2 + 'id' + [char]0 + [char]$dragon.Length + $dragon +
        [char]1 + [char]0 + [char]13 + 'RoostResident' + [char]1 + [char]0 + $groups[3].Value
    return $nbt.Replace($markers[0].Value, ($groups[1].Value + [char]2 + $groups[2].Value + $resident))
}

# PowerShell can resolve Drawing enum constants at compile time, even on an
# untaken branch. Keep this path in a function compiled only on Windows.
function Write-IgnivorusFramesWindows($pack, $inputJar, $textureFrames) {
    foreach ($path in $textureFrames.Keys) {
        $entry = $inputJar.GetEntry($path)
        if (!$entry) { throw "Missing release flipbook $path" }
        $reader = $entry.Open()
        try {
            $bitmap = [Drawing.Bitmap]::new($reader)
            try {
                if ($bitmap.Height % 2 -ne 0) { throw "Odd flipbook height: $path" }
                $height = [int]($bitmap.Height / 2)
                foreach ($frame in 0..1) {
                    $rect = [Drawing.Rectangle]::new(0, $height * $frame, $bitmap.Width, $height)
                    $image = $bitmap.Clone($rect, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
                    try {
                        $writer = $pack.CreateEntry("$($textureFrames[$path])_frame$frame.png").Open()
                        try {
                            $buffer = [IO.MemoryStream]::new()
                            try {
                                $image.Save($buffer, [Drawing.Imaging.ImageFormat]::Png)
                                $buffer.Position = 0
                                $buffer.CopyTo($writer)
                            } finally { $buffer.Dispose() }
                        } finally { $writer.Dispose() }
                    } finally { $image.Dispose() }
                }
            } finally { $bitmap.Dispose() }
        } finally { $reader.Dispose() }
    }
}

function Write-IgnivorusFramesJava($pack, $source, $textureFrames) {
    # One headless JDK invocation for all three flipbooks, top frame first.
    $paths = @($textureFrames.Keys)
    $frames = @(& java '-Djava.awt.headless=true' "$PSScriptRoot/SplitIgnivorusFrames.java" $source @paths)
    if ($LASTEXITCODE -ne 0 -or $frames.Count -ne 2 * $paths.Count) {
        throw 'Failed to split the Ignivorus flipbooks. Use a JDK with java on PATH.'
    }
    $nextFrame = 0
    foreach ($path in $paths) {
        foreach ($frame in 0..1) {
            $bytes = [Convert]::FromBase64String($frames[$nextFrame++])
            $writer = $pack.CreateEntry("$($textureFrames[$path])_frame$frame.png").Open()
            try { $writer.Write($bytes, 0, $bytes.Length) } finally { $writer.Dispose() }
        }
    }
}

$source = (Resolve-Path -LiteralPath $Jar).Path
$releaseHash = 'f215b2da83596f94071dec419804c4969c23c3a09853d55a06bed9bf104d5e43'
if ((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -ne $releaseHash) {
    throw 'Expected the official Saint''s Dragons 1.0.0c Fabric JAR for Minecraft 1.20.1.'
}
if (-not $OutFile) {
    $name = if ($AllDragons) { 'saints-dragons' } else { 'cindervane' }
    $OutFile = Join-Path (Split-Path $PSScriptRoot -Parent) "target/client-packs/$name-1.0.0c.zip"
}
$destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutFile)
if ([IO.Path]::GetExtension($destination) -ne '.zip') { throw 'OutFile must end in .zip.' }
[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($destination)) | Out-Null
$scratch = "$destination.$([Guid]::NewGuid()).tmp"
$assets = 'assets/saintsdragons'
$copies = [ordered]@{}
$textureFrames = [ordered]@{}
$files = [ordered]@{
    'pack.mcmeta' = '{"pack":{"description":"Saint''s Dragons by Leon Saint","min_format":[104,0],"max_format":[104,0]}}'
}
$species = @('cindervane')
if ($AllDragons) {
    foreach ($locale in @('en_us', 'zh_cn')) {
        $copies["$assets/lang/$locale.json"] = "$assets/lang/$locale.json"
    }
    # Ignivorus uses three distinct release geometries. Split the two vertical
    # texture frames at pack time so the companion can select them without a
    # custom vertex consumer; retain the source texture unchanged as well.
    foreach ($stage in 1..3) {
        $path = if ($stage -eq 3) { 'objects/ignivorus/ignivorus_fireball_stage_3' } else { "objects/shared/fireball/fireball_stage_$stage" }
        $copies["$assets/geo/$path.geo.json"] = "$assets/geckolib/models/$path.geo.json"
        $copies["$assets/animations/$path.animation.json"] = "$assets/geckolib/animations/$path.animation.json"
        $copies["$assets/textures/$path.png"] = "$assets/textures/$path.png"
        $textureFrames["$assets/textures/$path.png"] = "$assets/textures/$path"
        $layers = @()
        if ($stage -eq 3) {
            $names = @('ignivorus_charged_fire_trail','ignivorus_charged_spec_trail','ignivorus_charged_more_spec_trail','ignivorus_charged_ember_trail','ignivorus_charged_emitter_trail','ignivorus_charged_star_trail','ignivorus_charged_fire_trail')
            for ($i = 0; $i -lt $names.Count; $i++) {
                $layers += [ordered]@{ particle = "saintsdragons:$($names[$i])"; samples = 6; radial_min = $(if ($i -ge 3 -and $i -le 5) { 0.8 } else { 0.25 }); radial_max_add = 1.3; drift = 0.06; motion = 0.04; rise = 0.025; every = $(if ($i -eq 5) { 2 } else { 1 }) }
            }
        } else {
            $size = if ($stage -eq 2) { 1.5 } else { 1.0 }
            $names = @('cindervane_dark_fire_trail','cindervane_fire_trail','ignivorus_fireball_bright_fire','ignivorus_fireball_orange_spec','cindervane_spec_trail')
            for ($i = 0; $i -lt $names.Count; $i++) {
                $layers += [ordered]@{ particle = "saintsdragons:$($names[$i])"; samples = 6; spread = $(if ($i -eq 0) { 1.8 * $size } elseif ($i -eq 2) { 0.9 * $size } else { 1.4 * $size }); drift = 0.12; motion = 0.08; rise = 0.025; size = $size }
            }
            $layers += [ordered]@{ particle = 'saintsdragons:cindervane_fire_body_smoke'; samples = 6; spread = 1.8 * $size; motion = 0.025; rise = 0.035; size = $size }
            $layers += [ordered]@{ particle = 'saintsdragons:cindervane_mouth_emitter'; samples = 16; spread = 1.2 * $size; drift = 0.45 / (1.2 * $size); motion = 0.08; size = $size; head = $true }
        }
        $rig = [ordered]@{
            geometry = "saintsdragons:$path"
            animations = "saintsdragons:$path"
            texture = "saintsdragons:textures/$path.png"
            clip = ''
            yaw_offset = 180
            y_offset = $(if ($stage -ge 2) { -0.4375 } else { -0.25 })
            transition_ticks = 0
            translucent = $true
            full_bright = $true
            texture_cycle = @('frame0', 'frame1')
            texture_cycle_ticks = 2
            textures = @{ frame0 = "saintsdragons:textures/${path}_frame0.png"; frame1 = "saintsdragons:textures/${path}_frame1.png" }
            projectile_trail = $layers
            author = 'Leon Saint'
        }
        if ($stage -eq 3) {
            $rig['textures']['star'] = "saintsdragons:textures/particle/shared/stars/star.png"
            $rig['billboard_flash'] = @{ texture = 'star'; half_size = 7.5; lifetime = 4; delay = 1; alpha = 0.85; turns = 0.3; red = (147.0 / 255); green = (110.0 / 255); blue = 1 }
        }
        $files["$assets/moddedmc/rigs/ignivorus_fireball_${stage}_display.json"] = $rig | ConvertTo-Json -Depth 12 -Compress
    }
    # Java-defined block animations from LilRicefield/saints-dragons at 88e4539d.
    if (!$ReleaseSource) { $ReleaseSource = Join-Path (Split-Path $source -Parent) 'saints-dragons-src' }
    $main = Join-Path $ReleaseSource 'common/src/main'
    $sourceDigests = @{
        'java/com/leon/saintsdragons/client/model/block/DraconianNucleusAnimations.java' = 'a86e0dc41565e52414dd2a02e8c05a3bc85b60700585c45076ae78074311c565'
        'java/com/leon/saintsdragons/client/model/block/DraconicCrucibleAnimations.java' = '4c28d066f9fd93b06f7d75296e98408663fe92e65a3bf44879c7fa23bf78eb8b'
        'resources/assets/saintsdragons/models/block/draconic_crucible.json' = '350eea746b4c4f65cab43e079057f7a96aad5455cfef4ca477f446aed2ae4c77'
    }
    foreach ($relative in $sourceDigests.Keys) {
        $file = (Resolve-Path -LiteralPath (Join-Path $main $relative)).Path
        $text = [IO.File]::ReadAllText($file).Replace("`r`n","`n")
        $stream = [IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($text))
        try { $digest = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash } finally { $stream.Dispose() }
        if ($digest -ne $sourceDigests[$relative]) { throw "Unexpected Saint's Dragons 1.0.0c source $relative" }
    }
    Add-NucleusRig $files $assets (Join-Path $main 'java/com/leon/saintsdragons/client/model/block/DraconianNucleusAnimations.java')
    Add-CrucibleRig $files $assets $main
    foreach ($effect in @(
        @{ name = 'ignivorus_magma_pillar'; path = 'objects/ignivorus/ignivorus_magma_pillar'; clip = 'animation.ignivorus_magma_pillar.emerge' },
        @{ name = 'amethyst_pillar'; path = 'objects/stegonaut/amethyst_pillar'; clip = 'animation.amethyst_pillar_emerge' },
        @{ name = 'cindervane_fireball'; path = 'objects/shared/fireball/fireball_stage_1'; clip = '' },
        @{ name = 'volitans_poison_orb'; path = 'objects/volitans/volitans_poison_orb'; clip = 'spin' },
        @{ name = 'volitans_spine'; path = 'objects/volitans/volitans_spine'; clip = 'volitans_spine' },
        @{ name = 'arrow_of_venom'; path = 'objects/volitans/arrow_of_venom'; clip = 'idle' }
    )) {
        $path = $effect.path
        $copies["$assets/geo/$path.geo.json"] = "$assets/geckolib/models/$path.geo.json"
        $copies["$assets/animations/$path.animation.json"] = "$assets/geckolib/animations/$path.animation.json"
        $copies["$assets/textures/$path.png"] = "$assets/textures/$path.png"
        $files["$assets/moddedmc/rigs/$($effect.name)_display.json"] = [ordered]@{
            geometry = "saintsdragons:$path"
            animations = "saintsdragons:$path"
            texture = "saintsdragons:textures/$path.png"
            clip = $effect.clip
            yaw_offset = $(if ($effect.name -eq 'arrow_of_venom') { 0 } else { 180 })
            transition_ticks = $(if ($effect.name -eq 'amethyst_pillar') { 1 } else { 0 })
            author = 'Leon Saint'
        } | ConvertTo-Json -Compress
    }
    # The ordinary registered effect item references each pack texture so the
    # host's existing item-model dependency collector delivers them unchanged.
    $vfxTextures = [ordered]@{ layer0 = 'minecraft:item/paper' }
    foreach ($effect in @('cindervane_fire_trail', 'cindervane_spec_trail',
        'cindervane_better_fire_trail', 'cindervane_more_spec_trail', 'cindervane_dark_fire_trail',
        'volitans_poison_orb_emitter', 'volitans_poison_orb_trail',
        'cindervane_fire_body_smoke', 'cindervane_mouth_emitter',
        'ignivorus_fireball_bright_fire', 'ignivorus_fireball_orange_spec',
        'ignivorus_charged_fire_trail', 'ignivorus_charged_spec_trail',
        'ignivorus_charged_more_spec_trail', 'ignivorus_charged_ember_trail',
        'ignivorus_charged_emitter_trail', 'ignivorus_charged_star_trail')) {
        $copies["$assets/particles/$effect.json"] = "$assets/particles/$effect.json"
    }
    foreach ($path in @(
        'shared/fire/fire/fire0',
        'shared/fire/fire/fire1',
        'shared/fire/fire/fire2',
        'shared/fire/fire/fire3',
        'shared/fire/fire/fire4',
        'shared/fire/fire/fire5',
        'shared/fire/fire/fire6',
        'shared/fire/fire/fire7',
        'shared/fire/fire/fire8',
        'shared/fire/fire/fire9',
        'shared/fire/fire/fire10',
        'shared/fire/fire/fire11',
        'shared/fire/fire/fire12',
        'shared/fire/fire/fire13',
        'shared/fire/fire/fire14',
        'shared/fire/fire/fire15',
        'shared/fire/fire/fire16',
        'shared/fire/fire_spec/fire_spec0',
        'shared/fire/fire_spec/fire_spec1',
        'shared/fire/fire_spec/fire_spec2',
        'shared/fire/fire_spec/fire_spec3',
        'shared/fire/fire_spec/fire_spec4',
        'shared/fire/fire_spec/fire_spec5',
        'shared/fire/fire_spec/fire_spec6',
        'shared/fire/fire_spec/fire_spec7',
        'shared/fire/fire_spec/fire_spec8',
        'shared/fire/fire_spec/fire_spec9',
        'shared/fire/fire_spec/fire_spec10',
        'shared/fire/fire_spec/fire_spec11',
        'shared/fire/better_fire/better_fire0',
        'shared/fire/better_fire/better_fire1',
        'shared/fire/better_fire/better_fire2',
        'shared/fire/better_fire/better_fire3',
        'shared/fire/better_fire/better_fire4',
        'shared/fire/better_fire/better_fire5',
        'shared/fire/better_fire/better_fire6',
        'shared/fire/better_fire/better_fire7',
        'shared/fire/more_fire_specs/more_fire_specs0',
        'shared/fire/more_fire_specs/more_fire_specs1',
        'shared/fire/more_fire_specs/more_fire_specs2',
        'shared/fire/more_fire_specs/more_fire_specs3',
        'shared/fire/more_fire_specs/more_fire_specs4',
        'shared/fire/more_fire_specs/more_fire_specs5',
        'shared/fire/more_fire_specs/more_fire_specs6',
        'shared/fire/more_fire_specs/more_fire_specs7',
        'shared/fire/more_fire_specs/more_fire_specs8',
        'shared/fire/more_fire_specs/more_fire_specs9',
        'shared/fire/more_fire_specs/more_fire_specs10'
    )) {
        $copies["$assets/textures/particle/$path.png"] = "$assets/textures/particle/$path.png"
        $vfxTextures["particle_$($vfxTextures.Count)"] = "saintsdragons:particle/$path"
    }
    $copies["$assets/particles/atroxiia_ice_burst.json"] = "$assets/particles/atroxiia_ice_burst.json"
    $copies["$assets/particles/dragon_dust.json"] = "$assets/particles/dragon_dust.json"
    $copies["$assets/particles/cindervane_impact_emitter.json"] = "$assets/particles/cindervane_impact_emitter.json"
    # Keep this 2x2 sprite in the particle catalog only. A VFX model alias lowers the blocks atlas mip level.
    $copies["$assets/textures/particle/shared/emitters/glowing_emitter.png"] = "$assets/textures/particle/shared/emitters/glowing_emitter.png"
    $copies["$assets/particles/mossback_poison_fume.json"] = "$assets/particles/mossback_poison_fume.json"
    foreach ($i in 1..3) {
        $path = "volitans/poison/poison_fume/poison_fume$i"
        $copies["$assets/textures/particle/$path.png"] = "$assets/textures/particle/$path.png"
        $vfxTextures["particle_$($vfxTextures.Count)"] = "saintsdragons:particle/$path"
    }
    $copies["$assets/particles/draconian_nucleus_particle.json"] = "$assets/particles/draconian_nucleus_particle.json"
    $copies["$assets/textures/particle/draconian_swarm/draconian_nucleus_particle.png"] = "$assets/textures/particle/draconian_swarm/draconian_nucleus_particle.png"
    $copies["$assets/textures/particle/draconian_swarm/draconian_nucleus_particle.png.mcmeta"] = "$assets/textures/particle/draconian_swarm/draconian_nucleus_particle.png.mcmeta"
    foreach ($series in @(
        @{ path = 'raevyx/beam/lightning_beam'; frames = 1 },
        @{ path = 'raevyx/beam/lightning_beam_aura'; frames = 1 },
        @{ path = 'raevyx/beam/lightning_beam_swirl'; frames = 1 },
        @{ path = 'raevyx/beam/lightning_beam_second_swirl'; frames = 1 },
        @{ path = 'raevyx/beam/fast_lines/fast_lines'; frames = 16 },
        @{ path = 'shared/stars/star'; frames = 1 },
        @{ path = 'shared/lightning/lightning_zap/lightning_zap'; frames = 16 },
        @{ path = 'shared/fire/fire/fire'; frames = 17 },
        @{ path = 'shared/smoke/smoke/smoke'; frames = 14 },
        @{ path = 'shared/emitters/ember'; frames = 1 },
        @{ path = 'volitans/poison/volitans_poison/volitans_poison'; frames = 5 },
        @{ path = 'volitans/water/volitans_water/volitans_water'; frames = 5 },
        @{ path = 'shared/ice/ice_burst/ice_burst'; frames = 14 },
        @{ path = 'shared/rings/impact_ring/impact_ring'; frames = 4 },
        @{ path = 'shared/rings/sonic_ring'; frames = 1 },
        @{ path = 'shared/ground/dust_particle/dust_particle'; frames = 8 },
        @{ path = 'shared/lightning/slash_line/slash_line'; frames = 14 },
        @{ path = 'shared/explosions/fire_ground_impact/fire_ground_impact'; frames = 6 },
        @{ path = 'shared/explosions/sharp_impact/sharp_impact'; frames = 8 },
        @{ path = 'shared/ground/ground_crack_fissure'; frames = 1 },
        @{ path = 'shared/explosions/fire_explosion/fire_explosion'; frames = 7 },
        @{ path = 'shared/explosions/smaller_fire_explosion/smaller_fire_explosion'; frames = 5 },
        @{ path = 'shared/explosions/splatter_orange/splatter_orange'; frames = 10 },
        @{ path = 'shared/rings/circle_thinning/circle_thinning'; frames = 11 },
        @{ path = 'shared/explosions/toon_explosion/toon_explosion'; frames = 8 },
        @{ path = 'shared/explosions/violet_smoke_bomb/violet_smoke_bomb'; frames = 10 },
        @{ path = 'shared/rings/violet_impact/violet_impact'; frames = 10 },
        @{ path = 'shared/stars/violet_swirl_glitter'; frames = 17 },
        @{ path = 'shared/explosions/violet_splatter_large/violet_splatter_large'; frames = 10 },
        @{ path = 'shared/explosions/violet_splatter_small/violet_splatter_small'; frames = 10 },
        @{ path = 'shared/explosions/violet_toon_explosion/violet_toon_explosion'; frames = 8 },
        @{ path = 'volitans/poison/poison_explosion/poison_explosion'; frames = 17 },
        @{ path = 'volitans/poison/poison_cloud/poison_cloud'; frames = 15 },
        @{ path = 'volitans/poison/second_poison_explosion/second_poison_explosion'; frames = 12 },
        @{ path = 'volitans/poison/poison_flame/poison_flame'; frames = 20 }
    )) {
        for ($i = 0; $i -lt $series.frames; $i++) {
            $path = "particle/$($series.path)"
            if ($series.frames -gt 1) { $path += $i }
            $copies["$assets/textures/$path.png"] = "$assets/textures/$path.png"
            $vfxTextures["effect$($vfxTextures.Count)"] = "saintsdragons:$path"
        }
    }
    $files["$assets/models/item/vfx_textures.json"] = [ordered]@{
        parent = 'minecraft:item/generated'
        textures = $vfxTextures
    } | ConvertTo-Json -Compress
    $copies["$assets/textures/gui/draconic_crucible_gui.png"] = "$assets/textures/gui/draconic_crucible_gui.png"
    $copies["$assets/textures/gui/dragon_inventory_gui.png"] = "$assets/textures/gui/dragon_inventory_gui.png"
    $copies["$assets/textures/gui/dialogue/dialogue_box.png"] = "$assets/textures/gui/dialogue/dialogue_box.png"
    $copies["$assets/textures/gui/ivy/ivy_inventory.png"] = "$assets/textures/gui/ivy/ivy_inventory.png"
    $copies["$assets/textures/gui/draconian_swarm/draconian_swarm_wave_bar.png"] = "$assets/textures/gui/draconian_swarm/draconian_swarm_wave_bar.png"
    $copies["$assets/textures/gui/draconiccodex/physiology_tab.png"] = "$assets/textures/gui/draconiccodex/physiology_tab.png"
    $copies["$assets/textures/gui/draconiccodex/physiology_tab_closed.png"] = "$assets/textures/gui/draconiccodex/physiology_tab_closed.png"
    $copies["$assets/textures/gui/draconiccodex/ecology_tab.png"] = "$assets/textures/gui/draconiccodex/ecology_tab.png"
    $copies["$assets/textures/gui/draconiccodex/ecology_tab_closed.png"] = "$assets/textures/gui/draconiccodex/ecology_tab_closed.png"
    $copies["$assets/textures/gui/draconiccodex/ally_tab.png"] = "$assets/textures/gui/draconiccodex/ally_tab.png"
    $copies["$assets/textures/gui/draconiccodex/ally_tab_closed.png"] = "$assets/textures/gui/draconiccodex/ally_tab_closed.png"
    $copies["$assets/textures/gui/draconiccodex/icons/health_icon.png"] = "$assets/textures/gui/draconiccodex/icons/health_icon.png"
    $copies["$assets/textures/gui/draconiccodex/icons/armor_icon.png"] = "$assets/textures/gui/draconiccodex/icons/armor_icon.png"
    $copies["$assets/textures/gui/draconiccodex/icons/gender_icon.png"] = "$assets/textures/gui/draconiccodex/icons/gender_icon.png"
    $copies["$assets/textures/gui/draconiccodex/icons/hunger_icon.png"] = "$assets/textures/gui/draconiccodex/icons/hunger_icon.png"
    $copies["$assets/textures/gui/draconiccodex/icons/happiness_icon.png"] = "$assets/textures/gui/draconiccodex/icons/happiness_icon.png"
    $copies["$assets/textures/gui/draconiccodex/icons/variant_icon.png"] = "$assets/textures/gui/draconiccodex/icons/variant_icon.png"
    $copies["$assets/textures/gui/draconiccodex/icons/refresh_icon.png"] = "$assets/textures/gui/draconiccodex/icons/refresh_icon.png"
    $copies["$assets/textures/gui/draconiccodex/icons/remove_entries_icon.png"] = "$assets/textures/gui/draconiccodex/icons/remove_entries_icon.png"
    $copies["$assets/textures/gui/draconiccodex/icons/add_icon.png"] = "$assets/textures/gui/draconiccodex/icons/add_icon.png"
    $copies["$assets/textures/gui/draconiccodex/icons/remove_icon.png"] = "$assets/textures/gui/draconiccodex/icons/remove_icon.png"
    $copies["$assets/textures/gui/draconiccodex/codex_edit_box.png"] = "$assets/textures/gui/draconiccodex/codex_edit_box.png"
    $copies["$assets/textures/gui/draconiccodex/brushing_available1.png"] = "$assets/textures/gui/draconiccodex/brushing_available1.png"
    $copies["$assets/textures/gui/draconiccodex/brushing_available2.png"] = "$assets/textures/gui/draconiccodex/brushing_available2.png"
    $copies["$assets/textures/gui/draconiccodex/brushing_unavailable.png"] = "$assets/textures/gui/draconiccodex/brushing_unavailable.png"
    $copies["$assets/textures/gui/draconiccodex/draconic_codex.png"] = "$assets/textures/gui/draconiccodex/draconic_codex.png"
    $species += @('atroxiia','ignivorus','moop','mossback','nulljaw','raevyx','stegonaut','varasuchus','volitans')
}
. "$PSScriptRoot/saints-mounted-ability-hud.ps1"
foreach ($name in $species) {
    $entity = "entity/$name/$name"
    $copies["$assets/geo/$entity.geo.json"] = "$assets/geckolib/models/$entity.geo.json"
    $copies["$assets/animations/$entity.animation.json"] = "$assets/geckolib/animations/$entity.animation.json"
    $copies["$assets/textures/$entity.png"] = "$assets/textures/$entity.png"
    $rig = [ordered]@{
        geometry = "saintsdragons:$entity"
        animations = "saintsdragons:$entity"
        texture = "saintsdragons:textures/$entity.png"
        clip = "animation.$name.idle"
        yaw_offset = 180
        author = 'Leon Saint'
    }
    Add-SaintsMountedAbilityHud $rig $copies $assets $name
    if ($name -eq 'nulljaw') { $rig.transition_ticks = 2 }
    if ($name -eq 'cindervane') {
        # 0.9.88 registers flight before the triggered action. Both clips contribute their own bones.
        $rig.controllers = @(
            @{ name = 'movement'; transition_ticks = 3 }
            @{ name = 'flight'; transition_ticks = 1 }
            @{ name = 'cindervaneAction'; transition_ticks = 5 }
            @{ name = 'interaction'; transition_ticks = 1 }
        )
    }
    if ($name -in @('atroxiia','ignivorus','nulljaw','raevyx','stegonaut')) {
        $baseTransition = if ($name -eq 'nulljaw') { 2 } else { 3 }
        $rig.controllers = @(
            @{ name = 'movement'; transition_ticks = $baseTransition }
            @{ name = 'interaction'; transition_ticks = 1 }
        )
    }
    if ($name -eq 'varasuchus') {
        $rig.controllers = @(
            @{ name = 'movement'; transition_ticks = 2 }
            @{ name = 'varasuchusAction'; transition_ticks = 4 }
            @{ name = 'varasuchusFastAction'; transition_ticks = 1 }
            @{ name = 'interaction'; transition_ticks = 1 }
        )
    }
    if ($name -eq 'volitans') {
        $rig.controllers = @(
            @{ name = 'movement'; transition_ticks = 2 }
            @{ name = 'volitansAction'; transition_ticks = 4 }
            @{ name = 'volitansFastAction'; transition_ticks = 1 }
            @{ name = 'flight'; transition_ticks = 6 }
            @{ name = 'volitansAirAction'; transition_ticks = 1 }
            @{ name = 'interaction'; transition_ticks = 1 }
        )
    }
    if ($name -in @('cindervane','atroxiia','stegonaut')) {
        $rig.mounted_inventory = $true
        $rig.equipment_layers = @()
        foreach ($attachment in @('saddle','chest')) {
            $path = "textures/entity/$name/${name}_${attachment}_layer.png"
            $copies["$assets/$path"] = "$assets/$path"
            $rig.equipment_layers += "saintsdragons:$path"
        }
    }
    if ($name -eq 'raevyx') { $rig.report_bone = 'beamBone' }
    if ($name -eq 'volitans') { $rig.report_bone = 'breathBone' }
    if ($name -eq 'cindervane') {
        # The stock body display is 1.85x and sits 1.15 blocks above the feet.
        $rig.scale = 1.0 / 1.85
        $rig.y_offset = -1.15 / 1.85
        $rig.hide_parts = @('head','tail','wing_left','wing_right') | ForEach-Object { "saintsdragons:cindervane_$_" }
    }
    $variantStems = switch ($name) {
        'cindervane' { @{ albino = 'cindervane_albino'; piebald = 'cindervane_piebald' } }
        'ignivorus' { @{ crimson = 'crimson_ignivorus'; zero = 'zero_ignivorus'; ivory = 'ivory_ignivorus' } }
        'raevyx' { @{ night_gold = 'raevyx_night_gold' } }
        'varasuchus' { @{ void_kissed = 'varasuchus_void_kissed' } }
        'volitans' { @{ bloodshot = 'volitans_bloodshot' } }
        default { @{} }
    }
    if ($name -notin @('moop', 'mossback')) {
        # Renderer locators use pixels. RiderConfig positions the unscaled rider in blocks.
        $rider = switch ($name) {
            'atroxiia'   { @{ x = 0; y = -0.66875; z = 0.2625; yaw = -180 } }
            'cindervane' { @{ x = 0; y = -0.5194225; z = 0.45941937; yaw = -180 } }
            'ignivorus'  { @{ x = -0.004126875; y = -0.703125; z = 0.690625; yaw = -180 } }
            'nulljaw'    { @{ x = 0; y = -0.9; z = 0.14375; yaw = -180 } }
            'raevyx'     { @{ x = 0; y = -0.595; z = 0.59375; yaw = -180 } }
            'stegonaut'  { @{ x = 0; y = -0.575; z = 0.0625; yaw = -180 } }
            'varasuchus' { @{ x = 0; y = -0.568065; z = 0.231365; yaw = -180 } }
            'volitans'   { @{ x = 0; y = -0.5375; z = 0.725; yaw = -180 } }
        }
        $seat = @{ bone = 'passengerBone'; y = -3; rider_transform = $rider }
        if ($name -eq 'cindervane') {
            $seat.bone = 'passengerBone1'
            $rig.rider_seats = @($seat, @{
                bone = 'passengerBone2'; y = -3
                rider_transform = @{ x = 0; y = -0.5194225; z = 0.9131694; yaw = -180 }
            })
            $rig.report_bone = 'automountBoneRight'
        } else {
            if ($name -eq 'nulljaw') {
                $seat.x = -0.5
                $seat.y = 1
                $seat.height = -1.65
            }
            if ($name -in @('atroxiia','stegonaut','varasuchus')) { $seat.max_age = 2 }
            $rig.rider_seats = @($seat)
        }
        $rig.textures = [ordered]@{}
        $variantStems['default'] = $name
        foreach ($variant in ($variantStems.Keys | Sort-Object)) {
            $stem = $variantStems[$variant]
            $femalePath = "textures/entity/$name/${stem}_female.png"
            $copies["$assets/$femalePath"] = "$assets/$femalePath"
            $rig.textures["${variant}_female"] = "saintsdragons:$femalePath"
            if ($variant -ne 'default') {
                $path = "textures/entity/$name/$stem.png"
                $copies["$assets/$path"] = "$assets/$path"
                $rig.textures[$variant] = "saintsdragons:$path"
            }
        }
    }
    if ($AllDragons -and $name -in @('cindervane', 'ignivorus', 'raevyx', 'varasuchus', 'volitans')) {
        $web = "membranes/entity/$name.json"
        $copies["$assets/$web"] = "$assets/$web"
        $rig.membrane = "saintsdragons:$web"
    }
    $files["$assets/moddedmc/rigs/${name}_display.json"] = $rig | ConvertTo-Json -Depth 5 -Compress
    if ($name -notin @('moop', 'mossback')) {
        $baby = "entity/$name/baby_$name"
        $copies["$assets/geo/$baby.geo.json"] = "$assets/geckolib/models/$baby.geo.json"
        $copies["$assets/animations/$baby.animation.json"] = "$assets/geckolib/animations/$baby.animation.json"
        $copies["$assets/textures/$baby.png"] = "$assets/textures/$baby.png"
        $copies["$assets/textures/${baby}_female.png"] = "$assets/textures/${baby}_female.png"
        $babyRig = [ordered]@{
            geometry = "saintsdragons:$baby"
            animations = "saintsdragons:$baby"
            texture = "saintsdragons:textures/$baby.png"
            textures = @{ default_female = "saintsdragons:textures/${baby}_female.png" }
            clip = "animation.$name.idle"
            yaw_offset = 180
            author = 'Leon Saint'
        }
        if ($name -eq 'varasuchus') {
            # VarasuchusModel.getBabyTexture uses the pending variant before maturity.
            foreach ($key in @('void_kissed', 'void_kissed_female')) {
                $path = "textures/${baby}_$key.png"
                $copies["$assets/$path"] = "$assets/$path"
                $babyRig.textures[$key] = "saintsdragons:$path"
            }
        }
        if ($name -eq 'nulljaw') { $babyRig.transition_ticks = 2 }
        $files["$assets/moddedmc/rigs/baby_${name}_display.json"] = $babyRig | ConvertTo-Json -Compress
    }
}
if ($AllDragons) {
    foreach ($name in @('latcher','winged','whettled','ivy_oleander')) {
        $entity = if ($name -eq 'ivy_oleander') { "entity/$name/$name" } else { "entity/draconian_swarm/$name/$name" }
        $copies["$assets/geo/$entity.geo.json"] = "$assets/geckolib/models/$entity.geo.json"
        $copies["$assets/animations/$entity.animation.json"] = "$assets/geckolib/animations/$entity.animation.json"
        $copies["$assets/textures/$entity.png"] = "$assets/textures/$entity.png"
        $idle = if ($name -eq 'whettled') { 'idleandslowmove' } else { 'idle' }
        $files["$assets/moddedmc/rigs/${name}_display.json"] = [ordered]@{
            geometry = "saintsdragons:$entity"
            animations = "saintsdragons:$entity"
            texture = "saintsdragons:textures/$entity.png"
            clip = "$name.animation.$idle"
            yaw_offset = 180
            author = 'Leon Saint'
        } | ConvertTo-Json -Compress
    }
    foreach ($name in @('dragonheart_alloy_block','dragonheart_block','deepslate_worldroot_ore','dragonheart_ore','worldroot_block','raw_worldroot_block','draconic_crucible','draconian_pellucida')) {
        $model = "$assets/models/block/$name.json"
        $texture = "$assets/textures/block/$name.png"
        $copies[$model] = $model
        $copies[$texture] = $texture
    }
    foreach ($relative in @(
        'models/block/dragon_feeding_bowl.json',
        'models/block/dragonbloom.json',
        'models/block/unblossomed_dragonbloom.json',
        'textures/block/dragonbloom_blossom.png',
        'textures/block/dragonbloom_unblossom.png',
        'models/block/draconian_nucleus.json',
        'models/item/draconian_nucleus.json',
        'models/item/draconian_controller.json',
        'models/item/ivy_octopus_plushie.json',
        'textures/item/ivy_octopus_plushie.png',
        'models/item/draconic_codex.json',
        'textures/item/draconic_codex.png',
        'textures/block/draconic_nucleus.png',
        'textures/block/draconic_crucible_active.png',
        'textures/item/draconian_swarm/draconian_controller.png'
    )) {
        $copies["$assets/$relative"] = "$assets/$relative"
    }
    $crucibleItem = "$assets/models/item/draconic_crucible.json"
    $copies[$crucibleItem] = $crucibleItem
    $incubatorAssets = @(
        'models/block/ignivorus_incubator_block.json',
        'textures/block/ignivorus_incubator.png',
        'textures/block/ignivorus_incubator.png.mcmeta',
        'textures/block/ignivorus_incubator_top.png',
        'textures/block/ignivorus_incubator_top.png.mcmeta'
    )
    foreach ($relative in $incubatorAssets) {
        $path = "$assets/$relative"
        $copies[$path] = $path
    }
    foreach ($path in @(
        'models/block/ignivorus/ignivorus_egg_stage0.json',
        'models/block/ignivorus/ignivorus_egg_stage1.json',
        'models/block/ignivorus/ignivorus_egg_stage2.json',
        'models/item/ignivorus_egg.json',
        'textures/block/ignivorus/ignivorus_egg.png',
        'textures/block/ignivorus/ignivorus_egg_slightly_cracked.png',
        'textures/block/ignivorus/ignivorus_egg_very_cracked.png',
        'textures/item/ignivorus/ignivorus_egg_item.png',
        'models/block/stegonaut/stegonaut_egg_stage0.json',
        'models/block/stegonaut/stegonaut_egg_stage1.json',
        'models/block/stegonaut/stegonaut_egg_stage2.json',
        'models/item/stegonaut_egg.json',
        'textures/block/stegonaut/stegonaut_egg.png',
        'textures/block/stegonaut/stegonaut_egg_slightly_cracked.png',
        'textures/block/stegonaut/stegonaut_egg_very_cracked.png',
        'textures/item/stegonaut/stegonaut_egg_item.png',
        'models/block/varasuchus/varasuchus_egg_stage0.json',
        'models/block/varasuchus/varasuchus_egg_stage1.json',
        'models/block/varasuchus/varasuchus_egg_stage2.json',
        'models/item/varasuchus_egg.json',
        'textures/block/varasuchus/varasuchus_egg.png',
        'textures/block/varasuchus/varasuchus_egg_slightly_cracked.png',
        'textures/block/varasuchus/varasuchus_egg_very_cracked.png',
        'textures/item/varasuchus/varasuchus_egg_item.png',
        'models/block/atroxiia/atroxiia_egg_stage0.json',
        'models/block/atroxiia/atroxiia_egg_stage1.json',
        'models/block/atroxiia/atroxiia_egg_stage2.json',
        'models/item/atroxiia_egg.json',
        'textures/block/atroxiia/atroxiia_egg.png',
        'textures/block/atroxiia/atroxiia_egg_slightly_cracked.png',
        'textures/block/atroxiia/atroxiia_egg_very_cracked.png',
        'models/block/cindervane/cindervane_egg_1_stage0.json',
        'models/block/cindervane/cindervane_egg_1_stage1.json',
        'models/block/cindervane/cindervane_egg_1_stage2.json',
        'models/block/cindervane/cindervane_egg_2_stage0.json',
        'models/block/cindervane/cindervane_egg_2_stage1.json',
        'models/block/cindervane/cindervane_egg_2_stage2.json',
        'models/block/cindervane/cindervane_egg_3_stage0.json',
        'models/block/cindervane/cindervane_egg_3_stage1.json',
        'models/block/cindervane/cindervane_egg_3_stage2.json',
        'models/item/cindervane_egg.json',
        'textures/block/cindervane/cindervane_egg.png',
        'textures/block/cindervane/cindervane_egg_slightly_cracked.png',
        'textures/block/cindervane/cindervane_egg_very_cracked.png',
        'textures/item/cindervane/cindervane_egg_item.png',
        'models/block/raevyx/raevyx_egg_stage0.json',
        'models/block/raevyx/raevyx_egg_stage1.json',
        'models/block/raevyx/raevyx_egg_stage2.json',
        'models/item/raevyx_egg.json',
        'textures/block/raevyx/raevyx_egg.png',
        'textures/block/raevyx/raevyx_egg_slightly_cracked.png',
        'textures/block/raevyx/raevyx_egg_very_cracked.png',
        'textures/item/raevyx/raevyx_egg_item.png',
        'models/block/volitans/volitans_egg_stage0.json',
        'models/block/volitans/volitans_egg_stage1.json',
        'models/block/volitans/volitans_egg_stage2.json',
        'models/item/volitans_egg.json',
        'textures/block/volitans/volitans_egg.png',
        'textures/block/volitans/volitans_egg_slightly_cracked.png',
        'textures/block/volitans/volitans_egg_very_cracked.png',
        'textures/item/volitans/volitans_egg_item.png',
        'textures/item/atroxiia/atroxiia_egg.png'
    )) {
        $copies["$assets/$path"] = "$assets/$path"
    }
    # Scale blocks use the same nested model for their placed and inventory forms.
    foreach ($name in @('atroxiia','cindervane','hakuguma','ignivorus','raevyx','stegonaut','varasuchus','volitans')) {
        $model = "$assets/models/block/$name/${name}_scale_block.json"
        $copies[$model] = $model
    }
    foreach ($food in @(
        'atroxiia_flesh', 'cindervane_meat', 'hakuguma_meat', 'ignivorus_meat', 'nulljaw_meat',
        'raevyx_meat', 'stegonaut_meat', 'varasuchus_ribs', 'volitans_meat'
    )) {
        foreach ($state in 'raw', 'cooked') {
            $model = "$assets/models/item/${state}_$food.json"
            $copies[$model] = $model
        }
    }
    # The release models name absent base/shade layers. Use each set's complete
    # released sprite and retain the legacy model under original/models.
    foreach ($name in @('raevyx','varasuchus','volitans')) {
        $files["$assets/models/item/${name}_armor_set.json"] = @{
            parent = 'minecraft:item/generated'
            textures = @{ layer0 = "saintsdragons:item/$name/${name}_armor_set" }
        } | ConvertTo-Json -Compress
    }
    $dropTextures = [ordered]@{
        dragon_armor_template = 'dragon_armor_template'
        dragon_feeding_bowl = 'dragon_feeding_bowl'
        raw_dragonbloom = 'raw_dragonbloom'
        dragonbloom_seed = 'dragonbloom_seed'
        dragonbloom = 'dragonbloom'
        hakuguma_binder = 'hakuguma/hakuguma_binder'
        hakuguma_scale = 'hakuguma/hakuguma_scale'
        hakuguma_tuft = 'hakuguma/hakuguma_tuft'
        bucket_of_pagif = 'bucket_of_pagif'
        cooked_pagif = 'cooked_pagif'
        raw_pagif = 'raw_pagif'
        raw_sylvestria_meat = 'sylvestria/sylvestria_meat'
        cooked_sylvestria_meat = 'sylvestria/cooked_sylvestria_meat'
        sylvestria_binder = 'sylvestria/sylvestria_binder'
        sylvestria_moss = 'sylvestria/sylvestria_moss'
        sylvestria_horn = 'sylvestria/sylvestria_horn'
        hearty_dragon_meal = 'hearty_dragon_meal'
        creative_dragon_gender_wand = 'creative_dragon_gender_wand'
        creative_dragon_variant_brush = 'creative_dragon_variant_brush'
        creative_dragon_tame_meal = 'creative_dragon_tame_meal'
        dragon_brush = 'grooming_brush'
        scale_plucker = 'scale_plucker'
        golden_dragon_brush = 'golden_grooming_brush'
        ignivorus_heart = 'ignivorus/ignivorus_heart'
        ignivorus_tooth = 'ignivorus/ignivorus_tooth'
        ignivorus_wing_hide = 'ignivorus/ignivorus_wing_hide'
        raevyx_wing_hide = 'raevyx/raevyx_wing_hide'
        raevyx_wingtalon = 'raevyx/raevyx_wingtalon'
        raw_mossback = 'mossback/raw_mossback'
        cooked_mossback = 'mossback/cooked_mossback'
        bucket_of_moop = 'bucket_of_moop'
        raw_moop = 'moop_item_raw'
        cooked_moop = 'moop_item_cooked'
        potion_of_tideguard = 'potion_of_tideguard'
        potion_of_searing = 'potion_of_searing'
        raevyx_scale = 'raevyx/raevyx_scale'
        cindervane_scale = 'cindervane/cindervane_scale'
        stegonaut_scale = 'stegonaut/stegonaut_scale'
        varasuchus_scale = 'varasuchus/varasuchus_scale'
        ignivorus_scale = 'ignivorus/ignivorus_scale'
        volitans_scale = 'volitans/volitans_scale'
        volitans_spine = 'volitans/volitans_spine'
        arrow_of_venom = 'arrow_of_venom'
        atroxiia_scale = 'atroxiia/atroxiia_scale'
        draconian_flesh = 'draconian_swarm/draconian_flesh'
        searing_coal = 'searing_coal'
        ancient_dragonite_fragment = 'ancient_dragonite_fragment'
        dragon_seal_stone = 'dragon_seal_stone'
        dragon_binder_core = 'dragon_binder_core'
        raevyx_binder = 'raevyx/raevyx_binder'
        cindervane_binder = 'cindervane/cindervane_binder'
        stegonaut_binder = 'stegonaut/stegonaut_binder'
        varasuchus_binder = 'varasuchus/varasuchus_binder'
        ignivorus_binder = 'ignivorus/ignivorus_binder'
        volitans_binder = 'volitans/volitans_binder'
        nulljaw_binder = 'nulljaw/nulljaw_binder'
        atroxiia_binder = 'atroxiia/atroxiia_binder'
        raw_worldroot = 'raw_worldroot'
        worldroot_ingot = 'worldroot_ingot'
        draconian_helmet = 'armors/draconian_helmet'
        draconian_chestplate = 'armors/draconian_chestplate'
        draconian_leggings = 'armors/draconian_leggings'
        draconian_boots = 'armors/draconian_boots'
        blood_tempest_helmet = 'armors/blood_tempest_helmet'
        blood_tempest_chestplate = 'armors/blood_tempest_chestplate'
        blood_tempest_leggings = 'armors/blood_tempest_leggings'
        blood_tempest_boots = 'armors/blood_tempest_boots'
        dragonlord_helmet = 'armors/dragonlord_helmet'
        dragonlord_chestplate = 'armors/dragonlord_chestplate'
        dragonlord_leggings = 'armors/dragonlord_leggings'
        dragonlord_boots = 'armors/dragonlord_boots'
        blood_tempest_katana = 'tools/blood_tempest_katana'
        dragonlord_sword = 'tools/dragonlord_sword'
        worldroot_sword = 'tools/worldroot_sword'
        worldroot_pickaxe = 'tools/worldroot_pickaxe'
        worldroot_axe = 'tools/worldroot_axe'
        worldroot_shovel = 'tools/worldroot_shovel'
        worldroot_hoe = 'tools/worldroot_hoe'
        bleeding_bolt_music_disc = 'bleeding_bolt_music_disc'
        mossback_music_music_disc = 'mossback_music_music_disc'
        dragonheart_chunk = 'dragonheart_chunk'
        dragonheart_alloy = 'dragonheart_alloy'
    }
    $mossbackBaby = 'entity/mossback/baby_mossback'
    $copies["$assets/geo/$mossbackBaby.geo.json"] = "$assets/geckolib/models/$mossbackBaby.geo.json"
    $copies["$assets/animations/$mossbackBaby.animation.json"] = "$assets/geckolib/animations/$mossbackBaby.animation.json"
    $copies["$assets/textures/$mossbackBaby.png"] = "$assets/textures/$mossbackBaby.png"
    $files["$assets/moddedmc/rigs/baby_mossback_display.json"] = [ordered]@{
        geometry = "saintsdragons:$mossbackBaby"
        animations = "saintsdragons:$mossbackBaby"
        texture = "saintsdragons:textures/$mossbackBaby.png"
        clip = 'baby_mossback.animation.idle'
        yaw_offset = 180
        author = 'Leon Saint'
    } | ConvertTo-Json -Compress
    # The release's builtin/entity model requires a custom item renderer. Use its released sprite.
    $copies["$assets/textures/item/mossback/mossback.png"] = "$assets/textures/item/mossback/mossback.png"
    $copies["$assets/textures/item/mossback/mossback.png.mcmeta"] = "$assets/textures/item/mossback/mossback.png.mcmeta"
    $files["$assets/models/item/mossback.json"] = @{
        parent = 'minecraft:item/generated'
        textures = @{ layer0 = 'saintsdragons:item/mossback/mossback' }
    } | ConvertTo-Json -Compress
    foreach ($name in $dropTextures.Keys) {
        $model = "$assets/models/item/$name.json"
        $texture = "$assets/textures/item/$($dropTextures[$name]).png"
        $copies[$model] = $model
        $copies[$texture] = $texture
    }
    . "$PSScriptRoot/armor-rigs.ps1"
    Add-ArmorRigs $copies $files $assets
    foreach ($actor in @('sylvestria','baby_sylvestria')) {
        $body = "entity/sylvestria/$actor"
        $rig = [ordered]@{
            geometry = "saintsdragons:$body"
            animations = "saintsdragons:$body"
            texture = "saintsdragons:textures/$body.png"
            textures = @{ default_female = "saintsdragons:textures/${body}_female.png" }
            clip = 'animation.sylvestria.idle'
            yaw_offset = 180
            author = 'Leon Saint'
            transition_ticks = 5
            controllers = @(
                @{ name = 'movement'; transition_ticks = 5 }
                @{ name = 'flight'; transition_ticks = 1 }
                @{ name = 'vocal'; transition_ticks = 2 }
                @{ name = 'interaction'; transition_ticks = 1 }
            )
        }
        if ($actor -eq 'sylvestria') {
            $rig.mounted_inventory = $true
            $rig.equipment_layers = @(
                "saintsdragons:textures/${body}_saddle_layer.png"
                "saintsdragons:textures/${body}_chest_layer.png"
            )
            $rig.rider_seats = @(@{
                bone = 'passengerBone'; y = -9.6
                rider_transform = @{ x = 0; y = -0.6; z = 0; yaw = -180 }
            })
        }
        $files["$assets/moddedmc/rigs/${actor}_display.json"] = $rig | ConvertTo-Json -Compress -Depth 6
    }
    foreach ($model in @('item/sylvestria_egg','block/sylvestria/sylvestria_egg_stage0',
                         'block/sylvestria/sylvestria_egg_stage1','block/sylvestria/sylvestria_egg_stage2')) {
        $copies["$assets/models/$model.json"] = "$assets/models/$model.json"
    }
    $fish = 'entity/barbed_pagif/barbed_pagif'
    # The release spells its temperate texture "temprate".
    $files["$assets/moddedmc/rigs/barbed_pagif_display.json"] = [ordered]@{
        geometry = "saintsdragons:$fish"
        animations = "saintsdragons:$fish"
        texture = "saintsdragons:textures/${fish}_temprate.png"
        textures = [ordered]@{
            temprate = "saintsdragons:textures/${fish}_temprate.png"
            warm = "saintsdragons:textures/${fish}_warm.png"
            warm_2 = "saintsdragons:textures/${fish}_warm_2.png"
        }
        clip = 'barbed_pagif.animation.idle'
        yaw_offset = 180
        author = 'Leon Saint'
        controllers = @(
            @{ name = 'movement'; transition_ticks = 2 }
            @{ name = 'action'; transition_ticks = 1 }
        )
    } | ConvertTo-Json -Depth 5 -Compress
    # HakugumaModel shares one juvenile texture. Adult variant keys are resource paths.
    foreach ($actor in @('hakuguma','baby_hakuguma')) {
        $body = "entity/hakuguma/$actor"
        $rig = [ordered]@{
            geometry = "saintsdragons:$body"
            animations = "saintsdragons:$body"
            texture = "saintsdragons:textures/$body.png"
            clip = 'animation.hakuguma.idle'
            yaw_offset = 180
            author = 'Leon Saint'
            transition_ticks = 5
            controllers = @(
                @{ name = 'movement'; transition_ticks = 5 }
                @{ name = 'vocal'; transition_ticks = 2 }
                @{ name = 'interaction'; transition_ticks = 1 }
            )
        }
        if ($actor -eq 'hakuguma') {
            $tex = 'saintsdragons:textures/entity/hakuguma/hakuguma'
            $rig.textures = [ordered]@{
                default_female = "${tex}_female.png"
                hakuguma_kintsugi = "${tex}_kintsugi.png"
                hakuguma_kintsugi_female = "${tex}_kintsugi_female.png"
            }
            $rig.equipment_layers = @("${tex}_saddle.png", "${tex}_chest.png")
        }
        $files["$assets/moddedmc/rigs/${actor}_display.json"] = $rig | ConvertTo-Json -Compress -Depth 5
    }
    foreach ($model in @('item/hakuguma_egg','block/hakuguma/hakuguma_egg_stage0',
                         'block/hakuguma/hakuguma_egg_stage1','block/hakuguma/hakuguma_egg_stage2')) {
        $copies["$assets/models/$model.json"] = "$assets/models/$model.json"
    }
}

if ($AllDragons) {
    # The released controllers override a few animation-file loop modes.
    $modeFile = Join-Path $PSScriptRoot '../mods/saints-dragons/tools/clip-modes.json'
    $clipModes = Get-Content -LiteralPath $modeFile -Raw -Encoding UTF8 | ConvertFrom-Json
    foreach ($model in $clipModes.PSObject.Properties) {
        $rigPath = "$assets/moddedmc/rigs/$($model.Name).json"
        if (!$files.Contains($rigPath)) {
            throw "Missing Saints playback descriptor: $rigPath"
        }
        $descriptor = $files[$rigPath] | ConvertFrom-Json
        if ($descriptor.PSObject.Properties['clip_modes']) {
            throw "Duplicate clip_modes source: $rigPath"
        }
        $descriptor | Add-Member -NotePropertyName clip_modes -NotePropertyValue $model.Value
        $files[$rigPath] = $descriptor | ConvertTo-Json -Depth 100 -Compress
    }
}

try {
    $inputJar = [IO.Compression.ZipFile]::OpenRead($source)
    try {
        $pack = [IO.Compression.ZipFile]::Open($scratch, [IO.Compression.ZipArchiveMode]::Create)
        try {
            if ($AllDragons) {
                Add-SaintsAssetNotices $pack (Join-Path (Split-Path $PSScriptRoot -Parent) 'mods/saints-dragons')
                foreach ($template in @(
                    'draconian_nucleus', 'igni_roost_bottom_left', 'igni_roost_bottom_right',
                    'igni_roost_top_left', 'igni_roost_top_right', 'ivy_house', 'varasuchus_roost'
                )) {
                    $copies["data/saintsdragons/structures/$template.nbt"] = "data/saintsdragons/structure/$template.nbt"
                }
                foreach ($entry in $inputJar.Entries) {
                    $path = $entry.FullName
                    # Keep original textures, metadata and GeckoLib art in this mod's own archive.
                    if ($path -ceq "$assets/saintsdragons.png" -or
                        $path -cmatch '^assets/saintsdragons/textures/.+\.png(?:\.mcmeta)?$') {
                        $copies[$path] = $path
                    } elseif ($path -cmatch '^assets/saintsdragons/geo/(.+\.geo\.json)$') {
                        $copies[$path] = "$assets/geckolib/models/$($Matches[1])"
                    } elseif ($path -cmatch '^assets/saintsdragons/animations/(.+\.animation\.json)$') {
                        # Keep the empty source alongside the nonempty GeckoLib armor adapter.
                        if ($path -ceq "$assets/animations/armor/blood_tempest_armor.animation.json") {
                            $copies[$path] = $path
                        } else {
                            $copies[$path] = "$assets/geckolib/animations/$($Matches[1])"
                        }
                    }
                    if ($path -cmatch '^assets/saintsdragons/models/item/[a-z0-9_]+_icon\.json$' -or
                        $path -eq "$assets/sounds.json" -or
                        $path -cmatch '^assets/saintsdragons/sounds/[a-z0-9_./-]+\.ogg$') {
                        $copies[$path] = $path
                    }
                    # Preserve legacy artwork metadata without replacing the current client adapters.
                    if (!$copies.Contains($path) -and
                        $path -cmatch '^assets/saintsdragons/((?:atlases|blockstates|models|particles|shaders)/[a-z0-9_./-]+\.json)$') {
                        $copies[$path] = "$assets/original/$($Matches[1])"
                    }
                }
            }
            $written = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
            foreach ($target in (@($copies.Values) + @($files.Keys))) {
                if (!$written.Add($target)) { throw "Duplicate staged path $target" }
            }
            foreach ($path in $copies.Keys) {
                $entry = $inputJar.GetEntry($path)
                if (-not $entry) { throw "Missing release asset $path" }
                $reader = $entry.Open()
                try {
                    $writer = $pack.CreateEntry($copies[$path]).Open()
                    try {
                        if ($path -eq 'data/saintsdragons/structures/ivy_house.nbt' -or $roosts.ContainsKey($path)) {
                            $memory = [IO.MemoryStream]::new()
                            $gzip = [IO.Compression.GZipStream]::new($reader, [IO.Compression.CompressionMode]::Decompress, $true)
                            try { $gzip.CopyTo($memory) } finally { $gzip.Dispose() }
                            $encoding = [Text.Encoding]::GetEncoding(28591)
                            $nbt = $encoding.GetString($memory.ToArray())
                            $memory.Dispose()
                            if ($path -eq 'data/saintsdragons/structures/ivy_house.nbt') {
                                # The 1.20.1 template has two palette names renamed in 26.3.
                                # Rewrite only complete NBT Name string tags, preserving other bytes.
                                $prefix = [string][char]8 + [char]0 + [char]4 + 'Name' + [char]0
                                foreach ($pair in @(@('minecraft:grass', 'minecraft:short_grass'), @('minecraft:chain', 'minecraft:iron_chain'))) {
                                    $old = $prefix + [char]$pair[0].Length + $pair[0]
                                    $new = $prefix + [char]$pair[1].Length + $pair[1]
                                    if (!$nbt.Contains($old)) { throw "Missing legacy Ivy house palette name $($pair[0])" }
                                    $nbt = $nbt.Replace($old, $new)
                                }
                                $nbt = Convert-IvyHouseDecorations $nbt
                            } else {
                                $nbt = Add-RoostResident $nbt $roosts[$path]
                            }
                            $bytes = $encoding.GetBytes($nbt)
                            $gzip = [IO.Compression.GZipStream]::new($writer, [IO.Compression.CompressionMode]::Compress, $true)
                            try { $gzip.Write($bytes, 0, $bytes.Length) } finally { $gzip.Dispose() }
                        } elseif ($path -eq "$assets/models/block/hakuguma/hakuguma_scale_block.json") {
                            # The release faces use #0, but the inherited cube_all slots also need #all.
                            $text = [IO.StreamReader]::new($reader)
                            try { $json = $text.ReadToEnd() | ConvertFrom-Json } finally { $text.Dispose() }
                            $json.textures | Add-Member -NotePropertyName all -NotePropertyValue $json.textures.'0'
                            $bytes = [Text.Encoding]::UTF8.GetBytes(($json | ConvertTo-Json -Depth 100 -Compress))
                            $writer.Write($bytes, 0, $bytes.Length)
                        } elseif ($path -eq "$assets/animations/objects/volitans/arrow_of_venom.animation.json") {
                            $text = [IO.StreamReader]::new($reader)
                            try { $json = $text.ReadToEnd() | ConvertFrom-Json } finally { $text.Dispose() }
                            $json.animations | Add-Member -NotePropertyName idle -NotePropertyValue @{ loop = $true; animation_length = 1; bones = @{} }
                            $bytes = [Text.Encoding]::UTF8.GetBytes(($json | ConvertTo-Json -Depth 100 -Compress))
                            $writer.Write($bytes, 0, $bytes.Length)
                        } elseif ($entry.Length -gt 8MB -and $path.EndsWith('.animation.json')) {
                            # Remove JSON whitespace outside strings while preserving every token.
                            $text = [IO.StreamReader]::new($reader)
                            try { $json = $text.ReadToEnd() } finally { $text.Dispose() }
                            $compact = [regex]::Replace($json, '("(?:\\.|[^"\\])*")|[ \t\r\n]+', '$1')
                            $bytes = [Text.Encoding]::UTF8.GetBytes($compact)
                            if ($bytes.Length -gt 8MB) { throw "Animation exceeds the host's asset limit: $path" }
                            $writer.Write($bytes, 0, $bytes.Length)
                        } else {
                            $reader.CopyTo($writer)
                        }
                    } finally { $writer.Dispose() }
                } finally { $reader.Dispose() }
            }
            foreach ($path in $files.Keys) {
                $writer = [IO.StreamWriter]::new($pack.CreateEntry($path).Open(), [Text.UTF8Encoding]::new($false))
                try { $writer.Write($files[$path]) } finally { $writer.Dispose() }
            }
            if ($textureFrames.Count -gt 0) {
                if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) {
                    Add-Type -AssemblyName System.Drawing
                    Write-IgnivorusFramesWindows $pack $inputJar $textureFrames
                } else {
                    Write-IgnivorusFramesJava $pack $source $textureFrames
                }
            }
        } finally { $pack.Dispose() }
    } finally { $inputJar.Dispose() }
    if ($AllDragons -and $LegacyClient) {
        python -B "$PSScriptRoot/stage-saints-spawn-eggs.py" $source $LegacyClient $scratch
        if ($LASTEXITCODE) { throw "Saint's Dragons spawn egg staging failed ($LASTEXITCODE)." }
    }
    if ([IO.File]::Exists($destination)) {
        [IO.File]::Replace($scratch, $destination, [NullString]::Value)
    } else {
        [IO.File]::Move($scratch, $destination)
    }
} finally {
    if ([IO.File]::Exists($scratch)) { [IO.File]::Delete($scratch) }
}
Write-Output $destination
