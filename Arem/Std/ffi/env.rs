use std::string::String;

pub(super) fn argv() -> Vec<String> {
    std::env::args_os()
        .map(|value| value.to_string_lossy().into_owned())
        .collect()
}
