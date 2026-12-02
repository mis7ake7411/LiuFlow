pub(super) fn update_text(
    displayed: &mut Option<String>,
    text: &str,
    write: impl FnOnce(&str) -> bool,
) {
    if displayed.as_deref() != Some(text) && write(text) {
        *displayed = Some(text.to_owned());
    }
}

#[cfg(test)]
mod tests;
