//! Log level changes after logging has been initialized

use crate::callback::LogCallbackManager;
use once_cell::sync::OnceCell;
use rustbridge_core::LogLevel;
use tracing_subscriber::Registry;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::reload::Handle;

/// The level filter of the subscriber installed by `init_logging`
pub(crate) static FILTER: OnceCell<Handle<LevelFilter, Registry>> = OnceCell::new();

/// Set the log level for every plugin instance in the process
///
/// Can be called before or after [`init_logging`](crate::init_logging).
pub fn set_log_level(level: LogLevel) {
    LogCallbackManager::global().set_level(level);

    if let Some(filter) = FILTER.get()
        && let Err(e) = filter.reload(convert_level_to_filter(level))
    {
        tracing::warn!("Failed to reload tracing filter: {}", e);
    }
}

/// Convert LogLevel to tracing LevelFilter
pub(crate) fn convert_level_to_filter(level: LogLevel) -> LevelFilter {
    match level {
        LogLevel::Trace => LevelFilter::TRACE,
        LogLevel::Debug => LevelFilter::DEBUG,
        LogLevel::Info => LevelFilter::INFO,
        LogLevel::Warn => LevelFilter::WARN,
        LogLevel::Error => LevelFilter::ERROR,
        LogLevel::Off => LevelFilter::OFF,
        // LogLevel is non-exhaustive: filter a level added later like the default one
        _ => LevelFilter::INFO,
    }
}
