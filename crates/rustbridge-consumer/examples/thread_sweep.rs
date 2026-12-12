//! Measure how call throughput scales with the number of calling threads.
//!
//! Every thread calls the same hello-plugin instance as fast as it can, as
//! `ConcurrentBenchmark` does in the Java benchmarks, but without a JVM in the
//! way. Each thread count is measured five times; the median is printed with
//! the lowest and highest result.
//!
//! ```bash
//! cargo build --release -p hello-plugin
//! cargo run --release -p rustbridge-consumer --example thread_sweep -- binary
//! cargo run --release -p rustbridge-consumer --example thread_sweep -- json 1 2 4 8 16
//! ```
//!
//! The first argument is `binary` or `json`; the rest are thread counts (by
//! default 1, 2, 4, ... up to the number of CPUs). Set `HELLO_PLUGIN` to use a
//! library other than `target/release`'s. On Linux, pin it to some cores with
//! `taskset -c`, and see where calls contend with `perf c2c record`.

use rustbridge_consumer::{NativePlugin, NativePluginLoader, PluginConfig};
use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MSG_BENCH_SMALL: u32 = 1;
const JSON_REQUEST: &str = r#"{"message": "concurrent test"}"#;
const RUNS: usize = 5;
const WARMUP: Duration = Duration::from_millis(500);
const MEASURE: Duration = Duration::from_secs(2);

/// hello-plugin's `SmallRequestRaw`: version u8, 3 reserved bytes, key [u8; 64],
/// key_len u32, flags u32 (76 bytes)
fn small_request() -> Result<Vec<u8>, Box<dyn Error>> {
    let key = b"bench_key";
    let mut request = vec![0u8; 76];
    request[0] = 1;
    request[4..4 + key.len()].copy_from_slice(key);
    request[68..72].copy_from_slice(&u32::try_from(key.len())?.to_ne_bytes());
    request[72..76].copy_from_slice(&1u32.to_ne_bytes());
    Ok(request)
}

fn default_library() -> PathBuf {
    let name = if cfg!(windows) {
        "hello_plugin.dll"
    } else if cfg!(target_os = "macos") {
        "libhello_plugin.dylib"
    } else {
        "libhello_plugin.so"
    };
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/release")
        .join(name)
}

fn default_thread_counts() -> Vec<usize> {
    let cpus = std::thread::available_parallelism().map_or(8, |n| n.get());
    let mut counts: Vec<usize> = std::iter::successors(Some(1), |n| Some(n * 2))
        .take_while(|&n| n < cpus)
        .collect();
    counts.push(cpus);
    counts
}

/// Calls per second from `threads` threads calling `call` together
fn measure(threads: usize, call: &(dyn Fn() -> bool + Sync)) -> Result<f64, Box<dyn Error>> {
    let stop = AtomicBool::new(false);
    let measuring = AtomicBool::new(false);
    let failed = AtomicBool::new(false);
    let barrier = Barrier::new(threads + 1);
    let (calls, elapsed) = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    barrier.wait();
                    let mut calls = 0u64;
                    let mut counting = false;
                    while !stop.load(Ordering::Relaxed) {
                        if !call() {
                            failed.store(true, Ordering::Relaxed);
                            break;
                        }
                        // Count only the calls made while measuring
                        if !counting && measuring.load(Ordering::Relaxed) {
                            counting = true;
                            calls = 0;
                        }
                        calls += 1;
                    }
                    calls
                })
            })
            .collect();
        barrier.wait();
        std::thread::sleep(WARMUP);
        measuring.store(true, Ordering::Relaxed);
        let start = Instant::now();
        std::thread::sleep(MEASURE);
        stop.store(true, Ordering::Relaxed);
        let elapsed = start.elapsed();
        let calls: u64 = workers.into_iter().map(|w| w.join().unwrap_or(0)).sum();
        (calls, elapsed)
    });
    if failed.load(Ordering::Relaxed) {
        return Err("a call failed".into());
    }
    Ok(calls as f64 / elapsed.as_secs_f64())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map_or("binary", String::as_str);
    let thread_counts = if args.len() > 1 {
        args[1..]
            .iter()
            .map(|s| s.parse())
            .collect::<Result<Vec<usize>, _>>()?
    } else {
        default_thread_counts()
    };
    let library = std::env::var_os("HELLO_PLUGIN").map_or_else(default_library, PathBuf::from);
    let library = library.canonicalize().unwrap_or(library);

    let config = PluginConfig::default().with_worker_threads(8);
    let plugin = NativePluginLoader::load_with_config(&library, &config, None).map_err(|e| {
        format!(
            "Cannot load {}: {e}\nBuild it with: cargo build --release -p hello-plugin",
            library.display()
        )
    })?;
    let request = small_request()?;
    let call = |plugin: &NativePlugin| match mode {
        "binary" => plugin
            .call_raw(MSG_BENCH_SMALL, &request)
            .map(|r| r.len())
            .is_ok(),
        "json" => plugin.call("echo", JSON_REQUEST).map(|r| r.len()).is_ok(),
        _ => false,
    };
    if !call(&plugin) {
        return Err(format!("{mode} calls fail: use binary or json, and check the library").into());
    }

    println!("{mode} calls to {}", library.display());
    println!("threads\tmedian ops/s\tmin\tmax");
    for threads in thread_counts {
        let mut rates = (0..RUNS)
            .map(|_| measure(threads, &|| call(&plugin)))
            .collect::<Result<Vec<f64>, _>>()?;
        rates.sort_by(f64::total_cmp);
        println!(
            "{threads}\t{:.2}M\t{:.2}M\t{:.2}M",
            rates[RUNS / 2] / 1e6,
            rates[0] / 1e6,
            rates[RUNS - 1] / 1e6
        );
    }
    plugin.shutdown()?;
    Ok(())
}
