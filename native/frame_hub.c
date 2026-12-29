/*
 * frame_hub.c — bounded, non-blocking MJPEG fan-out.
 *
 * See frame_hub.h for the design contract.  Two invariants matter:
 *
 *   1. frame_hub_publish() never performs network I/O under a lock that the
 *      producer could wait on.  It only swaps a pointer and signals a condvar.
 *   2. Every socket is non-blocking and every client has its own sender
 *      thread, so a stalled viewer disconnects on its own timeout without
 *      delaying the producer or the other viewers.
 */

/* Must precede every system header: with a strict -std=c99/c11 glibc only
 * exposes clock_gettime/nanosleep when this is requested explicitly.
 * platform.h carries the same guarded fallback for other translation units. */
#if !defined(_WIN32) && !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif

#include "platform.h"
#include "frame_hub.h"

/* Threads stay pthreads on both platforms: MinGW's winpthreads implements the
 * POSIX API on Windows, so the fan-out logic below is shared verbatim. */
#include <pthread.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>

/* Frames are refcounted and returned to a small per-hub pool.  A raw frame's
 * wire bytes are the 24-byte LPR1 header followed by the RGBA8 payload; JPEG
 * frames use the same allocation with the multipart header and body. */
struct hub_frame {
  uint8_t *data;
  size_t len;
  size_t capacity;
  int refs;
  struct frame_hub *hub;
  struct hub_frame *pool_next;
  uint32_t raw_width;
  uint32_t raw_height;
  int raw;
};
typedef struct hub_frame hub_frame_t;

#define FRAME_HUB_POOL_MAX_FRAMES 6u
#define FRAME_HUB_POOL_MAX_BYTES (96u * 1024u * 1024u)

typedef struct hub_client {
  struct frame_hub *hub;
  lp_socket_t fd;
  pthread_t thread;
  pthread_mutex_t mu;
  pthread_cond_t cv;
  hub_frame_t *pending;
  int raw_mode;          /* 1 = binary RGBA stream (/raw), 0 = MJPEG */
  int stop;
  int active;
  int joined;
  unsigned long long frames_sent;
  unsigned long long frames_dropped;
} hub_client_t;

struct frame_hub {
  lp_socket_t listen_fd;
  volatile int stop;
  pthread_t accept_thread;
  pthread_mutex_t mu;               /* protects clients[] slots and counters */
  hub_client_t *clients[FRAME_HUB_MAX_CLIENTS];
  char boundary[64];
  char cors_origin[160];
  unsigned long long frames_published;
  unsigned long long frames_dropped;
  unsigned long long clients_disconnected;
  uint32_t raw_sequence;
  hub_frame_t *pool;
  size_t pool_frames;
  size_t pool_bytes;
  int stopping;
};

static void put_le32(uint8_t *out, uint32_t value) {
  out[0] = (uint8_t)(value & 0xffu);
  out[1] = (uint8_t)((value >> 8) & 0xffu);
  out[2] = (uint8_t)((value >> 16) & 0xffu);
  out[3] = (uint8_t)((value >> 24) & 0xffu);
}

static void frame_unref(hub_frame_t *frame) {
  if (!frame) return;
  if (__atomic_sub_fetch(&frame->refs, 1, __ATOMIC_ACQ_REL) != 0) return;

  frame_hub_t *hub = frame->hub;
  if (hub) {
    int pooled = 0;
    pthread_mutex_lock(&hub->mu);
    if (!hub->stopping && frame->capacity <= FRAME_HUB_POOL_MAX_BYTES &&
        hub->pool_frames < FRAME_HUB_POOL_MAX_FRAMES &&
        hub->pool_bytes + frame->capacity <= FRAME_HUB_POOL_MAX_BYTES) {
      frame->len = 0;
      frame->raw = 0;
      frame->raw_width = 0;
      frame->raw_height = 0;
      frame->pool_next = hub->pool;
      hub->pool = frame;
      hub->pool_frames += 1;
      hub->pool_bytes += frame->capacity;
      pooled = 1;
    }
    pthread_mutex_unlock(&hub->mu);
    if (pooled) return;
  }
  free(frame->data);
  free(frame);
}

