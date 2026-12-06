# Worn models from Saint's Dragons 0.9.88; item sprites remain the inventory models.
function Add-ArmorRigs($copies, $files, $assets) {
    $sets = [ordered]@{}
    foreach ($name in @('dragonlord', 'blood_tempest', 'draconian')) {
        $set = [ordered]@{
            items = @('helmet', 'chestplate', 'leggings', 'boots' | ForEach-Object { "saintsdragons:${name}_$_" })
        }
        if ($name -eq 'draconian') {
            $set.textures = @(0..3 | ForEach-Object { "saintsdragons:textures/armor/draconian_armor_layer_1_$_.png" })
            $set.inner_texture = 'saintsdragons:textures/armor/draconian_armor_layer_2.png'
            $set.frame_ms = 150
        } else {
            $path = "armor/${name}_armor"
            $copies["$assets/geo/$path.geo.json"] = "$assets/geckolib/models/$path.geo.json"
            $set.geometry = "saintsdragons:$path"
            $set.animations = "saintsdragons:$path"
            $set.textures = @("saintsdragons:textures/$path.png")
            if ($name -eq 'blood_tempest') {
                $set.head_bone = 'armorhead'
                # The released armor has no animations. GeckoLib 5 requires one clip per file.
                $files["$assets/geckolib/animations/$path.animation.json"] = @{
                    format_version = '1.8.0'
                    animations = @{ idle = @{ loop = $true; animation_length = 1; bones = @{} } }
                } | ConvertTo-Json -Depth 8 -Compress
            } else {
                $copies["$assets/animations/$path.animation.json"] = "$assets/geckolib/animations/$path.animation.json"
                $set.glide = 'animation.dragonlord_armor.glide'
                $set.flap = 'animation.dragonlord_armor.flap'
                $set.flap_sound = 'saintsdragons:dragonlord_armor_flap'
                $set.dive = [ordered]@{
                    leftwing = @(-4.49,-3.48,22.68)
                    leftforewing = @(-0.08,62.5,-0.7)
                    leftfinger1 = @(3.5,-57.66,7.3)
                    leftfinger2 = @(0,-25,0)
                    leftfinger3 = @(0,-27.5,0)
                    rightwing = @(-4.49,3.48,-22.68)
                    rightforewing = @(-0.08,-62.5,0.7)
                    rightfinger1 = @(3.5,57.66,-7.3)
                    rightfinger2 = @(0,25,0)
                    rightfinger3 = @(0,27.5,0)
                }
            }
        }
        foreach ($id in @($set.textures) + @($set.inner_texture)) {
            if ($id) {
                $texture = $id.Split(':', 2)[1]
                $copies["$assets/$texture"] = "$assets/$texture"
            }
        }
        $sets[$name] = $set
    }
    $files["$assets/moddedmc/armor.json"] = $sets | ConvertTo-Json -Depth 12 -Compress
}
