//! Keys for signing bundles.

use std::fmt;

use minisign::{KeyAlgorithm, SecretKey, SecretKeyBox};

use crate::{BundleError, BundleResult};

/// A decrypted minisign secret key and its public key, used to sign bundles.
///
/// Built from the key files `rustbridge keygen` (or `minisign -G`) writes. The
/// minisign library's own types are not part of this crate's API, so
/// upgrading that library is not a breaking change here.
///
/// The `Debug` output shows the public key only.
#[derive(Clone)]
pub struct SigningKey {
    public_key_base64: String,
    secret_key: SecretKey,
}

impl SigningKey {
    /// Decrypt a minisign secret key.
    ///
    /// # Arguments
    /// * `secret_key_file` - The contents of the secret key file (`*.key`)
    /// * `password` - The key's password, or `None` for an unencrypted key
    /// * `public_key_base64` - The matching public key in base64 format (the
    ///   second line of the `.pub` file); it is embedded in the manifest
    ///
    /// # Errors
    ///
    /// [`BundleError::InvalidSigningKey`] if `secret_key_file` is not a
    /// minisign secret key, or the password is wrong.
    pub fn from_minisign(
        secret_key_file: &str,
        password: Option<String>,
        public_key_base64: impl Into<String>,
    ) -> BundleResult<Self> {
        let key_box = SecretKeyBox::from_string(secret_key_file)
            .map_err(|e| BundleError::InvalidSigningKey(format!("invalid key file format: {e}")))?;
        // into_secret_key(None) would prompt for a password on the terminal
        let secret_key = match password {
            Some(password) => key_box.into_secret_key(Some(password)),
            None => key_box.into_unencrypted_secret_key(),
        }
        .map_err(|_| {
            BundleError::InvalidSigningKey("invalid password or corrupted key file".into())
        })?;
        if secret_key.algorithm() != KeyAlgorithm::Ed25519 {
            return Err(BundleError::InvalidSigningKey(format!(
                "{} keys are not supported, only Ed25519",
                secret_key.algorithm()
            )));
        }
        Ok(Self {
            public_key_base64: public_key_base64.into(),
            secret_key,
        })
    }

    /// The public key in base64 format, as embedded in the manifest.
    #[must_use]
    pub fn public_key_base64(&self) -> &str {
        &self.public_key_base64
    }

    /// Sign data. Returns the contents of a `.minisig` file.
    pub(crate) fn sign(&self, data: &[u8]) -> BundleResult<String> {
        let signature_box = minisign::sign(
            None, // No public key needed for signing
            &self.secret_key,
            data,
            None, // No trusted comment
            None, // No untrusted comment
        )
        .map_err(|e| BundleError::Io(std::io::Error::other(format!("Failed to sign data: {e}"))))?;

        Ok(signature_box.to_string())
    }

    #[cfg(test)]
    pub(crate) fn from_parts(public_key_base64: String, secret_key: SecretKey) -> Self {
        Self {
            public_key_base64,
            secret_key,
        }
    }
}

impl fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SigningKey")
            .field("public_key_base64", &self.public_key_base64)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
#[path = "signing_tests.rs"]
mod signing_tests;
