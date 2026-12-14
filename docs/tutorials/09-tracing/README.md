# Chapter 9: Tracing

In this chapter, you'll find out why some calls to a plugin are slow, while the application is running. You won't change or restart the application.

You'll use [bpftrace](https://bpftrace.org/) on Linux, `dtrace` on macOS or ETW on Windows, so you need root access. On Windows, use an elevated PowerShell window, or an account in the Performance Log Users group. You also need Python 3.11 or later. On Debian and Ubuntu, `python3 -m venv` also needs the `python3-venv` package.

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
rustbridge = { version = "3.1", features = ["probes"] }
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
source .venv/bin/activate   # Linux/macOS
# source .venv/Scripts/activate  # Windows, Git Bash
# .venv\Scripts\activate    # Windows, PowerShell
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

That's the output of `bpftrace` 0.20. Version 0.25 prints `Attached 3 probes` instead, after a few warnings about the
script that don't affect the result.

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

### Windows

ETW writes events to a file rather than to a script, so on Windows you record for a few seconds and then read the recording. `logman` and `tracerpt`, which come with Windows, do the two steps.

In another PowerShell window, save this as `slow.ps1`:

```powershell
param([Parameter(Mandatory)][int]$ProcessId, [int]$Seconds = 5)

# Record the provider named rustbridge, by its GUID
logman create trace rustbridge-slow -p "{d37e4478-f831-583a-f54a-7c8f2efab035}" 0xffffffffffffffff 0xff -o slow.etl -ets | Out-Null
try {
    Start-Sleep -Seconds $Seconds
} finally {
    # Stop recording even if the script is interrupted with Ctrl-C
    logman stop rustbridge-slow -ets | Out-Null
}
tracerpt slow.etl -o slow.xml -of XML -y | Out-Null

$start = @{}
$request = @{}
foreach ($event in ([xml](Get-Content slow.xml -Raw)).Events.Event) {
    if ($event.System.Execution.ProcessID -ne $ProcessId) { continue }
    $thread = $event.System.Execution.ThreadID
    # tracerpt shows nanoseconds, and .NET reads at most 7 digits of a fraction
    $time = [DateTimeOffset]::Parse(($event.System.TimeCreated.SystemTime -replace '(\.\d{7})\d+', '$1'))
    $data = @{}
    foreach ($field in $event.EventData.Data) { $data[$field.Name] = "$($field.'#text')".Trim() }

    switch ($event.RenderingInfo.Task) {
        "call__start" {
            $start[$thread] = $time
            $request[$thread] = $data["request"]
        }
        "call__done" {
            if ($start.ContainsKey($thread)) {
                $ms = [int]($time - $start[$thread]).TotalMilliseconds
                if ($ms -ge 100) {
                    # tracerpt shows data as hex, such as 0x7B22
                    $bytes = [byte[]] -split ($request[$thread] -replace '^0x', '' -replace '..', '0x$& ')
                    "{0} ms  error={1}  {2}" -f $ms, $data["error_code"], [Text.Encoding]::UTF8.GetString($bytes)
                }
                $start.Remove($thread)
            }
        }
    }
}
```

Run it, with the process number from before:

```powershell
powershell -ExecutionPolicy Bypass -File slow.ps1 -ProcessId <process number>
```

```
200 ms  error=0  {"message": "report for May"}
200 ms  error=0  {"message": "report for May"}
200 ms  error=0  {"message": "report for May"}
```

`-ExecutionPolicy Bypass` lets PowerShell run a script you saved yourself, which it refuses by default.

If an earlier recording is still going, for example because a run was closed before it stopped, `logman create` fails
with "Data Collector Set already exists", which the script hides, and the report covers the old recording instead. Stop it
with `logman stop rustbridge-slow -ets` and run the script again.

### The Result

Only the `report` requests are slow. Press Ctrl-C to stop tracing (the Windows script stops by itself). The application keeps running.

## The Probes

The provider is `rustbridge`. Text and data take two arguments: a pointer and a length. `dtrace` shows `__` in a probe name as `-`, so `call__start` is `call-start`.

| Probe | When | Arguments |
|-------|------|-----------|
| `call__start` | A JSON call reaches the plugin | `arg0`, `arg1`: message type. `arg2`, `arg3`: request |
| `call_raw__start` | A binary call reaches the plugin | `arg0`: message ID. `arg1`, `arg2`: request |
| `call__done` | Either kind of call returns | `arg0`: error code, 0 on success. `arg1`, `arg2`: response |

A call starts and finishes on the same thread, so `tid` matches the two.

On Windows, the provider is an ETW provider named `rustbridge`, with the GUID `{d37e4478-f831-583a-f54a-7c8f2efab035}` that ETW derives from that name. Each probe is an event of the same name, and each argument is one field named after it: `type_tag`, `request`, `message_id`, `error_code` and `response`. Text and data take one field each, not two, although `tracerpt` shows a `.Length` field, such as `request.Length`, before each data field.

## Good to Know

- **Requests and responses can contain sensitive data.** Anyone who can trace the process can read them. Be careful where you save the output.
- With no tracer attached, the probes have no measurable cost. While you trace, each probe takes about a microsecond.
- `bpftrace` 0.20 (the version in Ubuntu 24.04) shows only the first 64 bytes of a request or response, and `slow.bt`
  can't show more: setting `BPFTRACE_MAX_STRLEN` higher, even to 96, makes it fail with "BPF stack limit is exceeded".
  Version 0.25 showed a 122-byte request in full.
- On Ubuntu 26.04 for ARM64 (`bpftrace` 0.25.0), `bpftrace` aborts with an assertion in `location.cpp` when it reports
  warnings about a script file. Give it the script inline instead: `sudo bpftrace -p <process number> -e "$(cat slow.bt)"`.
- If the process has loaded several plugins with probes, use `bpftrace` 0.25 or later. Version 0.20 shows only one of them, and shows its calls twice.
- On macOS, `dtrace` cannot trace a program signed with the hardened runtime, or one that comes with macOS, such as `/usr/bin/python3`. Python from Homebrew works.
- On macOS, read a request or response with `copyinstr` in the clause that prints it, as `slow.d` does. `dtrace` can damage text that it keeps in a variable.
- On Windows, ETW leaves out an event larger than 64 KB, so a call with a larger request or response is missing from the recording.
- On Windows, PerfView and Windows Performance Analyzer can also record and show the probes. PerfView takes the provider as `*rustbridge`.
- [anyprobe](https://github.com/jrobhoward/anyprobe) provides the probes. Its documentation covers other tracers.
