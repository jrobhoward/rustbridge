//! Check for leaks: do the same work again and again, and look for anything
//! that grows every time.
//!
//! ```bash
//! cargo build --release -p hello-plugin
//! cargo run --release -p rustbridge-consumer --example leak_check
//! ```
//!
//! This loads hello-plugin as a host application does. After each round of work
//! it asks the operating system for the heap memory in use, the open file
//! descriptors (handles on Windows), the thread-local storage (TLS) keys (TLS
//! and FLS slots on Windows) and the loaded libraries of the whole process, so
//! the plugin's are included. The first round is a warm-up. What grows in *every* later round
//! is a leak; a table that grows once is not.
//!
//! Loading a bundle repeatedly is known to leave something behind (see "Loading
//! a Bundle Repeatedly" in `docs/PLUGIN_LIFECYCLE.md`). That scenario has an
//! allowance, so it fails only if it gets worse.
//!
//! Windows unloads the library when its last plugin is closed, and its globals
//! are lost each time. So that this does not hide a leak of rustbridge's own,
//! the library is kept loaded there while the scenarios load the same file, as
//! "On Windows" in `docs/PLUGIN_LIFECYCLE.md` suggests. Loading a bundle still
//! unloads each copy.
//!
//! The exit status is 0 if nothing leaked, 1 if something did, and 2 if it could
//! not be checked, which is not a pass. The check first leaks on purpose, to
//! show that it would notice.
//!
//! It works on macOS, on Linux with glibc 2.33 or later, and on Windows. Set
//! `HELLO_PLUGIN` to use a library other than `target/release`'s. To find out
//! what allocated memory that leaks, run it under a heap profiler.

use rustbridge_bundle::{BundleBuilder, Manifest, Platform};
use rustbridge_consumer::{
    LogCallbackFn, NativePlugin, NativePluginLoader, PluginConfig, SignatureCheck,
};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

type Outcome<T = ()> = Result<T, Box<dyn Error>>;

/// Rounds measured after the warm-up
const ROUNDS: usize = 5;
/// Heap growth in one round that is taken for noise
const HEAP_NOISE: i64 = 1024;
const MSG_BENCH_SMALL: u32 = 1;

/// What the process uses, or by how much that grew
#[derive(Clone, Copy, Default)]
struct Usage {
    heap_bytes: i64,
    /// Open file descriptors, or handles on Windows
    descriptors: i64,
    /// TLS keys, or TLS and FLS slots on Windows
    tls_keys: i64,
    libraries: i64,
}

/// What `Usage::descriptors` counts
const DESCRIPTORS: &str = if cfg!(windows) {
    "handles"
} else {
    "descriptors"
};

#[cfg(target_os = "macos")]
mod system {
    use super::Usage;
    use std::os::unix::process::CommandExt;

    /// `malloc_statistics_t` in `<malloc/malloc.h>`
    #[repr(C)]
    #[derive(Default)]
    struct MallocStatistics {
        blocks_in_use: u32,
        size_in_use: usize,
        max_size_in_use: usize,
        size_allocated: usize,
    }

    unsafe extern "C" {
        fn malloc_zone_statistics(zone: *mut std::ffi::c_void, stats: *mut MallocStatistics);
        fn _dyld_image_count() -> u32;
    }

    /// Start this program again without malloc's "nano" zone, which counts the
    /// free blocks it caches as in use. It can only be turned off at the start.
    pub fn prepare() -> std::io::Result<()> {
        const NANO_ZONE: &str = "MallocNanoZone";
        if std::env::var_os(NANO_ZONE).is_some_and(|v| v == "0") {
            return Ok(());
        }
        // `exec` returns only if it fails
        Err(std::process::Command::new(std::env::current_exe()?)
            .env(NANO_ZONE, "0")
            .exec())
    }

