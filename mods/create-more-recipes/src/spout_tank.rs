//! Keep unreadable tanks intact. A tick is not an opportunity to normalize
//! someone else's fluid payload, and an empty segment is not a parse error.
use super::block_spout::{CAPACITY_MB, Fluid, concrete_fluid_id};
use fastnbt::Value;

pub(super) fn read(entity: &Value) -> Option<Fluid> {
    let Value::Compound(root) = entity else {
        return None;
    };
    let Some(tanks) = root.get("Tanks") else {
        return Some(Fluid::empty());
    };
    let Value::List(tanks) = tanks else {
        return None;
    };
    // The release uses SmartFluidTankBehaviour.single. Never debit the first
    // of several segments if a foreign save supplied an ambiguous image.
    let [Value::Compound(segment)] = tanks.as_slice() else {
        return None;
    };
    let Some(content) = segment.get("TankContent") else {
        return Some(Fluid::empty());
    };
    let Value::Compound(content) = content else {
        return None;
    };
    let Some(fluid) = content.get("Fluid") else {
        return Some(Fluid::empty());
    };
    let Value::Compound(fluid) = fluid else {
        return None;
    };
    let Value::String(id) = fluid.get("id")? else {
        return None;
    };
    let amount = match fluid.get("amount")? {
        Value::Int(amount) => i64::from(*amount),
        Value::Long(amount) => *amount,
        Value::Short(amount) => i64::from(*amount),
        Value::Byte(amount) => i64::from(*amount),
        _ => return None,
    };
    let amount_mb = u32::try_from(amount).ok()?;
    if concrete_fluid_id(id).is_none() || !(1..=CAPACITY_MB).contains(&amount_mb) {
        return None;
    }
    Some(Fluid {
        id: id.clone(),
        amount_mb,
    })
}

// The caller owns the exact snapshot checked by read. A timer-only update
// must not rewrite any tank field, including the saved amount's numeric type.
pub(super) fn write_progress(entity: &mut Value, ticks: i32, remaining: Option<u32>) -> Option<()> {
    let Value::Compound(root) = entity else {
        return None;
    };
    if let Some(left) = remaining {
        let Value::List(tanks) = root.get_mut("Tanks")? else {
            return None;
        };
        let [Value::Compound(segment)] = tanks.as_mut_slice() else {
            return None;
        };
        let Value::Compound(content) = segment.get_mut("TankContent")? else {
            return None;
        };
        if left == 0 {
            content.remove("Fluid")?;
        } else {
            let Value::Compound(fluid) = content.get_mut("Fluid")? else {
                return None;
            };
            let amount = fluid.get_mut("amount")?;
            *amount = match amount {
                Value::Int(_) => Value::Int(i32::try_from(left).ok()?),
                Value::Long(_) => Value::Long(i64::from(left)),
                Value::Short(_) => Value::Short(i16::try_from(left).ok()?),
                Value::Byte(_) => Value::Byte(i8::try_from(left).ok()?),
                _ => return None,
            };
        }
    }
    root.insert("ProcessingTicks".into(), Value::Int(ticks));
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn tank(amount: Value) -> Value {
        tank_with_id("minecraft:water", amount)
    }

    fn tank_with_id(id: &str, amount: Value) -> Value {
        let data = Value::Compound(HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("amount".into(), amount),
            ("Marker".into(), Value::Int(12)),
        ]));
        let tank = Value::Compound(HashMap::from([
            (
                "TankContent".into(),
                Value::Compound(HashMap::from([("Fluid".into(), data)])),
            ),
            ("Keep".into(), Value::Int(91)),
        ]));
        Value::Compound(HashMap::from([
            ("Tanks".into(), Value::List(vec![tank])),
            ("ProcessingTicks".into(), Value::Int(64)),
        ]))
    }

    #[test]
    fn rejects_invalid_images_without_confusing_them_with_empty_tanks() {
        for amount in [
            Value::Byte(-1),
            Value::Short(0),
            Value::Int(1001),
            Value::Long(4_294_967_297),
            Value::String("500".into()),
        ] {
            assert!(read(&tank(amount)).is_none());
        }
        let mut image = tank(Value::Int(500));
        let Value::Compound(root) = &mut image else {
            unreachable!()
        };
        let Some(Value::List(segments)) = root.get_mut("Tanks") else {
            unreachable!()
        };
        segments.push(segments[0].clone());
        assert!(read(&image).is_none());
        assert_eq!(read(&Value::Compound(HashMap::new())), Some(Fluid::empty()));
    }

    #[test]
    fn invalid_saved_fluid_identity_is_unreadable_without_normalizing_the_image() {
        for id in [
            "bad:fluid:extra",
            "minecraft:bad fluid",
            ":water",
            "demo:",
            "#demo:ink",
            "",
            "empty",
            "minecraft:empty",
            "air",
            "minecraft:air",
        ] {
            let image = tank_with_id(id, Value::Int(500));
            let before = fastnbt::to_bytes(&image).unwrap();
            assert!(read(&image).is_none(), "{id}");
            assert_eq!(fastnbt::to_bytes(&image).unwrap(), before);
        }
        // Validation is lexical, not a registry lookup or a tank rewrite.
        // A previously supported bare saved spelling stays exactly bare.
        for id in ["water", "minecraft:water", "demo:ink"] {
            let image = tank_with_id(id, Value::Int(500));
            let before = fastnbt::to_bytes(&image).unwrap();
            assert_eq!(
                read(&image),
                Some(Fluid {
                    id: id.into(),
                    amount_mb: 500,
                })
            );
            assert_eq!(fastnbt::to_bytes(&image).unwrap(), before);
        }
    }

    #[test]
    fn timer_and_drain_preserve_numeric_width_and_metadata() {
        for (full, left) in [
            (Value::Byte(100), Value::Byte(50)),
            (Value::Short(1000), Value::Short(500)),
            (Value::Int(1000), Value::Int(500)),
            (Value::Long(1000), Value::Long(500)),
        ] {
            let mut image = tank(full.clone());
            let initial = read(&image).unwrap();
            write_progress(&mut image, 63, None).unwrap();
            write_progress(&mut image, 64, None).unwrap();
            assert_eq!(image, tank(full));
            write_progress(&mut image, 64, Some(initial.amount_mb / 2)).unwrap();
            assert_eq!(image, tank(left));
            write_progress(&mut image, 7, Some(0)).unwrap();
            assert_eq!(read(&image), Some(Fluid::empty()));
        }
    }
}
