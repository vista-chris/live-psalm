# libjpeg-turbo headers

`jpeglib.h`, `jmorecfg.h`, `jerror.h` and `jconfig.h` are from
**libjpeg-turbo 2.1.5** (Ubuntu's `libjpeg-turbo8-dev` package). They are used to
compile the NDI receiver's JPEG encoder against the system `libjpeg.so.8`.

The files carry the IJG/libjpeg-turbo licence notices. `jconfig.h` is the
x86_64 Linux configuration generated for that package; the NDI receiver is a
Linux x86_64 component.

The runtime library is **not** bundled: the `.deb` declares `libjpeg8`, and the
receiver links against the system `libjpeg.so.8`.