    pub fn usage() -> Option<Usage> {
        let mut stats = MallocStatistics::default();
        // SAFETY: `stats` has the layout of `malloc_statistics_t`; a null zone means all zones
        unsafe { malloc_zone_statistics(std::ptr::null_mut(), &mut stats) };
        Some(Usage {
            heap_bytes: i64::try_from(stats.size_in_use).ok()?,
            descriptors: super::entries("/dev/fd")?,
            tls_keys: super::tls_keys(),
            // SAFETY: takes no arguments and has no preconditions
            libraries: i64::from(unsafe { _dyld_image_count() }),
        })
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod system {
    use super::Usage;
    use std::collections::HashSet;

    /// `struct mallinfo2` in `<malloc.h>` (glibc 2.33 or later)
    #[repr(C)]
    struct Mallinfo2 {
        arena: usize,
        ordblks: usize,
        smblks: usize,
        hblks: usize,
        /// Bytes in blocks with a mapping of their own
        hblkhd: usize,
        usmblks: usize,
        fsmblks: usize,
        /// Bytes in use in all arenas
        uordblks: usize,
        fordblks: usize,
        keepcost: usize,
    }

    unsafe extern "C" {
        fn mallinfo2() -> Mallinfo2;
    }

    pub fn usage() -> Option<Usage> {
        // SAFETY: takes no arguments, and `Mallinfo2` has the layout of `struct mallinfo2`
        let info = unsafe { mallinfo2() };
        let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
        let libraries: HashSet<&str> = maps
            .lines()
            .filter_map(|line| line.find('/').map(|start| &line[start..]))
            .filter(|path| path.contains(".so"))
            .collect();
        Some(Usage {
            heap_bytes: i64::try_from(info.uordblks + info.hblkhd).ok()?,
            descriptors: super::entries("/proc/self/fd")?,
            tls_keys: super::tls_keys(),
            libraries: i64::try_from(libraries.len()).ok()?,
        })
    }
}

#[cfg(windows)]
mod system {
    use super::Usage;
    use std::ffi::c_void;

    type Handle = *mut c_void;
    /// `TLS_OUT_OF_INDEXES` and `FLS_OUT_OF_INDEXES`
    const OUT_OF_INDEXES: u32 = u32::MAX;

    /// `HEAP_SUMMARY` in `<heapapi.h>`
    #[repr(C)]
    #[derive(Default)]
    struct Summary {
        cb: u32,
        allocated: usize,
        committed: usize,
        reserved: usize,
        max_reserve: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessHeaps(count: u32, heaps: *mut Handle) -> u32;
        fn HeapSummary(heap: Handle, flags: u32, summary: *mut Summary) -> i32;
        fn GetCurrentProcess() -> Handle;
        fn GetProcessHandleCount(process: Handle, count: *mut u32) -> i32;
        fn K32EnumProcessModules(
            process: Handle,
            modules: *mut Handle,
            size: u32,
            needed: *mut u32,
        ) -> i32;
        fn TlsAlloc() -> u32;
        fn TlsFree(index: u32) -> i32;
        fn FlsAlloc(callback: Option<unsafe extern "system" fn(*mut c_void)>) -> u32;
        fn FlsFree(index: u32) -> i32;
    }

    /// Bytes allocated in all of the process's heaps
    fn heap_bytes() -> Option<i64> {
        let mut heaps: [Handle; 256] = [std::ptr::null_mut(); 256];
        // SAFETY: `heaps` is valid for 256 writes
        let count = unsafe { GetProcessHeaps(256, heaps.as_mut_ptr()) };
        let mut total = 0;
        for &heap in heaps.get(..usize::try_from(count).ok()?)? {
            let mut summary = Summary {
                cb: u32::try_from(size_of::<Summary>()).ok()?,
                ..Summary::default()
            };
            // SAFETY: `heap` is one of the process's heaps, and `summary` has the layout of `HEAP_SUMMARY`
            if unsafe { HeapSummary(heap, 0, &mut summary) } == 0 {
                return None;
            }
            total += summary.allocated;
        }
        i64::try_from(total).ok()
    }

    fn handles() -> Option<i64> {
        let mut count = 0;
        // SAFETY: `count` is valid for writes
        let ok = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
        (ok != 0).then_some(i64::from(count))
    }

    fn modules() -> Option<i64> {
        let mut modules: Vec<Handle> = vec![std::ptr::null_mut(); 4096];
        let size = u32::try_from(size_of_val(modules.as_slice())).ok()?;
        let mut needed = 0;
        // SAFETY: `modules` is valid for `size` bytes of writes, and `needed` for one
        let ok = unsafe {
            K32EnumProcessModules(GetCurrentProcess(), modules.as_mut_ptr(), size, &mut needed)
        };
        (ok != 0).then(|| i64::from(needed) / size_of::<Handle>() as i64)
    }

    /// Slots in use, counted from `-limit`: only the growth means anything
    ///
    /// As with TLS keys elsewhere, this takes slots until there are none left.
    fn slots(take: impl Fn() -> u32, give_back: impl Fn(u32)) -> i64 {
        // More than any limit: 1088 TLS slots, 4080 FLS slots
        let mut taken = Vec::with_capacity(8192);
        while taken.len() < taken.capacity() {
            let index = take();
            if index == OUT_OF_INDEXES {
                break;
            }
            taken.push(index);
        }
        for &index in &taken {
            give_back(index);
        }
        -(taken.len() as i64)
    }

    pub fn usage() -> Option<Usage> {
        // SAFETY (all four calls): each slot taken is given back once, and used by nothing else
        let tls = slots(
            || unsafe { TlsAlloc() },
            |index| {
                unsafe { TlsFree(index) };
            },
        );
        // Rust's standard library keeps its thread-exit callback in an FLS slot, from Rust 1.98
        let fls = slots(
            || unsafe { FlsAlloc(None) },
            |index| {
                unsafe { FlsFree(index) };
            },
        );
        Some(Usage {
            heap_bytes: heap_bytes()?,
            descriptors: handles()?,
            tls_keys: tls + fls,
            libraries: modules()?,
        })
    }
}

#[cfg(not(any(
    windows,
    target_os = "macos",
    all(target_os = "linux", target_env = "gnu")
)))]
mod system {
    pub fn usage() -> Option<super::Usage> {
        None
    }
}

