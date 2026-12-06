# NDI input support

`ndi_receiver` is the native bridge that receives an NDI source and serves it as a
local MJPEG stream (`http://127.0.0.1:<ephemeral>/videofeed`). The Electron app
consumes that URL through the existing browser/MJPEG scene-source pipeline.

## Runtime requirement

The receiver loads the NDI runtime dynamically (`libndi.so.6`). Install the NDI
runtime (NDI Tools 6.x or the NDI SDK runtime) on the machine. A per-user
runtime install needs no root: the loader checks `~/.local/lib/ndi` and
`~/.local/opt/ndi-sdk/lib`, then the system loader path. For any other folder,
launch the app with:

```bash
NDI_RUNTIME_DIR=/path/to/ndi/lib ./LivePsalms
```

The NDI runtime itself is **not** bundled with Live Psalms.

## Headers

`include/` contains the NDI SDK 6.4 headers (each header carries its MIT licence
notice). They are used only to compile the receiver; the SDK/runtime libraries
are not redistributed. See the NDI SDK documentation for the distribution terms.

## Build

```bash
make -C native ndi_receiver
```

The binary is included in the packaged app by the existing `native/**/*` rule.
NDI input is currently enabled on Linux (the receiver uses POSIX sockets and
threads). Other platforms report the feature as unavailable.
