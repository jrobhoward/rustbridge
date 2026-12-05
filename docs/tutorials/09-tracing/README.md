# Chapter 9: Tracing

In this chapter, you'll find out why some calls to a plugin are slow, while the application is running. You won't change or restart the application.

You'll use [bpftrace](https://bpftrace.org/) on Linux or `dtrace` on macOS, so you need root access. You also need Python 3.11 or later.

## Build a Plugin with Probes

A probe is a point in a program that a tracer can attach to. rustbridge has probes where calls enter and leave a plugin. They are off by default, and a plugin turns them on with the `probes` feature.

Create a plugin:

```bash
cd $RUSTBRIDGE_WORKSPACE

rustbridge new lookup-plugin --python

cd lookup-plugin
```

In `Cargo.toml`, turn on the feature:

```toml
rustbridge = { version = "3.0", features = ["probes"] }
```

In `src/lib.rs`, make some requests slow. Add the `if` block to the `"echo"` handler:

```rust
"echo" => {
    let req: EchoRequest = serde_json::from_slice(payload)?;
    // Pretend that some requests have more work to do
    if req.message.starts_with("report") {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
```

Build the plugin and its bundle:

```bash
cargo build --release
rustbridge pack --no-sign
```

## Run an Application

Replace `consumers/python/main.py` with an application that keeps calling the plugin:

```python
import json
import os
import random
import time

from rustbridge.core import BundleLoader

loader = BundleLoader(verify_signatures=False)
with loader.load("lookup-plugin-0.1.0.rbp") as plugin:
    print(f"Running as process {os.getpid()}", flush=True)
    while True:
        message = random.choice(["hello", "status", "login", "report for May"])
        plugin.call("echo", json.dumps({"message": message}))
        time.sleep(0.01)
```

Run it, and note the process number it prints:

```bash
cd consumers/python
cp ../../target/bundle/lookup-plugin-0.1.0.rbp .
python3 -m venv .venv
source .venv/bin/activate
pip install -r requirements.txt
python main.py
```

## Find the Slow Calls

You'll attach a script that prints each call that takes 100 ms or longer, with its request.

### Linux

In another terminal, save this as `slow.bt`:

```
usdt:*:rustbridge:call__start
{
    @start[tid] = nsecs;
    @request[tid] = buf(arg2, arg3);
}

usdt:*:rustbridge:call__done
/@start[tid]/
{
    $ms = (nsecs - @start[tid]) / 1000000;
    if ($ms >= 100) {
        printf("%d ms  error=%d  %r\n", $ms, arg0, @request[tid]);
    }
    delete(@start[tid]);
    delete(@request[tid]);
}

END { clear(@start); clear(@request); }
```

Attach it to the application, with the process number from before:

```bash
sudo bpftrace -p <process number> slow.bt
```

```
Attaching 6 probes...
200 ms  error=0  {"message": "report for May"}
200 ms  error=0  {"message": "report for May"}
200 ms  error=0  {"message": "report for May"}
```

### macOS

In another terminal, save this as `slow.d`:

```
#pragma D option quiet

rustbridge$target:::call-start
{
    self->start = timestamp;
    self->request = arg2;
    self->length = arg3;
}

rustbridge$target:::call-done
/self->start && timestamp - self->start >= 100000000/
{
    printf("%d ms  error=%d  %s\n", (timestamp - self->start) / 1000000, arg0,
        copyinstr(self->request, self->length));
}

rustbridge$target:::call-done
{
    self->start = 0;
}
```

Attach it to the application, with the process number from before:

```bash
sudo dtrace -p <process number> -s slow.d
```

```
dtrace: system integrity protection is on, some features will not be available
205 ms  error=0  {"message": "report for May"}
205 ms  error=0  {"message": "report for May"}
205 ms  error=0  {"message": "report for May"}
```

You can ignore the message about system integrity protection.

### The Result

Only the `report` requests are slow. Press Ctrl-C to stop tracing. The application keeps running.

## The Probes

The provider is `rustbridge`. Text and data take two arguments: a pointer and a length. `dtrace` shows `__` in a probe name as `-`, so `call__start` is `call-start`.

| Probe | When | Arguments |
|-------|------|-----------|
| `call__start` | A JSON call reaches the plugin | `arg0`, `arg1`: message type. `arg2`, `arg3`: request |
| `call_raw__start` | A binary call reaches the plugin | `arg0`: message ID. `arg1`, `arg2`: request |
| `call__done` | Either kind of call returns | `arg0`: error code, 0 on success. `arg1`, `arg2`: response |

A call starts and finishes on the same thread, so `tid` matches the two.

## Good to Know

- **Requests and responses can contain sensitive data.** Anyone who can trace the process can read them. Be careful where you save the output.
- With no tracer attached, the probes have no measurable cost. While you trace, each probe takes about a microsecond.
- `bpftrace` shows the first 64 bytes of a request or response. Set `BPFTRACE_MAX_STRLEN` to see more.
- If the process has loaded several plugins with probes, use `bpftrace` 0.25 or later. Version 0.20 shows only one of them, and shows its calls twice.
- On macOS, `dtrace` cannot trace a program signed with the hardened runtime, or one that comes with macOS, such as `/usr/bin/python3`. Python from Homebrew works.
- On macOS, read a request or response with `copyinstr` in the clause that prints it, as `slow.d` does. `dtrace` can damage text that it keeps in a variable.
- The probes also work with ETW on Windows, but this tutorial has not been tried there. See [anyprobe](https://github.com/jrobhoward/anyprobe), which provides the probes.