static void frame_ref(hub_frame_t *frame) {
  if (frame) __atomic_add_fetch(&frame->refs, 1, __ATOMIC_ACQ_REL);
}

/* Takes the smallest pooled buffer that fits, or reuses/pops any pooled frame
 * if it needs to grow.  Never called while holding hub->mu. */
static hub_frame_t *frame_alloc(frame_hub_t *hub, size_t capacity) {
  hub_frame_t *frame = NULL;
  pthread_mutex_lock(&hub->mu);
  hub_frame_t **link = &hub->pool;
  hub_frame_t **best_link = NULL;
  while (*link) {
    hub_frame_t *candidate = *link;
    if (candidate->capacity >= capacity &&
        (!best_link || candidate->capacity < (*best_link)->capacity)) {
      best_link = link;
    }
    link = &candidate->pool_next;
  }
  if (!best_link) best_link = &hub->pool;
  if (*best_link) {
    frame = *best_link;
    *best_link = frame->pool_next;
    frame->pool_next = NULL;
    hub->pool_frames -= 1;
    hub->pool_bytes -= frame->capacity;
  }
  pthread_mutex_unlock(&hub->mu);

  if (!frame) {
    frame = (hub_frame_t *)calloc(1, sizeof(*frame));
    if (!frame) return NULL;
    frame->data = (uint8_t *)malloc(capacity);
    if (!frame->data) {
      free(frame);
      return NULL;
    }
    frame->capacity = capacity;
  } else if (frame->capacity < capacity) {
    uint8_t *data = (uint8_t *)realloc(frame->data, capacity);
    if (!data) {
      free(frame->data);
      free(frame);
      return NULL;
    }
    frame->data = data;
    frame->capacity = capacity;
  }
  frame->hub = hub;
  frame->refs = 1;
  frame->len = 0;
  frame->raw = 0;
  frame->raw_width = 0;
  frame->raw_height = 0;
  frame->pool_next = NULL;
  return frame;
}

/* Hands a frame to every client of one mode, replacing any pending frame. */
static void queue_frame(frame_hub_t *hub, hub_frame_t *frame, int raw_mode) {
  hub_frame_t *dropped[FRAME_HUB_MAX_CLIENTS];
  int dropped_count = 0;

  pthread_mutex_lock(&hub->mu);
  hub->frames_published += 1;
  for (int i = 0; i < FRAME_HUB_MAX_CLIENTS; ++i) {
    hub_client_t *client = hub->clients[i];
    if (!client || !client->active || (client->raw_mode != raw_mode)) continue;
    pthread_mutex_lock(&client->mu);
    if (client->pending) {
      dropped[dropped_count++] = client->pending;
      client->pending = NULL;
      client->frames_dropped += 1;
      hub->frames_dropped += 1;
    }
    frame_ref(frame);
    client->pending = frame;
    pthread_cond_signal(&client->cv);
    pthread_mutex_unlock(&client->mu);
  }
  pthread_mutex_unlock(&hub->mu);

  for (int i = 0; i < dropped_count; ++i) frame_unref(dropped[i]);
}

/* Waits for write readiness until the deadline; returns 0 if writable, -1 on
 * timeout or error.  lp_wait_writable() is the same bounded POLLOUT wait on
 * both platforms. */
static int wait_writable(lp_socket_t fd, double deadline_ms) {
  return lp_wait_writable(fd, deadline_ms);
}

/* Sends the whole buffer on a non-blocking socket.  Returns 0 on success,
 * -1 on disconnect or deadline expiry. */
