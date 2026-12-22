CC ?= gcc
# -O2 is the practical default for a real-time relay; -O3 buys little here and
# costs compile time.  Warnings stay on: this code runs on stage.
CFLAGS ?= -O2 -g -Wall -Wextra -Wno-unused-parameter
# Hardening is cheap here and worth having in a desktop app that opens sockets.
HARDEN ?= -fstack-protector-strong -D_FORTIFY_SOURCE=2 -fPIE
LDFLAGS ?= -pie -Wl,-z,relro,-z,now

ifeq ($(OS),Windows_NT)

# Windows uses native/build-win.ps1: the POSIX flags above do not exist there
# (-ldl, -l:libjpeg.so, -pie) and the JPEG encoder comes from the OS Windows
# Imaging Component instead of libjpeg.  This target just delegates so that
# `make -C native` does something correct on every platform.
all:
	powershell -NoProfile -ExecutionPolicy Bypass -File build-win.ps1

clean:
	-@del /Q ndi_receiver.exe render\live_psalms_renderer.exe 2>NUL

.PHONY: all clean

else

TARGETS := live_psalms_engine ndi_receiver

# The libjpeg runtime name differs across distributions (libjpeg.so.8 on
# Ubuntu, libjpeg.so.62 on newer Debian, libjpeg.so with the dev package).
JPEG_LIB := $(shell ldconfig -p 2>/dev/null | grep -o 'libjpeg\.so\.[0-9]*' | sort -u | head -1)
ifeq ($(strip $(JPEG_LIB)),)
JPEG_LIB := libjpeg.so.8
endif

all: $(TARGETS)

ENGINE_SRC := live_psalms_engine.c frame_hub.c
# platform.h is included by frame_hub.c, so a change to it must rebuild both
# binaries.
ENGINE_HDR := frame_hub.h platform.h

live_psalms_engine: $(ENGINE_SRC) $(ENGINE_HDR)
	$(CC) $(CFLAGS) $(HARDEN) -pthread -o $@ $(ENGINE_SRC) $(LDFLAGS)

# NDI input bridge. The NDI runtime is loaded dynamically at run time, so the
# binary has no build/link dependency on the proprietary SDK libraries.
NDI_HEADERS := $(wildcard ndi/include/*.h) $(wildcard third_party/jpeg/*.h)

ndi_receiver: ndi_receiver.c frame_hub.c frame_hub.h platform.h $(NDI_HEADERS)
	$(CC) $(CFLAGS) $(HARDEN) -pthread -I ndi/include -o $@ ndi_receiver.c frame_hub.c \
		-ldl -l:$(JPEG_LIB) $(LDFLAGS)

clean:
	rm -f $(TARGETS)

.PHONY: all clean

endif
