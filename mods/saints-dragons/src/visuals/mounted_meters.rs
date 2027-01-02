//! Values sampled from an occupied living carrier. No client timers predict ability state.
use super::{HashMap, Value};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Unit(u32);

impl Unit {
    pub(crate) fn checked(value: f32) -> Option<Self> {
        (0.0..=1.0)
            .contains(&value)
            .then(|| Self(if value == 0.0 { 0 } else { value.to_bits() }))
    }
    fn nbt(self) -> Value {
        Value::Float(f32::from_bits(self.0))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Meters {
    Ignivorus {
        charge: u8,
        energy: Unit,
        active: bool,
    },
    Volitans {
        energy: Unit,
        poison: bool,
        active: bool,
    },
}

impl Meters {
    pub(super) fn write(self, species: &str, custom: &mut HashMap<String, Value>) {
        let mut put = |key: &str, value: Value| {
            custom.insert(format!("saintsdragons:{key}"), value);
        };
        match (species, self) {
            (
                "ignivorus",
                Self::Ignivorus {
                    charge,
                    energy,
                    active,
                },
            ) => {
                put("fireball_charge", Value::Int(i32::from(charge)));
                put("fire_energy", energy.nbt());
                put("fire_active", Value::Byte(i8::from(active)));
            }
            (
                "volitans",
                Self::Volitans {
                    energy,
                    poison,
                    active,
                },
            ) => {
                put("breath_energy", energy.nbt());
                put("breath_poison", Value::Byte(i8::from(poison)));
                put("breath_active", Value::Byte(i8::from(active)));
            }
            _ => {}
        }
    }
}
