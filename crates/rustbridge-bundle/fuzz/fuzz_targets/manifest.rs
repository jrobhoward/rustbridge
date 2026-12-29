//! Any manifest, in a zip file that is valid: changing one in place would only make its CRC-32 wrong

#![no_main]

use libfuzzer_sys::fuzz_target;
use rustbridge_bundle_fuzz::{use_bundle, zip_file};

fuzz_target!(|manifest: &[u8]| {
    use_bundle(&zip_file(&[
        ("manifest.json", manifest),
        ("lib/libtest.so", b"not a real library"),
        ("schema/messages.json", b"{}"),
    ]));
});
