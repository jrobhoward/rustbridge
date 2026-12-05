#![allow(non_snake_case)]
#![allow(
    clippy::unwrap_used,
    reason = "a damaged probe list should fail the test"
)]

/// Every probe in this test binary, as `provider:name(arguments)`
fn probes() -> Vec<String> {
    let mut probes: Vec<String> = anyprobe::list()
        .map(|probe| {
            let probe = probe.unwrap();
            let args: Vec<_> = probe.args.iter().map(|arg| arg.name).collect();
            format!("{}:{}({})", probe.provider, probe.name, args.join(", "))
        })
        .collect();
    probes.sort();
    probes.dedup();
    probes
}

#[test]
fn probes___names_and_arguments___are_unchanged() {
    let expected = [
        "rustbridge:call__done(error_code, response)",
        "rustbridge:call__start(type_tag, request)",
        "rustbridge:call_raw__start(message_id, request)",
    ];

    let probes = probes();

    assert_eq!(probes, expected);
}