#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
fn entries(dir: &str) -> Option<i64> {
    i64::try_from(std::fs::read_dir(dir).ok()?.count()).ok()
}

/// TLS keys in use, counted from `-limit`: only the growth means anything
///
/// There is no way to ask, so this creates keys until there are none left.
#[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
fn tls_keys() -> i64 {
    /// `pthread_key_t` in `<pthread.h>`
    #[cfg(target_os = "macos")]
    type Key = std::ffi::c_ulong;
    #[cfg(not(target_os = "macos"))]
    type Key = std::ffi::c_uint;

    unsafe extern "C" {
        fn pthread_key_create(
            key: *mut Key,
            destructor: Option<unsafe extern "C" fn(*mut std::ffi::c_void)>,
        ) -> std::ffi::c_int;
        fn pthread_key_delete(key: Key) -> std::ffi::c_int;
    }

    // More than any limit: 1024 with glibc, 512 on macOS
    let mut keys: [Key; 4096] = [0; 4096];
    let mut free = 0;
    for key in &mut keys {
        // SAFETY: `key` is valid for writes, and a key needs no destructor
        if unsafe { pthread_key_create(key, None) } != 0 {
            break;
        }
        free += 1;
    }
    for &key in &keys[..free] {
        // SAFETY: created above, and used by nothing else
        unsafe { pthread_key_delete(key) };
    }
    -(free as i64)
}

/// What leaked in a scenario
#[derive(Default)]
struct Leaks {
    heap: bool,
    descriptors: bool,
    tls_keys: bool,
    libraries: bool,
}

