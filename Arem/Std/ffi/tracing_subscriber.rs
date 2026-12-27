use ::tracing_subscriber::util::{SubscriberInitExt, TryInitError};

pub(super) fn init() -> Result<(), TryInitError> {
    ::tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(::tracing::Level::INFO)
        .finish()
        .try_init()
}
