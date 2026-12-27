pub(super) fn trace(message: String) {
    ::tracing::trace!(message = %message);
}

pub(super) fn debug(message: String) {
    ::tracing::debug!(message = %message);
}

pub(super) fn info(message: String) {
    ::tracing::info!(message = %message);
}

pub(super) fn warn(message: String) {
    ::tracing::warn!(message = %message);
}

pub(super) fn error(message: String) {
    ::tracing::error!(message = %message);
}
