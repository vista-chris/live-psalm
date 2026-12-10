# NDI input support

`ndi_receiver` is the native bridge that receives an NDI source and serves it as a
local MJPEG stream (`http://127.0.0.1:<ephemeral>/videofeed`). The Electron app
consumes that URL through the existing browser/MJPEG scene-source pipeline.

## Runtime requirement

The receiver loads the NDI runtime dynamically, so the SDK is never redistributed
with the app. Install the NDI runtime (NDI Tools 6.x or the NDI SDK runtime) on
the machine that runs Live Psalms:

| Platform | Runtime file | Default install locations probed |
| --- | --- | --- |
| Linux | `libndi.so.6` | `NDI_RUNTIME_DIR`, `~/.local/lib/ndi`, `~/.local/opt/ndi-sdk/lib`, `~/NDI SDK for Linux/lib/x86_64-linux-gnu`, then the loader path |
| Windows | `Processing.NDI.Lib.x64.dll` | `NDI_RUNTIME_DIR`, `%ProgramFiles%\NDI\NDI 6 SDK\Bin\x64`, `%ProgramFiles%\NDI\NDI 6 Tools\Runtime`, the NDI 5/6 variants, `%ProgramFiles(x86)%\NDI\NDI 5 Tools\Runtime`, then `PATH` |

NDI 6 or newer is required (the receiver binds `NDIlib_v6_load`). For any other
folder, point the app at it:

```bash
# Linux
NDI_RUNTIME_DIR=/path/to/ndi/lib ./LivePsalms
```

```powershell
# Windows
$env:NDI_RUNTIME_DIR = 'C:\path\to\ndi\bin'; .\LivePsalms.exe
```

The NDI runtime itself is **not** bundled with Live Psalms. Without it the
receiver reports `NDI runtime not found` rather than crashing, and the app keeps
running.

## Headers

`include/` contains the NDI SDK 6.4 headers (each header carries its MIT licence
notice). They are used only to compile the receiver; the SDK/runtime libraries
are not redistributed. See the NDI SDK documentation for the distribution terms.

## Build

**Linux** (libjpeg is the only link-time dependency):

```bash
make -C native ndi_receiver
```

**Windows** (MinGW-w64 with POSIX threads; no third-party runtime DLLs):

```powershell
npm run build:native:win
# or directly:
powershell -NoProfile -ExecutionPolicy Bypass -File native/build-win.ps1
```

Install a toolchain first if gcc is missing:

```powershell
winget install --id BrechtSanders.WinLibs.POSIX.UCRT --exact   # portable, no admin
```

Both binaries are included in the packaged app by the existing `native/**/*`
rule, with `native/**` unpacked from the asar so they can be executed.

### How the two builds differ

The receiver's logic is shared; `platform.h` is the only file that knows the OS.

| Concern | Linux | Windows |
| --- | --- | --- |
| Dynamic loading | `dlopen`/`dlsym` | `LoadLibrary`/`GetProcAddress` |
| Sockets | POSIX sockets | Winsock (`ws2_32`) |
| Threads | pthreads | winpthreads (same POSIX API) |
| JPEG encoding | libjpeg | Windows Imaging Component (OS codec) |
| Monotonic clock | `clock_gettime` | `QueryPerformanceCounter` |

## Verify a build

The receiver can self-test everything except the NDI runtime itself — JPEG
encoding, the loopback MJPEG server and the per-client fan-out — so a build is
verifiable on a machine with no NDI hardware and no NDI runtime installed:

```bash
./native/ndi_receiver --selftest 5 1280 720
```

It prints `{"ok":true,"event":"ready","url":"http://127.0.0.1:<port>/videofeed"}`
and serves synthetic colour bars for the requested number of seconds. Open the
URL in a browser (or `ffplay`) to confirm the stream, then check the closing
`{"event":"done",...}` line and a zero exit code.

## Platform support

NDI input is built for **Linux and Windows**. macOS is not built.

NDI audio is not routed yet: the bridge carries video only.
