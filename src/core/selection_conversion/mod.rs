use super::conversion::simplified_to_traditional;
use super::dictionary::Dictionary;

#[cfg(test)]
mod tests;

fn is_python_whitespace(character: char) -> bool {
    character.is_whitespace() || ('\u{001c}'..='\u{001f}').contains(&character)
}

/// Converts selected dictionary codes to plaintext candidates.
pub fn codes_to_text(dictionary: &Dictionary, text: &str) -> String {
    let normalized = text.replace("\r\n", "\n");
    normalized
        .trim_matches(is_python_whitespace)
        .split('\n')
        .map(|line| {
            line.split(' ')
                .filter(|token| !token.is_empty())
                .map(|token| {
                    let lowered = token.to_lowercase();
                    let lookup = lowered.trim_matches(is_python_whitespace);
                    if lookup.is_empty() {
                        return String::new();
                    }
                    dictionary
                        .selected_candidate_for(lookup)
                        .unwrap_or(&lowered)
                        .to_owned()
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Converts selected text to plaintext dictionary codes.
pub fn text_to_codes(dictionary: &Dictionary, text: &str) -> String {
    simplified_to_traditional(text)
        .replace('\r', "")
        .split('\n')
        .map(|line| {
            line.chars()
                .map(|character| {
                    let mut buffer = [0; 4];
                    let scalar = character.encode_utf8(&mut buffer);
                    dictionary
                        .shortest_code_for(scalar)
                        .unwrap_or(scalar)
                        .to_owned()
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}
