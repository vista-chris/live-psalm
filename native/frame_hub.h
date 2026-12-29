/*
 * frame_hub.h — bounded, non-blocking MJPEG fan-out for Live Psalms native tools.
 *
 * The hub owns a loopback HTTP listener and one sender thread per connected
 * client.  The producer thread only ever swaps a reference-counted frame into
 * each client's single pending slot; it never touches a socket, so a slow or
 * stalled viewer can never block frame capture, JPEG encoding or the film
 * pipeline.  Each client's pending slot keeps the newest frame only: when a
 * new frame arrives while the previous one has not been picked up yet, the
 * older frame is released and counted as dropped.
 *
 * The wire format is a standard multipart/x-mixed-replace JPEG stream, so a
 * plain <img> element, VLC, ffmpeg or a phone browser can display it.
 */
#ifndef LIVE_PSALMS_FRAME_HUB_H
#define LIVE_PSALMS_FRAME_HUB_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FRAME_HUB_MAX_CLIENTS 16
/* How long a client may block its own sender thread on one frame before it is
 * considered dead and disconnected.  Independent per-client; the producer
 * never waits this long. */
#define FRAME_HUB_CLIENT_TIMEOUT_MS 4000

typedef struct frame_hub frame_hub_t;
typedef struct hub_frame frame_hub_raw_frame_t;

typedef struct {
  const char *boundary;   /* multipart boundary, e.g. "lpframe" */
  const char *cors_origin;/* value for Access-Control-Allow-Origin, NULL = "*" */
} frame_hub_config_t;

/*
 * Binds to 127.0.0.1 on an ephemeral port and starts the accept thread.
 * Returns 0 on success.  On success *out_hub and *out_port are set.
 */
int frame_hub_start(frame_hub_t **out_hub, int *out_port, const frame_hub_config_t *config);

/*
 * Publishes one complete JPEG frame.  Copies the bytes into a shared frame
 * buffer and hands it to every client.  Safe to call from a single producer
 * thread (frames must not be published concurrently by multiple threads).
 * Never blocks on network I/O.
 */
void frame_hub_publish(frame_hub_t *hub, const uint8_t *jpeg, size_t len);

/*
 * Publishes one uncompressed RGBA8 frame to raw clients (/raw).  The wire
 * frame is a 24-byte little-endian header followed by width*height*4 bytes:
 *   0..3   magic "LPR1"
 *   4..7   width (uint32)
 *   8..11  height (uint32)
 *   12..15 format (uint32, 1 = RGBA8)
 *   16..19 payload byte length (uint32)
 *   20..23 sequence (uint32)
 * JPEG clients are not given raw frames; raw clients are not given multipart
 * JPEG frames.  This path avoids JPEG encode/decode for NDI display entirely.
 */
void frame_hub_publish_raw(frame_hub_t *hub, const uint8_t *rgba,
                           uint32_t width, uint32_t height);

/*
 * Zero-copy raw path: acquire a pooled frame buffer sized for width*height*4
 * RGBA8 bytes plus the 24-byte LPR1 wire header, write pixels directly through
 * frame_hub_raw_pixels(), then hand ownership to frame_hub_raw_publish().
 *
 *   acquire  - does not wait for a free buffer; returns NULL if the dimensions
 *              are invalid or no buffer is available.
 *   pixels   - writable RGBA8 pixels at data+24, valid until publish/release.
 *   publish  - fills in the sequence number and queues the frame.  On success
 *              (0) the frame is consumed and the caller must not touch it.  On
 *              failure (-1) the caller still owns it and must release it.
 *   release  - returns an acquired frame that was not published (or a failed
 *              publish) to the pool.
 *
 * Published frames stay alive by reference count until every client sender
 * has finished with them, then return to the same pool.
 */
frame_hub_raw_frame_t *frame_hub_raw_acquire(frame_hub_t *hub, uint32_t width,
                                             uint32_t height);
uint8_t *frame_hub_raw_pixels(frame_hub_raw_frame_t *frame);
int frame_hub_raw_publish(frame_hub_t *hub, frame_hub_raw_frame_t *frame);
void frame_hub_raw_release(frame_hub_raw_frame_t *frame);

/* Number of currently connected clients. */
int frame_hub_client_count(frame_hub_t *hub);
int frame_hub_raw_client_count(frame_hub_t *hub);
int frame_hub_jpeg_client_count(frame_hub_t *hub);

/* Aggregate counters, safe to read at any time. */
void frame_hub_stats(frame_hub_t *hub, unsigned long long *frames_published,
                     unsigned long long *frames_dropped_by_clients,
                     unsigned long long *clients_disconnected);

/*
 * Stops the accept thread and every client sender thread, closes sockets and
 * frees all buffers.  Idempotent; hub must not be used afterwards.
 */
void frame_hub_stop(frame_hub_t *hub);

#ifdef __cplusplus
}
#endif

#endif /* LIVE_PSALMS_FRAME_HUB_H */
