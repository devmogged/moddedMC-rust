//! Probe the real one-time engine callback in fresh processes, without adding production counters.

use std::{env, process::Command};

use super::{Registration, register, target_carrier};
use pumpkin_core::entity::named_entity::install_attribute_restore;
use pumpkin_data::{data_component_impl::combat::attribute_from_name, entity::EntityType};

const CASE: &str = "MODDEDMC_TEST_ATTRIBUTE_RESTORE_REGISTRATION";
const TEST: &str = "mobs::attribute_restore_tests::install_only_after_a_declared_attribute";

#[test]
fn install_only_after_a_declared_attribute() {
    if let Ok(case) = env::var(CASE) {
        assert!(matches!(
            case.as_str(),
            "empty" | "plain" | "later-declared"
        ));
        register("probe", Vec::new());
        if case != "empty" {
            let plain = Registration::new("probe:plain", &EntityType::VILLAGER, Vec::new());
            register("probe", vec![plain]);
            assert!(target_carrier("probe:plain").is_some());
        }
        if case == "later-declared" {
            let attack = attribute_from_name("minecraft:attack_damage").expect("stock attribute");
            let declared =
                Registration::new("probe:declared", &EntityType::VILLAGER, vec![(attack, 6.5)]);
            register("probe", vec![declared]);
            assert!(target_carrier("probe:declared").is_some());
        }
        // A successful sentinel install means stock hydration still has no subscriber.
        // This sacrificial process exits immediately and never starts an actual world.
        assert_eq!(
            install_attribute_restore(|_, _| {}),
            case != "later-declared"
        );
        println!("verified admission: {case}");
        return;
    }

    let executable = env::current_exe().expect("test binary");
    for case in ["empty", "plain", "later-declared"] {
        let output = Command::new(&executable)
            .args(["--exact", TEST, "--nocapture"])
            .env(CASE, case)
            .output()
            .expect("start an isolated registration probe");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains(&format!("verified admission: {case}")),
            "registration case {case}: {stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
