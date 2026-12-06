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

#define _POSIX_C_SOURCE 200809L

#include "frame_hub.h"

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#ifndef MSG_NOSIGNAL
#define MSG_NOSIGNAL 0
#endif

typedef struct hub_frame {
  uint8_t *data;      /* part header + JPEG body + CRLF, one contiguous blob */
  size_t len;
  int refs;           /* protected by the owning client's mutex or hub lock */
} hub_frame_t;

typedef struct hub_client {
  struct frame_hub *hub;
  int fd;
  pthread_t thread;
  pthread_mutex_t mu;
  pthread_cond_t cv;
  hub_frame_t *pending;
  int stop;
  int active;
  int joined;
  unsigned long long frames_sent;
  unsigned long long frames_dropped;
} hub_client_t;

struct frame_hub {
  int listen_fd;
  volatile int stop;
  pthread_t accept_thread;
  pthread_mutex_t mu;               /* protects clients[] slots and counters */
  hub_client_t *clients[FRAME_HUB_MAX_CLIENTS];
  char boundary[64];
  char cors_origin[160];
  unsigned long long frames_published;
  unsigned long long frames_dropped;
  unsigned long long clients_disconnected;
};

static void frame_unref(hub_frame_t *frame) {
  if (!frame) return;
  if (__atomic_sub_fetch(&frame->refs, 1, __ATOMIC_ACQ_REL) == 0) {
    free(frame->data);
    free(frame);
  }
}

static void frame_ref(hub_frame_t *frame) {
  if (frame) __atomic_add_fetch(&frame->refs, 1, __ATOMIC_ACQ_REL);
}

static double hub_now_ms(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1000000.0;
}

/* Waits for POLLOUT until the deadline; returns 0 if writable, -1 on timeout
 * or error. */
static int wait_writable(int fd, double deadline_ms) {
  for (;;) {
    double remaining = deadline_ms - hub_now_ms();
    if (remaining <= 0) return -1;
    struct pollfd pfd;
    pfd.fd = fd;
    pfd.events = POLLOUT;
    pfd.revents = 0;
    int rc = poll(&pfd, 1, remaining > 250.0 ? 250 : (int)remaining);
    if (rc > 0) {
      if (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) return -1;
      if (pfd.revents & POLLOUT) return 0;
      continue;
    }
    if (rc < 0 && errno == EINTR) continue;
    if (rc < 0) return -1;
  }
}

/* Sends the whole buffer on a non-blocking socket.  Returns 0 on success,
 * -1 on disconnect or deadline expiry. */
static int send_all_deadline(int fd, const uint8_t *data, size_t len, double deadline_ms) {
  size_t off = 0;
  while (off < len) {
    ssize_t n = send(fd, data + off, len - off, MSG_NOSIGNAL);
    if (n > 0) {
      off += (size_t)n;
      continue;
    }
    if (n < 0 && errno == EINTR) continue;
    if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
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

    double deadline = hub_now_ms() + FRAME_HUB_CLIENT_TIMEOUT_MS;
    if (send_all_deadline(client->fd, frame->data, frame->len, deadline) != 0) {
      frame_unref(frame);
      break;
    }
    frame_unref(frame);
    client->frames_sent += 1;
  }

  /* Drop anything still pending so the frame is not leaked. */
  pthread_mutex_lock(&client->mu);
  if (client->pending) {
    frame_unref(client->pending);
    client->pending = NULL;
  }
  pthread_mutex_unlock(&client->mu);
  /* Let the accept loop reap this slot; it joins the thread before reuse. */
  client->active = 0;
  return NULL;
}