static int send_all_deadline(lp_socket_t fd, const uint8_t *data, size_t len, double deadline_ms) {
  size_t off = 0;
  while (off < len) {
    long long n = lp_socket_send(fd, data + off, len - off);
    if (n > 0) {
      off += (size_t)n;
      continue;
    }
    if (n < 0 && lp_socket_interrupted()) continue;
    if (n < 0 && lp_socket_would_block()) {
      if (wait_writable(fd, deadline_ms) != 0) return -1;
      continue;
    }
    return -1;
  }
  return 0;
}

static void *client_sender_loop(void *arg) {
  hub_client_t *client = (hub_client_t *)arg;
  for (;;) {
    hub_frame_t *frame = NULL;
    pthread_mutex_lock(&client->mu);
    while (!client->stop && !client->pending) {
      pthread_cond_wait(&client->cv, &client->mu);
    }
    if (client->stop) {
      pthread_mutex_unlock(&client->mu);
      break;
    }
    frame = client->pending;
    client->pending = NULL;
    pthread_mutex_unlock(&client->mu);

    double deadline = lp_now_ms() + FRAME_HUB_CLIENT_TIMEOUT_MS;
    if (send_all_deadline(client->fd, frame->data, frame->len, deadline) != 0) {
      frame_unref(frame);
      break;
    }
    frame_unref(frame);
    client->frames_sent += 1;
  }

  /* Drop anything still pending so the frame is not leaked.  Detach it under
   * client->mu but release outside the lock: frame_unref takes hub->mu, while
   * publishers hold hub->mu before taking client->mu. */
  pthread_mutex_lock(&client->mu);
  hub_frame_t *pending = client->pending;
  client->pending = NULL;
  pthread_mutex_unlock(&client->mu);
  frame_unref(pending);
  /* Let the accept loop reap this slot; it joins the thread before reuse. */
  client->active = 0;
  return NULL;
}

static void client_destroy(hub_client_t *client) {
  if (!client) return;
  if (lp_socket_valid(client->fd)) {
    lp_socket_shutdown(client->fd);
    lp_socket_close(client->fd);
    client->fd = LP_INVALID_SOCKET;
  }
  pthread_mutex_destroy(&client->mu);
  pthread_cond_destroy(&client->cv);
  free(client);
}

/* Collects finished client threads so their slots can be reused. */
static void reap_finished_clients(frame_hub_t *hub) {
  for (int i = 0; i < FRAME_HUB_MAX_CLIENTS; ++i) {
    hub_client_t *client = hub->clients[i];
    if (!client || client->active || client->joined) continue;
    pthread_join(client->thread, NULL);
    hub->clients[i] = NULL;
    hub->clients_disconnected += 1;
    client_destroy(client);
  }
}

