use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, text_localization,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        text_localization::require().map(|_| ())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        registry.add_command("localization_probe", "Exercise text localization", 0)
    }

    fn command(&self, _tag: u64, command: Command<'_>) -> i32 {
        let Ok(localization) = text_localization::require() else {
            return 0;
        };
        let resolved = localization.resolve(
            r#"{"translate":"localization_probe.format","with":[{"translate":"item.minecraft.diamond"},{"translate":"block.minecraft.oak_log"}],"extra":[{"text":"!"}]}"#,
        );
        let passed = resolved.as_deref() == Some("Oak Log / Diamond / Oak Log / %!")
            && localization
                .resolve(r#"{"translate":"localization_probe.missing","fallback":"Fallback %s","with":["OK"]}"#)
                .as_deref()
                == Some("Fallback OK")
            && localization
                .resolve(r#"{"translate":"Missing.Key"}"#)
                .as_deref()
                == Some("Missing.Key")
            && localization.resolve(r#"{"text":""}"#).as_deref() == Some("")
            && localization.resolve(r#"{"selector":"@a"}"#).is_none()
            && localization.resolve(r#"{"text":"broken""#).is_none();
        moddedmc_api::info(&format!("localization probe passed={passed}"));
        if let Some(text) = resolved {
            command.reply(&text);
        }
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "localization_probe");
