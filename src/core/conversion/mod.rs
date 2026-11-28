use std::collections::HashMap;
use std::sync::OnceLock;

const GENERATED_PAIRS: &str = include_str!("../data/trad2simple.tsv");

fn mapping() -> &'static HashMap<char, char> {
    static MAPPING: OnceLock<HashMap<char, char>> = OnceLock::new();

    MAPPING.get_or_init(|| {
        let mut mapping = HashMap::new();
        for row in GENERATED_PAIRS.lines() {
            if row.starts_with('#') {
                continue;
            }
            let (traditional, simplified) = row
                .split_once('\t')
                .expect("generated conversion row must contain a tab");
            let mut traditional = traditional.chars();
            let mut simplified = simplified.chars();
            let traditional_character = traditional
                .next()
                .expect("generated traditional field must contain one character");
            let simplified_character = simplified
                .next()
                .expect("generated simplified field must contain one character");
            assert!(traditional.next().is_none());
            assert!(simplified.next().is_none());
            mapping
                .entry(traditional_character)
                .or_insert(simplified_character);
        }
        mapping
    })
}

pub fn traditional_to_simplified(text: &str) -> String {
    let mapping = mapping();
    text.chars()
        .map(|character| mapping.get(&character).copied().unwrap_or(character))
        .collect()
}

mod traditionalization;

pub use traditionalization::simplified_to_traditional;
