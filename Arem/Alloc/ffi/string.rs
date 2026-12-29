extern crate alloc;

pub(super) fn concat(
    (mut left, right): (alloc::string::String, alloc::string::String),
) -> alloc::string::String {
    left.push_str(&right);
    left
}

pub(super) fn chars(text: alloc::string::String) -> alloc::vec::Vec<char> {
    text.chars().collect()
}

pub(super) fn push_char(
    (mut text, character): (alloc::string::String, char),
) -> alloc::string::String {
    text.push(character);
    text
}
