pub use example_proc_macros::{add_one, debug_record};

#[macro_export]
macro_rules! twice {
    ($value:expr) => {
        $value + $value
    };
}

#[macro_export]
macro_rules! debug_string {
    ($value:expr) => {
        ::std::format!("{:?}", $value)
    };
}
