use std::borrow::Cow;

/// Hosted executable fixtures historically imported the combined Core.IO API.
/// Keep their type/ownership scenarios unchanged while writing explicit Std.IO
/// imports into the actual fixture files. Namespace/no_std tests use raw sources.
pub fn hosted_source(source: &str) -> Cow<'_, str> {
    let source = if !source.contains("open Std.IO")
        && (source.contains("print_line") || source.contains("IoError"))
        && source.contains("open Core.IO\n")
    {
        Cow::Owned(source.replace("open Core.IO\n", "open Core.IO\nopen Std.IO\n"))
    } else {
        Cow::Borrowed(source)
    };
    // Legacy console fixtures deliberately expect panic-on-write behavior.
    // Tests of returned stdout errors use the qualified fallible function.
    if source.contains("open Std.IO")
        && source.contains("print_line")
        && !source.contains("Std.IO.print_line")
        && !source.contains("print_line_or_panic")
    {
        Cow::Owned(source.replace("print_line", "print_line_or_panic"))
    } else {
        source
    }
}
