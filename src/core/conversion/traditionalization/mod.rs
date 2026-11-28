use std::collections::HashMap;
use std::sync::OnceLock;

const PHRASE_DATA: &str = include_str!("../../data/opencc/STPhrases.txt");
const CHARACTER_DATA: &str = include_str!("../../data/opencc/STCharacters.txt");

#[derive(Default)]
struct Dictionary {
    entries: HashMap<Vec<u16>, Vec<u16>>,
    min_key_len: usize,
    max_key_len: usize,
}

impl Dictionary {
    fn parse(contents: &str) -> Self {
        let mut entries = HashMap::new();
        let mut min_key_len = usize::MAX;
        let mut max_key_len = 0;

        for (line_index, line) in contents.lines().enumerate() {
            let row = line.trim();
            if row.is_empty() || row.starts_with('#') {
                continue;
            }

            let (key, candidates) = row.split_once('\t').unwrap_or_else(|| {
                panic!(
                    "conversion dictionary row {} must contain a tab",
                    line_index + 1
                )
            });
            let value = candidates.split(' ').next().unwrap_or_default();
            let key: Vec<u16> = key.encode_utf16().collect();
            let value: Vec<u16> = value.encode_utf16().collect();

            min_key_len = min_key_len.min(key.len());
            max_key_len = max_key_len.max(key.len());
            entries.insert(key, value);
        }

        Self {
            entries,
            min_key_len: if min_key_len == usize::MAX {
                0
            } else {
                min_key_len
            },
            max_key_len,
        }
    }
}

struct Dictionaries {
    phrases: Dictionary,
    characters: Dictionary,
}

fn dictionaries() -> &'static Dictionaries {
    static DICTIONARIES: OnceLock<Dictionaries> = OnceLock::new();

    DICTIONARIES.get_or_init(|| Dictionaries {
        phrases: Dictionary::parse(PHRASE_DATA),
        characters: Dictionary::parse(CHARACTER_DATA),
    })
}

#[derive(Clone, Copy)]
struct Hit<'a> {
    start: usize,
    end: usize,
    replacement: &'a [u16],
}

fn collect_hits<'a>(input: &[u16], dictionary: &'a Dictionary, claimed: &[bool]) -> Vec<Hit<'a>> {
    if dictionary.max_key_len == 0 || input.is_empty() {
        return Vec::new();
    }

    let mut hits = Vec::new();
    for start in 0..input.len() {
        let max_len = dictionary.max_key_len.min(input.len() - start);
        if max_len < dictionary.min_key_len {
            continue;
        }

        for key_len in dictionary.min_key_len..=max_len {
            let end = start + key_len;
            if claimed[start..end].iter().any(|is_claimed| *is_claimed) {
                continue;
            }
            if let Some(replacement) = dictionary.entries.get(&input[start..end]) {
                hits.push(Hit {
                    start,
                    end,
                    replacement,
                });
            }
        }
    }
    hits
}

fn select_hits<'a>(
    input: &[u16],
    dictionary: &'a Dictionary,
    claimed: &mut [bool],
) -> Vec<Hit<'a>> {
    let mut hits = collect_hits(input, dictionary, claimed);
    hits.sort_unstable_by(|left, right| {
        (right.end - right.start)
            .cmp(&(left.end - left.start))
            .then_with(|| left.start.cmp(&right.start))
    });

    let mut selected = Vec::new();
    for hit in hits {
        if claimed[hit.start..hit.end]
            .iter()
            .any(|is_claimed| *is_claimed)
        {
            continue;
        }
        claimed[hit.start..hit.end].fill(true);
        selected.push(hit);
    }
    selected
}

fn convert_span(input: &[u16], phrases: &Dictionary, characters: &Dictionary) -> Vec<u16> {
    let mut claimed = vec![false; input.len()];
    let mut replacements = select_hits(input, phrases, &mut claimed);
    replacements.extend(select_hits(input, characters, &mut claimed));
    replacements.sort_unstable_by_key(|hit| hit.start);

    let mut output = Vec::with_capacity(input.len());
    let mut cursor = 0;
    for hit in replacements {
        output.extend_from_slice(&input[cursor..hit.start]);
        output.extend_from_slice(hit.replacement);
        cursor = hit.end;
    }
    output.extend_from_slice(&input[cursor..]);
    output
}

fn convert_with_dictionaries(text: &str, phrases: &Dictionary, characters: &Dictionary) -> String {
    let input: Vec<u16> = text.encode_utf16().collect();
    let mut output = Vec::with_capacity(input.len());
    let mut span_start = 0;

    for (position, unit) in input.iter().copied().enumerate() {
        if is_sentence_separator(unit) {
            output.extend(convert_span(
                &input[span_start..position],
                phrases,
                characters,
            ));
            output.push(unit);
            span_start = position + 1;
        }
    }
    output.extend(convert_span(&input[span_start..], phrases, characters));

    String::from_utf16(&output).expect("conversion tables and input must remain valid UTF-16")
}

fn is_sentence_separator(unit: u16) -> bool {
    let Some(character) = char::from_u32(u32::from(unit)) else {
        return false;
    };

    character.is_whitespace()
        || matches!(u32::from(unit), 0x001c..=0x001f)
        || matches!(
            character,
            '-' | ','
                | '.'
                | '?'
                | '!'
                | '*'
                | '，'
                | '。'
                | '、'
                | '；'
                | '：'
                | '？'
                | '！'
                | '…'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '『'
                | '』'
                | '「'
                | '」'
                | '﹁'
                | '﹂'
                | '—'
                | '－'
                | '（'
                | '）'
                | '《'
                | '》'
                | '〈'
                | '〉'
                | '～'
                | '．'
                | '／'
                | '＼'
                | '︒'
                | '︑'
                | '︔'
                | '︓'
                | '︿'
                | '﹀'
                | '︹'
                | '︺'
                | '︙'
                | '︐'
                | '［'
                | '﹇'
                | '］'
                | '﹈'
                | '︕'
                | '︖'
                | '︰'
                | '︳'
                | '︴'
                | '︽'
                | '︾'
                | '︵'
                | '︶'
                | '｛'
                | '︷'
                | '｝'
                | '︸'
                | '﹃'
                | '﹄'
                | '【'
                | '︻'
                | '】'
                | '︼'
        )
}

pub fn simplified_to_traditional(text: &str) -> String {
    let dictionaries = dictionaries();
    convert_with_dictionaries(text, &dictionaries.phrases, &dictionaries.characters)
}

#[cfg(test)]
mod tests;
