//! The fonts on this Mac that suit a query.

use std::collections::BTreeSet;

use core_text::{
    font_collection,
    font_descriptor::{SymbolicTraitAccessors as _, TraitAccessors as _},
};

/// Families whose letters all have the same width, by name. Asks the system
/// about every font, so call it in the background.
pub fn fixed_width() -> Vec<String> {
    let all = font_collection::create_for_all_families().get_descriptors();
    let mut found = BTreeSet::new();
    for font in all.iter().flatten() {
        if font.traits().symbolic_traits().is_monospace() {
            let family = font.family_name();
            // The system hides its own fonts behind a dot.
            if !family.starts_with('.') {
                found.insert(family);
            }
        }
    }
    found.into_iter().collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_fixed_width_fonts_only() {
        let start = std::time::Instant::now();
        let found = super::fixed_width();
        println!("{:?} {found:?}", start.elapsed());
        // These come with every Mac.
        for name in ["Menlo", "Monaco"] {
            assert!(found.iter().any(|family| family == name), "{name} is missing in {found:?}");
        }
        assert!(!found.iter().any(|family| family == "Helvetica"));
    }
}