static void *accept_loop(void *arg) {
  frame_hub_t *hub = (frame_hub_t *)arg;
  while (!hub->stop) {
    int ready = lp_wait_readable(hub->listen_fd, 200);
    if (ready != 0) continue;

    lp_socket_t fd = accept(hub->listen_fd, NULL, NULL);
    if (!lp_socket_valid(fd)) continue;

    lp_socket_set_int_opt(fd, IPPROTO_TCP, TCP_NODELAY, 1);
    lp_socket_set_int_opt(fd, SOL_SOCKET, SO_SNDBUF, 512 * 1024);
    lp_socket_set_recv_timeout(fd, 1000);

    /* Read the request so the response is not swallowed by the client's TCP
     * stack as a reset, and select the MJPEG (/videofeed) or raw RGBA (/raw)
     * response mode. */
    char request[1024];
    int request_len = (int)lp_socket_recv(fd, request, sizeof(request) - 1);
    int raw_mode = 0;
    if (request_len > 0) {
      request[request_len] = '\0';
      raw_mode = strstr(request, "/raw") != NULL;
    }

    char response[512];
    int response_len;
    if (raw_mode) {
      response_len = snprintf(
        response, sizeof(response),
        "HTTP/1.1 200 OK\r\n"
        "Content-Type: application/octet-stream\r\n"
        "Cache-Control: no-cache, no-store, must-revalidate\r\n"
        "Pragma: no-cache\r\n"
        "Connection: close\r\n"
        "Access-Control-Allow-Origin: %s\r\n\r\n",
        hub->cors_origin
      );
    } else {
      response_len = snprintf(
        response, sizeof(response),
        "HTTP/1.1 200 OK\r\n"
        "Content-Type: multipart/x-mixed-replace; boundary=%s\r\n"
        "Cache-Control: no-cache, no-store, must-revalidate\r\n"
        "Pragma: no-cache\r\n"
        "Connection: close\r\n"
        "Access-Control-Allow-Origin: %s\r\n\r\n",
        hub->boundary,
        hub->cors_origin
      );
    }
    if (response_len <= 0) {
      lp_socket_close(fd);
      continue;
    }

    lp_socket_set_nonblock(fd);
    if (send_all_deadline(fd, (const uint8_t *)response, (size_t)response_len, lp_now_ms() + 2000) != 0) {
      lp_socket_close(fd);
      continue;
    }

    pthread_mutex_lock(&hub->mu);
    reap_finished_clients(hub);
    int slot = -1;
    for (int i = 0; i < FRAME_HUB_MAX_CLIENTS; ++i) {
      if (!hub->clients[i]) {
        slot = i;
        break;
      }
    }
    if (slot < 0) {
      pthread_mutex_unlock(&hub->mu);
      lp_socket_close(fd);
      continue;
    }

    hub_client_t *client = (hub_client_t *)calloc(1, sizeof(*client));
    if (!client) {
      pthread_mutex_unlock(&hub->mu);
      lp_socket_close(fd);
      continue;
    }
    client->hub = hub;
    client->fd = fd;
    client->active = 1;
    client->raw_mode = raw_mode;
    pthread_mutex_init(&client->mu, NULL);
    pthread_cond_init(&client->cv, NULL);
    if (pthread_create(&client->thread, NULL, client_sender_loop, client) != 0) {
      pthread_mutex_unlock(&hub->mu);
      pthread_mutex_destroy(&client->mu);
      pthread_cond_destroy(&client->cv);
      free(client);
      lp_socket_close(fd);
      continue;
    }
    hub->clients[slot] = client;
    pthread_mutex_unlock(&hub->mu);
  }
  return NULL;
}

int frame_hub_start(frame_hub_t **out_hub, int *out_port, const frame_hub_config_t *config) {
  if (!out_hub) return -1;
  *out_hub = NULL;

  frame_hub_t *hub = (frame_hub_t *)calloc(1, sizeof(*hub));
  if (!hub) return -1;
  hub->listen_fd = LP_INVALID_SOCKET;
  pthread_mutex_init(&hub->mu, NULL);

  const char *boundary = (config && config->boundary && config->boundary[0]) ? config->boundary : "lpframe";
  snprintf(hub->boundary, sizeof(hub->boundary), "%s", boundary);
  const char *origin = (config && config->cors_origin && config->cors_origin[0]) ? config->cors_origin : "*";
  snprintf(hub->cors_origin, sizeof(hub->cors_origin), "%s", origin);

  /* Winsock must be started before the first socket call; a no-op elsewhere. */
  if (lp_net_init() != 0) {
    pthread_mutex_destroy(&hub->mu);
    free(hub);
    return -1;
  }

  lp_socket_t fd = socket(AF_INET, SOCK_STREAM, 0);
  if (!lp_socket_valid(fd)) {
    pthread_mutex_destroy(&hub->mu);
    free(hub);
    return -1;
  }
  lp_socket_set_int_opt(fd, SOL_SOCKET, SO_REUSEADDR, 1);

  int port = 0;
  if (lp_socket_listen_loopback(fd, 16) != 0 || lp_socket_local_port(fd, &port) != 0) {
    lp_socket_close(fd);
    pthread_mutex_destroy(&hub->mu);
    free(hub);
    return -1;
  }

  hub->listen_fd = fd;
  if (pthread_create(&hub->accept_thread, NULL, accept_loop, hub) != 0) {
    lp_socket_close(fd);
    pthread_mutex_destroy(&hub->mu);
    free(hub);
    return -1;
  }

  *out_hub = hub;
  if (out_port) *out_port = port;
  return 0;
}

