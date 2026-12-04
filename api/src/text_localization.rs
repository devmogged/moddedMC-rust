//! Context-free server-side plain text resolution of Minecraft components.

use crate::{InterfaceUnavailable, abi, require_interface};

#[derive(Clone, Copy)]
pub struct TextLocalization(&'static abi::TextLocalizationV1);

pub fn require() -> Result<TextLocalization, InterfaceUnavailable> {
    // SAFETY: this is the complete published v1 table.
    unsafe { require_interface(abi::TEXT_LOCALIZATION, 1) }.map(TextLocalization)
}

impl TextLocalization {
    /// Resolve a JSON component in en_us. Invalid, contextual or oversized
    /// components return None. A valid empty component returns Some("").
    pub fn resolve(self, json: &str) -> Option<String> {
        if json.len() > abi::MAX_COMPONENT_JSON {
            return None;
        }
        let mut bytes = Vec::new();
        // SAFETY: input and output sink live for the synchronous call.
        let ok =
            unsafe { (self.0.resolve)(abi::Str::from(json), crate::content::sink(&mut bytes)) };
        if !ok || bytes.len() > abi::MAX_LOCALIZED_TEXT {
            return None;
        }
        String::from_utf8(bytes).ok()
    }
}
