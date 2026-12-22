# Add only the named original 0.9.88 mounted displays for the matching adult.
function Add-SaintsMountedAbilityHud($rig, $copies, $assets, $name) {
    $roles = [ordered]@{}
    switch ($name) {
        'raevyx' {
            $kind='energy'; $energy='saintsdragons:beam_energy'; $active='moddedmc:rig_beaming'
            $roles=@{ base='raevyx_beam_base'; overlay='raevyx_beam_overlay'; white='raevyx_beam_overlay_flashes_white'; red='raevyx_beam_overlay_flashes_red'; icon='red_lightning' }
        }
        'ignivorus' {
            $kind='charge_and_energy'; $energy='saintsdragons:fire_energy'; $active='saintsdragons:fire_active'
            $roles=@{ base='ignivorus_fire_base'; overlay='ignivorus_fire_overlay'; white='ignivorus_fire_overlay_flashes_white'; red='ignivorus_fire_overlay_flashes_red'; icon='red_flame'; charge_base='fireball_charge_bar'; charge_flash='fireball_charge_bar_flashes'; one='fireball_first_charge'; two='fireball_second_charge'; three='fireball_third_charge' }
        }
        'volitans' {
            $kind='dual_energy'; $energy='saintsdragons:breath_energy'; $active='saintsdragons:breath_active'
            $roles=@{ base='volitans_water_gauge'; second='volitans_poison_gauge'; overlay='volitans_gauge_overlay'; red='volitans_gauge_overlay_red' }
        }
        default { return }
    }
    $sprites = [ordered]@{}
    foreach ($key in ($roles.Keys | Sort-Object)) {
        $path="textures/gui/$name/$($roles[$key]).png"
        $copies["$assets/$path"]="$assets/$path"
        $sprites[$key]="saintsdragons:$path"
    }
    $hud=[ordered]@{ kind=$kind; value=$energy; active=$active; toggle='saintsdragons:toggle_dragon_ui'; sprites=$sprites }
    if($kind -eq 'dual_energy'){ $hud.mode='saintsdragons:breath_poison' }
    if($kind -eq 'charge_and_energy'){ $hud.charge='saintsdragons:fireball_charge' }
    if($name -eq 'raevyx'){
        $hud.mode_notice=[ordered]@{
            state='saintsdragons:melee_secondary'; primary='ui.saintsdragons.melee_mode.primary'; secondary='ui.saintsdragons.melee_mode.secondary'
        }
    }
    $rig.ability_hud=$hud
}