void frame_hub_publish(frame_hub_t *hub, const uint8_t *jpeg, size_t len) {
  if (!hub || !jpeg || len == 0) return;

  char part_header[192];
  int header_len = snprintf(
    part_header, sizeof(part_header),
    "--%s\r\nContent-Type: image/jpeg\r\nContent-Length: %zu\r\n\r\n",
    hub->boundary,
    len
  );
  if (header_len <= 0) return;

  const size_t total = (size_t)header_len + len + 2;
  hub_frame_t *frame = frame_alloc(hub, total);
  if (!frame) return;
  memcpy(frame->data, part_header, (size_t)header_len);
  memcpy(frame->data + header_len, jpeg, len);
  frame->data[header_len + len] = '\r';
  frame->data[header_len + len + 1] = '\n';
  frame->len = total;
  frame->raw = 0;

  queue_frame(hub, frame, 0);
  frame_unref(frame); /* release the producer's own reference */
}

frame_hub_raw_frame_t *frame_hub_raw_acquire(frame_hub_t *hub, uint32_t width,
                                             uint32_t height) {
  if (!hub || width == 0 || height == 0) return NULL;
  if ((size_t)width > SIZE_MAX / 4u / (size_t)height) return NULL;
  const size_t payload = (size_t)width * (size_t)height * 4u;
  /* payload is a uint32 in the wire header and 24 bytes precede it. */
  if (payload > 0xffffffffu - 24u) return NULL;

  hub_frame_t *frame = frame_alloc(hub, 24u + payload);
  if (!frame) return NULL;
  frame->raw = 1;
  frame->raw_width = width;
  frame->raw_height = height;
  frame->len = 24u + payload;
  frame->data[0] = 'L'; frame->data[1] = 'P'; frame->data[2] = 'R'; frame->data[3] = '1';
  put_le32(frame->data + 4, width);
  put_le32(frame->data + 8, height);
  put_le32(frame->data + 12, 1u); /* RGBA8 */
  put_le32(frame->data + 16, (uint32_t)payload);
  put_le32(frame->data + 20, 0u); /* sequence assigned at publish */
  return frame;
}

uint8_t *frame_hub_raw_pixels(frame_hub_raw_frame_t *raw_frame) {
  hub_frame_t *frame = raw_frame;
  if (!frame || !frame->raw || !frame->data) return NULL;
  return frame->data + 24u;
}

int frame_hub_raw_publish(frame_hub_t *hub, frame_hub_raw_frame_t *raw_frame) {
  hub_frame_t *frame = raw_frame;
  if (!hub || !frame || !frame->raw || !frame->data || frame->hub != hub) return -1;
  uint32_t sequence = 0;
  pthread_mutex_lock(&hub->mu);
  sequence = ++hub->raw_sequence;
  pthread_mutex_unlock(&hub->mu);
  put_le32(frame->data + 20, sequence);
  frame->raw = 0; /* frame is consumed; reject an accidental second publish */
  queue_frame(hub, frame, 1);
  frame_unref(frame);
  return 0;
}

void frame_hub_raw_release(frame_hub_raw_frame_t *raw_frame) {
  frame_unref(raw_frame);
}

void frame_hub_publish_raw(frame_hub_t *hub, const uint8_t *rgba,
                           uint32_t width, uint32_t height) {
  if (!hub || !rgba || width == 0 || height == 0) return;
  if ((size_t)width > SIZE_MAX / 4u / (size_t)height) return;
  const size_t payload = (size_t)width * (size_t)height * 4u;
  if (payload > 0xffffffffu - 24u) return;

  hub_frame_t *frame = frame_hub_raw_acquire(hub, width, height);
  if (!frame) return;
  uint8_t *pixels = frame_hub_raw_pixels(frame);
  if (!pixels) {
    frame_hub_raw_release(frame);
    return;
  }
  memcpy(pixels, rgba, payload);
  if (frame_hub_raw_publish(hub, frame) != 0) frame_hub_raw_release(frame);
}