static void client_destroy(hub_client_t *client) {
  if (!client) return;
  if (client->fd >= 0) {
    shutdown(client->fd, SHUT_RDWR);
    close(client->fd);
    client->fd = -1;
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
    struct pollfd pfd;
    pfd.fd = hub->listen_fd;
    pfd.events = POLLIN;
    pfd.revents = 0;
    int rc = poll(&pfd, 1, 200);
    if (rc <= 0) continue;

    int fd = accept(hub->listen_fd, NULL, NULL);
    if (fd < 0) continue;

    int no_delay = 1;
    setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &no_delay, sizeof(no_delay));
    int send_buffer = 512 * 1024;
    setsockopt(fd, SOL_SOCKET, SO_SNDBUF, &send_buffer, sizeof(send_buffer));
    struct timeval recv_timeout = { 1, 0 };
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &recv_timeout, sizeof(recv_timeout));

    /* Read (and ignore) the request headers so the response is not swallowed
     * by the client's TCP stack as a reset. */
    char request[1024];
    (void)recv(fd, request, sizeof(request), 0);

    char response[512];
    int response_len = snprintf(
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
    if (response_len <= 0) {
      close(fd);
      continue;
    }

    int flags = fcntl(fd, F_GETFL, 0);
    if (flags >= 0) fcntl(fd, F_SETFL, flags | O_NONBLOCK);
    if (send_all_deadline(fd, (const uint8_t *)response, (size_t)response_len, hub_now_ms() + 2000) != 0) {
      close(fd);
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
      close(fd);
      continue;
    }

    hub_client_t *client = (hub_client_t *)calloc(1, sizeof(*client));
    if (!client) {
      pthread_mutex_unlock(&hub->mu);
      close(fd);
      continue;
    }
    client->hub = hub;
    client->fd = fd;
    client->active = 1;
    pthread_mutex_init(&client->mu, NULL);
    pthread_cond_init(&client->cv, NULL);
    if (pthread_create(&client->thread, NULL, client_sender_loop, client) != 0) {
      pthread_mutex_unlock(&hub->mu);
      pthread_mutex_destroy(&client->mu);
      pthread_cond_destroy(&client->cv);
      free(client);
      close(fd);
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
  hub->listen_fd = -1;
  pthread_mutex_init(&hub->mu, NULL);

  const char *boundary = (config && config->boundary && config->boundary[0]) ? config->boundary : "lpframe";
  snprintf(hub->boundary, sizeof(hub->boundary), "%s", boundary);
  const char *origin = (config && config->cors_origin && config->cors_origin[0]) ? config->cors_origin : "*";
  snprintf(hub->cors_origin, sizeof(hub->cors_origin), "%s", origin);

  int fd = socket(AF_INET, SOCK_STREAM, 0);
  if (fd < 0) {
    pthread_mutex_destroy(&hub->mu);
    free(hub);
    return -1;
  }
  int reuse = 1;
  setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &reuse, sizeof(reuse));

  struct sockaddr_in address;
  memset(&address, 0, sizeof(address));
  address.sin_family = AF_INET;
  address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  address.sin_port = 0;
  if (bind(fd, (struct sockaddr *)&address, sizeof(address)) != 0 || listen(fd, 16) != 0) {
    close(fd);
    pthread_mutex_destroy(&hub->mu);
    free(hub);
    return -1;
  }

  socklen_t address_len = sizeof(address);
  if (getsockname(fd, (struct sockaddr *)&address, &address_len) != 0) {
    close(fd);
    pthread_mutex_destroy(&hub->mu);
    free(hub);
    return -1;
  }

  hub->listen_fd = fd;
  if (pthread_create(&hub->accept_thread, NULL, accept_loop, hub) != 0) {
    close(fd);
    pthread_mutex_destroy(&hub->mu);
    free(hub);
    return -1;
  }

  *out_hub = hub;
  if (out_port) *out_port = (int)ntohs(address.sin_port);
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

  size_t total = (size_t)header_len + len + 2;
  hub_frame_t *frame = (hub_frame_t *)malloc(sizeof(*frame));
  if (!frame) return;
  frame->data = (uint8_t *)malloc(total);
  if (!frame->data) {
    free(frame);
    return;
  }
  memcpy(frame->data, part_header, (size_t)header_len);
  memcpy(frame->data + header_len, jpeg, len);
  frame->data[header_len + len] = '\r';
  frame->data[header_len + len + 1] = '\n';
  frame->len = total;
  frame->refs = 1;

  pthread_mutex_lock(&hub->mu);
  hub->frames_published += 1;
  for (int i = 0; i < FRAME_HUB_MAX_CLIENTS; ++i) {
    hub_client_t *client = hub->clients[i];
    if (!client || !client->active) continue;
    pthread_mutex_lock(&client->mu);
    if (client->pending) {
      frame_unref(client->pending);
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

  frame_unref(frame); /* release the producer's own reference */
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

  if (hub->listen_fd >= 0) {
    /* Wake a blocking accept() and let the poll loop observe the stop flag. */
    shutdown(hub->listen_fd, SHUT_RDWR);
  }
  pthread_join(hub->accept_thread, NULL);
  if (hub->listen_fd >= 0) {
    close(hub->listen_fd);
    hub->listen_fd = -1;
  }

  pthread_mutex_lock(&hub->mu);
  for (int i = 0; i < FRAME_HUB_MAX_CLIENTS; ++i) {
    hub_client_t *client = hub->clients[i];
    if (!client) continue;
    client->active = 0;
    pthread_mutex_lock(&client->mu);
    client->stop = 1;
    if (client->fd >= 0) shutdown(client->fd, SHUT_RDWR);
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

  pthread_mutex_destroy(&hub->mu);
  free(hub);
}
