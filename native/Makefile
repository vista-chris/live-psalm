CC ?= gcc
CFLAGS ?= -O3 -Wall -Wextra -pthread
TARGETS := live_psalms_engine ndi_receiver

all: $(TARGETS)

live_psalms_engine: live_psalms_engine.c
	$(CC) $(CFLAGS) -o $@ live_psalms_engine.c

# NDI input bridge. The NDI runtime is loaded dynamically at run time, so the
# binary has no build/link dependency on the proprietary SDK libraries.
NDI_HEADERS := $(wildcard ndi/include/*.h) $(wildcard third_party/jpeg/*.h)

ndi_receiver: ndi_receiver.c $(NDI_HEADERS)
	$(CC) $(CFLAGS) -I ndi/include -o $@ ndi_receiver.c -ldl -l:libjpeg.so.8 -pthread

clean:
	rm -f $(TARGETS)

.PHONY: all clean