int frame_hub_client_count(frame_hub_t *hub) {
  if (!hub) return 0;
  int count = 0;
  pthread_mutex_lock(&hub->mu);
  for (int i = 0; i < FRAME_HUB_MAX_CLIENTS; ++i) {
    if (hub->clients[i] && hub->clients[i]->active) count += 1;
  }
  pthread_mutex_unlock(&hub->mu);
  return count;
}

int frame_hub_raw_client_count(frame_hub_t *hub) {
  if (!hub) return 0;
  int count = 0;
  pthread_mutex_lock(&hub->mu);
  for (int i = 0; i < FRAME_HUB_MAX_CLIENTS; ++i) {
    if (hub->clients[i] && hub->clients[i]->active && hub->clients[i]->raw_mode) count += 1;
  }
  pthread_mutex_unlock(&hub->mu);
  return count;
}

int frame_hub_jpeg_client_count(frame_hub_t *hub) {
  if (!hub) return 0;
  int count = 0;
  pthread_mutex_lock(&hub->mu);
  for (int i = 0; i < FRAME_HUB_MAX_CLIENTS; ++i) {
    if (hub->clients[i] && hub->clients[i]->active && !hub->clients[i]->raw_mode) count += 1;
  }
  pthread_mutex_unlock(&hub->mu);
  return count;
}

void frame_hub_stats(frame_hub_t *hub, unsigned long long *frames_published,
                     unsigned long long *frames_dropped_by_clients,
                     unsigned long long *clients_disconnected) {
  if (!hub) return;
  pthread_mutex_lock(&hub->mu);
  if (frames_published) *frames_published = hub->frames_published;
  if (frames_dropped_by_clients) *frames_dropped_by_clients = hub->frames_dropped;
  if (clients_disconnected) *clients_disconnected = hub->clients_disconnected;
  pthread_mutex_unlock(&hub->mu);
}

void frame_hub_stop(frame_hub_t *hub) {
  if (!hub) return;
  hub->stop = 1;
  pthread_mutex_lock(&hub->mu);
  hub->stopping = 1;
  pthread_mutex_unlock(&hub->mu);

  if (lp_socket_valid(hub->listen_fd)) {
    /* Wake a blocking accept() and let the poll loop observe the stop flag. */
    lp_socket_shutdown(hub->listen_fd);
  }
  pthread_join(hub->accept_thread, NULL);
  if (lp_socket_valid(hub->listen_fd)) {
    lp_socket_close(hub->listen_fd);
    hub->listen_fd = LP_INVALID_SOCKET;
  }

  pthread_mutex_lock(&hub->mu);
  for (int i = 0; i < FRAME_HUB_MAX_CLIENTS; ++i) {
    hub_client_t *client = hub->clients[i];
    if (!client) continue;
    client->active = 0;
    pthread_mutex_lock(&client->mu);
    client->stop = 1;
    lp_socket_shutdown(client->fd);
    pthread_cond_broadcast(&client->cv);
    pthread_mutex_unlock(&client->mu);
  }
  pthread_mutex_unlock(&hub->mu);

  for (int i = 0; i < FRAME_HUB_MAX_CLIENTS; ++i) {
    hub_client_t *client = hub->clients[i];
    if (!client) continue;
    pthread_join(client->thread, NULL);
    hub->clients[i] = NULL;
    client_destroy(client);
  }

  pthread_mutex_lock(&hub->mu);
  hub_frame_t *pool = hub->pool;
  hub->pool = NULL;
  hub->pool_frames = 0;
  hub->pool_bytes = 0;
  pthread_mutex_unlock(&hub->mu);
  while (pool) {
    hub_frame_t *next = pool->pool_next;
    free(pool->data);
    free(pool);
    pool = next;
  }

  pthread_mutex_destroy(&hub->mu);
  free(hub);
}
