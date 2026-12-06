#![allow(non_snake_case)]

use super::*;
use std::time::Duration;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// Run `f` on a new thread, failing the test if it does not finish in time
fn within<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(f()));
    rx.recv_timeout(Duration::from_secs(10))
        .expect("future did not complete")
}

#[test]
fn run___ready_future___returns_its_output() {
    let rt = runtime();

    let output = run(rt.handle(), async { 42 });

    assert_eq!(output, 42);
}

#[test]
fn run___timer___completes() {
    let rt = runtime();
    let handle = rt.handle().clone();

    let output = within(move || {
        run(&handle, async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            "slept"
        })
    });

    assert_eq!(output, "slept");
}

#[test]
fn run___spawned_task___can_be_awaited() {
    let rt = runtime();
    let handle = rt.handle().clone();

    let output = within(move || run(&handle, async { tokio::spawn(async { 7 }).await.unwrap() }));

    assert_eq!(output, 7);
}

#[test]
fn run___woken_from_another_thread___completes() {
    let rt = runtime();
    let handle = rt.handle().clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        tx.send(5).unwrap();
    });

    let output = within(move || run(&handle, async { rx.await.unwrap() }));

    assert_eq!(output, 5);
}

#[test]
fn run___nested_run_takes_outer_wake___outer_still_completes() {
    let rt = runtime();
    let handle = rt.handle().clone();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    // The sender waits for the first poll, so the test does not depend on timing
    let (polled_tx, polled_rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        polled_rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(10));
        tx.send(9).unwrap();
    });

    let output = within(move || {
        let inner = handle.clone();
        let mut first = true;
        run(
            &handle,
            std::future::poll_fn(move |cx| {
                if first {
                    first = false;
                    assert!(std::pin::Pin::new(&mut rx).poll(cx).is_pending());
                    polled_tx.send(()).unwrap();
                    // The sender fires during this nested run, waking this thread
                    run(&inner, tokio::time::sleep(Duration::from_millis(50)));
                    return Poll::Pending;
                }
                std::pin::Pin::new(&mut rx).poll(cx).map(Result::unwrap)
            }),
        )
    });

    assert_eq!(output, 9);
}

#[test]
fn run___future_panics___next_run_is_not_nested() {
    let rt = runtime();

    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(rt.handle(), async { panic!("future panic") })
    }))
    .is_err();
    let depth = CALLER.with(|caller| caller.depth.get());

    assert!(panicked);
    assert_eq!(depth, 0);
}
