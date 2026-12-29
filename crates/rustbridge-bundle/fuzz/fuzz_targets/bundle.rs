//! Any file, opened as a bundle

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bundle: &[u8]| rustbridge_bundle_fuzz::use_bundle(bundle));
