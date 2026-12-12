//! Passwords for signing keys, from the environment or the terminal

use anyhow::{Context, Result};
use std::io::IsTerminal;

/// The environment variable that holds the signing key's password, for use without a terminal.
pub(crate) const PASSWORD_VARIABLE: &str = "RUSTBRIDGE_SIGNING_KEY_PASSWORD";

/// The password in `RUSTBRIDGE_SIGNING_KEY_PASSWORD`, if it is set.
pub(crate) fn from_environment() -> Option<String> {
    std::env::var(PASSWORD_VARIABLE).ok()
}

/// Ask for a password on the terminal.
///
/// Fails at once if there is no terminal to ask on, rather than wait for ever.
pub(crate) fn prompt(message: &str) -> Result<String> {
    if !has_terminal() {
        anyhow::bail!("No terminal to ask for the password on. Set {PASSWORD_VARIABLE} instead.");
    }
    println!("{message}");
    rpassword::read_password().context("Failed to read password")
}

/// Whether rpassword has a terminal to read from.
///
/// rpassword reads the console itself, not standard input. On Windows it opens `CONIN$`,
/// which succeeds even in a CI job where no one is at the console, so the read would
/// wait for ever: a redirected standard input is the best sign of that. Elsewhere it
/// opens `/dev/tty`, which fails without a controlling terminal, and works while standard
/// input is redirected, as in `find . | xargs rustbridge pack`.
fn has_terminal() -> bool {
    if cfg!(windows) {
        std::io::stdin().is_terminal()
    } else {
        std::fs::File::open("/dev/tty").is_ok()
    }
}