impl Leaks {
    fn any(&self) -> bool {
        self.heap || self.descriptors || self.tls_keys || self.libraries
    }
}

/// Print how much something grew in each round, and return whether it leaked:
/// whether it grew by more than `allowed` every time
fn judge(what: &str, growth: &[i64], allowed: i64) -> bool {
    let leaked = growth.iter().all(|&g| g > allowed);
    let columns: String = growth.iter().map(|g| format!("{g:>+10}")).collect();
    let verdict = if leaked { "GROWS" } else { "ok" };
    println!("  {what:<12}{columns}   {verdict} (allowed: {allowed})");
    leaked
}

/// Do `times` units of work per round, each of which may leave `allowance` behind
fn check(
    name: &str,
    times: i64,
    allowance: Usage,
    mut work: impl FnMut() -> Outcome,
) -> Outcome<Leaks> {
    let mut usages = Vec::with_capacity(ROUNDS + 1);
    for _ in 0..=ROUNDS {
        for _ in 0..times {
            work()?;
        }
        // The threads of closed plugins may still be ending
        std::thread::sleep(Duration::from_millis(200));
        usages.push(system::usage().ok_or("this platform's memory use cannot be measured")?);
    }
    let growth = |of: fn(&Usage) -> i64| -> Vec<i64> {
        usages.windows(2).map(|w| of(&w[1]) - of(&w[0])).collect()
    };

    println!("\n{name}: growth per round of {times}");
    Ok(Leaks {
        heap: judge(
            "heap bytes",
            &growth(|u| u.heap_bytes),
            times * allowance.heap_bytes + HEAP_NOISE,
        ),
        descriptors: judge(
            DESCRIPTORS,
            &growth(|u| u.descriptors),
            times * allowance.descriptors,
        ),
        tls_keys: judge(
            "TLS keys",
            &growth(|u| u.tls_keys),
            times * allowance.tls_keys,
        ),
        libraries: judge(
            "libraries",
            &growth(|u| u.libraries),
            times * allowance.libraries,
        ),
    })
}

fn default_library() -> PathBuf {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let name = format!("{DLL_PREFIX}hello_plugin{DLL_SUFFIX}");
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/release")
        .join(name)
}

fn config() -> PluginConfig {
    let mut config = PluginConfig::default();
    config.worker_threads = Some(2);
    config
}

/// hello-plugin's `SmallRequestRaw`, with the key "k"
fn small_request() -> Vec<u8> {
    let mut request = vec![0u8; 76];
    request[0] = 1;
    request[4] = b'k';
    request[68..72].copy_from_slice(&1u32.to_ne_bytes());
    request
}

