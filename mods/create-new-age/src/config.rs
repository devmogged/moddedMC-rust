//! Native startup configuration using the exact release's server TOML keys.
use std::sync::OnceLock;
use toml::Value;

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub su_to_energy: f64,
    pub max_coils: usize,
    pub conductivity: f64,
    pub depth: u32,
    pub energiser_speed: f64,
    pub overheating: f64,
    pub passive_heat: f64,
    pub pipe_loss: f64,
    pub heater_heat: f64,
    pub solar_heat: f64,
    pub wire_length: i32,
    pub light_capacity: i64,
    pub light_extraction: i64,
    pub motor_su: f64,
    pub motor_capacity: [i64; 3],
    pub motor_speed: [i32; 3],
    pub motor_stress: [f32; 3],
    pub extension_multiplier: [f32; 2],
    pub extension_capacity: [i64; 2],
    pub extension_step: [i32; 2],
    pub max_rods: usize,
    pub rod_heat: f64,
    pub rod_loss: f64,
    pub explosion_scale: f64,
    pub explosion_fire: bool,
    pub overheat_explosion: f64,
    pub geiger: bool,
    pub nausea: bool,
}
pub const DEFAULT: Settings = Settings {
    su_to_energy: crate::release_settings::SU_TO_ENERGY,
    max_coils: 8,
    conductivity: 1.,
    depth: 24,
    energiser_speed: 1.,
    overheating: 1.,
    passive_heat: 1.,
    pipe_loss: 1.,
    heater_heat: 1.,
    solar_heat: 1.,
    wire_length: 16,
    light_capacity: 10000,
    light_extraction: 1,
    motor_su: 1.,
    motor_capacity: [16000, 64000, 128000],
    motor_speed: [128, 256, 256],
    motor_stress: [512., 2048., 8192.],
    extension_multiplier: [2., 8.],
    extension_capacity: [64000, 256000],
    extension_step: [1, 8],
    max_rods: 32,
    rod_heat: 30.,
    rod_loss: 25.,
    explosion_scale: 2.,
    explosion_fire: true,
    overheat_explosion: 0.9,
    geiger: true,
    nausea: true,
};
static SETTINGS: OnceLock<Settings> = OnceLock::new();
pub fn get() -> &'static Settings {
    SETTINGS.get().unwrap_or(&DEFAULT)
}

fn float(root: Option<&Value>, key: &str, default: f64, min: f64) -> f64 {
    ranged_float(root, key, default, min, f64::MAX)
}

