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
/// Fails at once if standard input is not a terminal. rpassword reads the console itself
/// (`CONIN$` on Windows, `/dev/tty` elsewhere), not standard input, so a process that
/// has a console with no one at it, such as a CI job on Windows, would otherwise wait
/// for ever.
pub(crate) fn prompt(message: &str) -> Result<String> {
    if !std::io::stdin().is_terminal() {
        anyhow::bail!("No terminal to ask for the password on. Set {PASSWORD_VARIABLE} instead.");
    }
    println!("{message}");
    rpassword::read_password().context("Failed to read password")
}
