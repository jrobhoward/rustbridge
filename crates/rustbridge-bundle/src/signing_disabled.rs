//! Stand-in for the `signing` module without the `sign` feature.

use crate::BundleResult;
use crate::loader::Algorithm;

/// Has no values, so that [`BundleBuilder`](crate::BundleBuilder) never signs.
#[derive(Debug)]
pub(crate) enum SigningKey {}

impl SigningKey {
    pub(crate) fn sign(&self, _data: &[u8]) -> BundleResult<String> {
        match *self {}
    }

    pub(crate) fn algorithm(&self) -> Algorithm {
        match *self {}
    }
}