fn use_plugin(plugin: &NativePlugin) -> Outcome {
    plugin.call("echo", r#"{"message": "hello"}"#)?;
    plugin.call_raw(MSG_BENCH_SMALL, &small_request())?;
    Ok(())
}

fn must_fail<T, E>(result: Result<T, E>) -> Outcome {
    match result {
        Ok(_) => Err("a call that should fail succeeded".into()),
        Err(_) => Ok(()),
    }
}

/// Leak on purpose, and fail if that goes unnoticed
fn check_the_check() -> Outcome {
    let leaks = check("Leaking on purpose", 5, Usage::default(), || {
        std::mem::forget(std::hint::black_box(vec![1u8; 400]));
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        std::mem::forget(std::fs::File::open(null)?);
        Ok(())
    })?;
    if leaks.heap && leaks.descriptors {
        println!("  as it should");
        Ok(())
    } else {
        Err("the check did not notice a deliberate leak".into())
    }
}

/// Run every scenario, and return the names of those that leaked
fn run(library: &Path) -> Outcome<Vec<&'static str>> {
    #[cfg(target_os = "macos")]
    system::prepare()?;
    check_the_check()?;

    let mut leaking = Vec::new();
    let mut scenario =
        |name: &'static str, times: i64, allowance: Usage, work: &mut dyn FnMut() -> Outcome| {
            if check(name, times, allowance, work)?.any() {
                leaking.push(name);
            }
            Outcome::Ok(())
        };
    let nothing = Usage::default();

    // Keep the library loaded on Windows, as on the other systems: see the top of this file
    #[cfg(windows)]
    let _keep_loaded = {
        // SAFETY: loading hello-plugin runs no code with preconditions
        unsafe { libloading::Library::new(library) }?
    };

    let plugin = NativePluginLoader::load_with_config(library, &config(), None)?;
    scenario("Calls", 5000, nothing, &mut || use_plugin(&plugin))?;
    scenario("Failing calls", 5000, nothing, &mut || {
        must_fail(plugin.call("no.such.type", "{}"))?;
        must_fail(plugin.call("echo", "not json"))?;
        must_fail(plugin.call_raw(u32::MAX, &small_request()))?;
        must_fail(plugin.call_raw(MSG_BENCH_SMALL, &[0; 8]))
    })?;
    scenario("Calls from new threads", 200, nothing, &mut || {
        std::thread::scope(|scope| {
            let call = || use_plugin(&plugin).map_err(|e| e.to_string());
            let threads: Vec<_> = (0..4).map(|_| scope.spawn(call)).collect();
            for thread in threads {
                thread.join().map_err(|_| "a calling thread panicked")??;
            }
            Ok(())
        })
    })?;
    drop(plugin);

    scenario("Loading and closing", 40, nothing, &mut || {
        let plugin = NativePluginLoader::load_with_config(library, &config(), None)?;
        use_plugin(&plugin)?;
        Ok(plugin.shutdown()?)
    })?;
    let open = NativePluginLoader::load_with_config(library, &config(), None)?;
    scenario("Loading while another is open", 40, nothing, &mut || {
        let plugin = NativePluginLoader::load_with_config(library, &config(), None)?;
        use_plugin(&plugin)?;
        Ok(plugin.shutdown()?)
    })?;
    drop(open);
    scenario("Loading with a log callback", 40, nothing, &mut || {
        let callback: LogCallbackFn = Arc::new(|_, _, _| {});
        let plugin = NativePluginLoader::load_with_config(library, &config(), Some(callback))?;
        plugin.call("test.log_later", r#"{"duration_ms": 0}"#)?;
        Ok(plugin.shutdown()?)
    })?;
    scenario("Closing after a panic", 40, nothing, &mut || {
        let plugin = NativePluginLoader::load_with_config(library, &config(), None)?;
        must_fail(plugin.call("test.panic", "{}"))?;
        Ok(plugin.shutdown()?)
    })?;

    // Last, because of what it is known to leave behind
    let dir = tempfile::tempdir()?;
    let bundle = dir.path().join("hello.rbp");
    let platform = Platform::current().ok_or("bundles do not support this platform")?;
    BundleBuilder::new(Manifest::new("hello-plugin", "1.0.0"))
        .add_library(platform, library)?
        .write(&bundle)?;
    let known = Usage {
        heap_bytes: 100_000,
        descriptors: 2,
        tls_keys: 1,
        libraries: 1,
    };
    scenario("Loading a bundle", 5, known, &mut || {
        let plugin = NativePluginLoader::load_bundle(&bundle, SignatureCheck::Skip)?;
        use_plugin(&plugin)?;
        Ok(plugin.shutdown()?)
    })?;

    Ok(leaking)
}

fn main() -> ExitCode {
    let library = std::env::var_os("HELLO_PLUGIN").map_or_else(default_library, PathBuf::from);
    match run(&library) {
        Ok(leaking) if leaking.is_empty() => {
            println!("\nNo leaks found");
            ExitCode::SUCCESS
        }
        Ok(leaking) => {
            println!("\nLeaks found in: {}", leaking.join(", "));
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!(
                "\nCould not check for leaks with {}: {e}",
                library.display()
            );
            ExitCode::from(2)
        }
    }
}