fn ranged_float(root: Option<&Value>, key: &str, default: f64, min: f64, max: f64) -> f64 {
    root.and_then(|r| r.get(key))
        .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
        .filter(|v| (min..=max).contains(v))
        .unwrap_or(default)
}
fn int(root: Option<&Value>, key: &str, default: i32, min: i32) -> i32 {
    root.and_then(|r| r.get(key))
        .and_then(Value::as_integer)
        .and_then(|n| i32::try_from(n).ok())
        .filter(|n| *n >= min)
        .unwrap_or(default)
}
fn boolean(root: Option<&Value>, key: &str, default: bool) -> bool {
    root.and_then(|r| r.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(default)
}
fn parse(root: &Value) -> Settings {
    let top = Some(root);
    let motor = root.get("Motors");
    let extension = root.get("Motor Extensions");
    let reactor = root.get("Reactor");
    let d = DEFAULT;
    let tiers = ["basic", "advanced", "reinforced"];
    let extensions = ["basic", "advanced"];
    Settings {
        su_to_energy: ranged_float(
            top,
            "suToEnergy",
            d.su_to_energy,
            crate::release_settings::SU_TO_ENERGY_MIN,
            crate::release_settings::SU_TO_ENERGY_MAX,
        ),
        max_coils: int(top, "maxCoils", d.max_coils as i32, 0) as usize,
        conductivity: float(top, "conductivityMultiplier", d.conductivity, 0.),
        depth: int(top, "maxPathfindingDepth", d.depth as i32, 1) as u32,
        energiser_speed: float(top, "energiserSpeedMultiplier", d.energiser_speed, 0.),
        overheating: float(top, "overheatingMultiplier", d.overheating, -1.),
        passive_heat: float(top, "passiveHeatSourceMultiplier", d.passive_heat, 0.),
        pipe_loss: float(top, "passivePipeHeatLoss", d.pipe_loss, 0.),
        heater_heat: float(top, "boilerRequiredHeatMultiplier", d.heater_heat, 0.),
        solar_heat: float(top, "solarPanelHeatMultiplier", d.solar_heat, 0.),
        wire_length: int(top, "maxWireLength", d.wire_length, 1),
        light_capacity: i64::from(int(top, "streetLightCapacity", d.light_capacity as i32, 0)),
        light_extraction: i64::from(int(
            top,
            "streetLightLevelExtraction",
            d.light_extraction as i32,
            0,
        )),
        motor_su: float(motor, "motorSuMultiplier", d.motor_su, 0.),
        motor_capacity: std::array::from_fn(|i| {
            i64::from(int(
                motor,
                &format!("{}MotorCapacity", tiers[i]),
                d.motor_capacity[i] as i32,
                1,
            ))
        }),
        motor_speed: std::array::from_fn(|i| {
            float(
                motor,
                &format!("{}MotorSpeed", tiers[i]),
                f64::from(d.motor_speed[i]),
                1.,
            ) as i32
        }),
        motor_stress: std::array::from_fn(|i| {
            float(
                motor,
                &format!("{}MotorStress", tiers[i]),
                f64::from(d.motor_stress[i]),
                1.,
            )
            .min(f64::from(f32::MAX)) as f32
        }),
        extension_multiplier: std::array::from_fn(|i| {
            float(
                extension,
                &format!("{}MotorExtensionMultiplier", extensions[i]),
                f64::from(d.extension_multiplier[i]),
                1.,
            )
            .min(f64::from(f32::MAX)) as f32
        }),
        extension_capacity: std::array::from_fn(|i| {
            i64::from(int(
                extension,
                &format!("{}MotorExtensionExtraCapacity", extensions[i]),
                d.extension_capacity[i] as i32,
                1,
            ))
        }),
        extension_step: std::array::from_fn(|i| {
            int(
                extension,
                &format!("{}MotorExtensionScrollStep", extensions[i]),
                d.extension_step[i],
                1,
            )
        }),
        max_rods: int(reactor, "maxRodsInDirection", d.max_rods as i32, 0) as usize,
        rod_heat: float(reactor, "ReactorRodHeat", d.rod_heat, 0.),
        rod_loss: float(reactor, "ReactorRodHeatLoss", d.rod_loss, 0.),
        explosion_scale: float(
            reactor,
            "radiationDamageExplosionScale",
            d.explosion_scale,
            0.,
        ),
        explosion_fire: boolean(reactor, "radiationDamageExplosionFire", d.explosion_fire),
        overheat_explosion: float(
            reactor,
            "reactorOverheatExplosionMultiplier",
            d.overheat_explosion,
            0.,
        ),
        geiger: boolean(reactor, "geigerCounterSounds", d.geiger),
        nausea: boolean(reactor, "nauseaInducingRadiation", d.nausea),
    }
}

pub fn load() {
    SETTINGS.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("server.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Value>(&text) {
                Ok(root) => parse(&root),
                Err(error) => {
                    moddedmc_api::warn(&format!("New Age: invalid {}: {error}", path.display()));
                    DEFAULT
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Err(error) = std::fs::write(&path, include_str!("../server-defaults.toml")) {
                    moddedmc_api::warn(&format!(
                        "New Age: cannot write {}: {error}",
                        path.display()
                    ));
                }
                DEFAULT
            }
            Err(error) => {
                moddedmc_api::warn(&format!("New Age: cannot read {}: {error}", path.display()));
                DEFAULT
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_stress_conversion_keeps_finite_range_and_fallback() {
        for (toml, expected) in [
            ("", 0.029296875_f64),
            ("suToEnergy = 0", 0.0),
            ("suToEnergy = 0.03125", 0.03125),
            ("suToEnergy = 1.7976931348623157e308", f64::MAX),
            ("suToEnergy = -0.000001", 0.029296875),
            ("suToEnergy = inf", 0.029296875),
        ] {
            let root: Value = toml::from_str(toml).unwrap();
            assert_eq!(parse(&root).su_to_energy.to_bits(), expected.to_bits());
        }
    }
}
