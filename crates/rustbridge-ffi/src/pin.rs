//! Keeping the plugin's library loaded after the host closes it
//!
//! Rust's standard library registers a destructor with the C library for each
//! thread that uses it, and never takes it back. If the host unloads this
//! library while such a thread is alive, the thread's exit calls a function
//! that is no longer in memory (<https://github.com/rust-lang/rust/issues/91979>).
//! See "Known Issues" in `docs/PLUGIN_LIFECYCLE.md`.

/// Ask the operating system never to unload the library this code is in
///
/// Does nothing if it can't, and on platforms where it is not needed (macOS
/// keeps the library loaded) or not wanted (on Windows, hosts delete their
/// extracted copy once it is unloaded). Miri does not support the calls it makes.
pub(crate) fn keep_library_loaded() {
    #[cfg(all(
        not(miri),
        any(all(target_os = "linux", target_env = "gnu"), target_os = "freebsd")
    ))]
    {
        static PINNED: std::sync::Once = std::sync::Once::new();
        PINNED.call_once(|| {
            pin();
        });
    }
}

/// Mark this library so that it is never unloaded, and return whether it worked
#[cfg(all(
    not(miri),
    any(all(target_os = "linux", target_env = "gnu"), target_os = "freebsd")
))]
fn pin() -> bool {
    let mut info = std::mem::MaybeUninit::<libc::Dl_info>::zeroed();
    let here = pin as fn() -> bool as *const std::ffi::c_void;
    // SAFETY: `info` is valid for writes, and `here` is only looked up
    if unsafe { libc::dladdr(here, info.as_mut_ptr()) } == 0 {
        return false;
    }
    // SAFETY: zeroed is a valid `Dl_info`, and dladdr succeeded
    let info = unsafe { info.assume_init() };
    if info.dli_fname.is_null() {
        return false;
    }
    // RTLD_NOLOAD finds the loaded library by the name it was loaded with, so
    // this works even if the file has been deleted, and never loads another
    let flags = libc::RTLD_LAZY | libc::RTLD_NOLOAD | libc::RTLD_NODELETE;
    // SAFETY: the name is a C string that lives as long as this library
    let handle = unsafe { libc::dlopen(info.dli_fname, flags) };
    if handle.is_null() {
        return false;
    }
    // SAFETY: opened above; the library stays loaded because of RTLD_NODELETE
    unsafe { libc::dlclose(handle) };
    true
}
