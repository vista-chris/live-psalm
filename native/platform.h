/*
 * platform.h — the only place in the native tools that knows the OS.
 *
 * frame_hub.c and ndi_receiver.c call these helpers instead of POSIX or Win32
 * APIs directly, so their logic is identical on Linux and Windows and the
 * Linux build keeps using the exact same syscalls as before.
 *
 * What differs and why:
 *   - the dynamic loader is dlopen on POSIX and LoadLibrary on Windows;
 *   - sockets are POSIX fds on Linux and SOCKET handles (UINT_PTR) on Windows,
 *     so a socket must never be stored in an int there;
 *   - Windows reports "would block" through WSAGetLastError(), not errno;
 *   - Windows sets SO_RCVTIMEO with a DWORD of milliseconds, not a timeval;
 *   - both platforms need a different monotonic clock entry point.
 */
#ifndef LIVE_PSALMS_PLATFORM_H
#define LIVE_PSALMS_PLATFORM_H

/* Fallback for a translation unit that includes this header first: glibc only
 * exposes clock_gettime/nanosleep under a strict -std=c99/c11 when the POSIX
 * level is requested explicitly.  Each .c file also defines it at the very top
 * so the request survives any include order. */
#if !defined(_WIN32) && !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#if defined(_WIN32)

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>

#define LP_WINDOWS 1

typedef SOCKET lp_socket_t;
typedef int lp_socklen_t;
typedef HMODULE lp_lib_t;

#define LP_INVALID_SOCKET INVALID_SOCKET
#define LP_SEND_FLAGS 0
#define LP_PATH_SEP '\\'

#else /* POSIX */

#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#define LP_POSIX 1

typedef int lp_socket_t;
typedef socklen_t lp_socklen_t;
typedef void *lp_lib_t;

#define LP_INVALID_SOCKET (-1)
#define LP_PATH_SEP '/'

#ifndef MSG_NOSIGNAL
#define MSG_NOSIGNAL 0
#endif
#define LP_SEND_FLAGS MSG_NOSIGNAL

#endif

/* ── Time ──────────────────────────────────────────────────────────────── */

static inline double lp_now_ms(void) {
#ifdef LP_WINDOWS
  static LARGE_INTEGER frequency;
  static int ready = 0;
  if (!ready) {
    QueryPerformanceFrequency(&frequency);
    ready = 1;
  }
  LARGE_INTEGER counter;
  QueryPerformanceCounter(&counter);
  return (double)counter.QuadPart * 1000.0 / (double)frequency.QuadPart;
#else
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1000000.0;
#endif
}

static inline void lp_sleep_ms(int milliseconds) {
#ifdef LP_WINDOWS
  Sleep((DWORD)milliseconds);
#else
  struct timespec request;
  request.tv_sec = milliseconds / 1000;
  request.tv_nsec = (long)(milliseconds % 1000) * 1000000L;
  nanosleep(&request, NULL);
#endif
}

/* ── Dynamic loading ───────────────────────────────────────────────────── */
static inline lp_lib_t lp_dlopen(const char *name) {
#ifdef LP_WINDOWS
  return LoadLibraryA(name);
#else
  return dlopen(name, RTLD_NOW | RTLD_LOCAL);
#endif
}

static inline void *lp_dlsym(lp_lib_t handle, const char *symbol) {
#ifdef LP_WINDOWS
  return (void *)GetProcAddress(handle, symbol);
#else
  return dlsym(handle, symbol);
#endif
}

static inline void lp_dlclose(lp_lib_t handle) {
  if (!handle) return;
#ifdef LP_WINDOWS
  FreeLibrary(handle);
#else
  dlclose(handle);
#endif
}

static inline const char *lp_dlerror(void) {
#ifdef LP_WINDOWS
  static char buffer[256];
  snprintf(buffer, sizeof(buffer), "Windows error %lu", (unsigned long)GetLastError());
  return buffer;
#else
  return dlerror();
#endif
}

/* ── Sockets ───────────────────────────────────────────────────────────── */

static inline int lp_net_init(void) {
#ifdef LP_WINDOWS
  static int started = 0;
  if (started) return 0;
  WSADATA data;
  if (WSAStartup(MAKEWORD(2, 2), &data) != 0) return -1;
  started = 1;
  return 0;
#else
  return 0;
#endif
}

static inline int lp_socket_valid(lp_socket_t fd) {
#ifdef LP_WINDOWS
  return fd != INVALID_SOCKET;
#else
  return fd >= 0;
#endif
}

static inline void lp_socket_close(lp_socket_t fd) {
  if (!lp_socket_valid(fd)) return;
#ifdef LP_WINDOWS
  closesocket(fd);
#else
  close(fd);
#endif
}

static inline void lp_socket_shutdown(lp_socket_t fd) {
  if (!lp_socket_valid(fd)) return;
#ifdef LP_WINDOWS
  shutdown(fd, SD_BOTH);
#else
  shutdown(fd, SHUT_RDWR);
#endif
}

static inline int lp_socket_would_block(void) {
#ifdef LP_WINDOWS
  return WSAGetLastError() == WSAEWOULDBLOCK;
#else
  return errno == EAGAIN || errno == EWOULDBLOCK;
#endif
}

static inline int lp_socket_interrupted(void) {
#ifdef LP_WINDOWS
  return WSAGetLastError() == WSAEINTR;
#else
  return errno == EINTR;
#endif
}

/* Returns the bytes sent, or -1 with lp_socket_would_block()/interrupted()
 * describing the failure. */
static inline long long lp_socket_send(lp_socket_t fd, const void *data, size_t len) {
#ifdef LP_WINDOWS
  int chunk = (len > 0x7fffffffU) ? 0x7fffffff : (int)len;
  return (long long)send(fd, (const char *)data, chunk, LP_SEND_FLAGS);
#else
  ssize_t sent = send(fd, data, len, LP_SEND_FLAGS);
  return (long long)sent;
#endif
}

static inline long long lp_socket_recv(lp_socket_t fd, void *buffer, size_t len) {
#ifdef LP_WINDOWS
  int chunk = (len > 0x7fffffffU) ? 0x7fffffff : (int)len;
  return (long long)recv(fd, (char *)buffer, chunk, 0);
#else
  return (long long)recv(fd, buffer, len, 0);
#endif
}

static inline void lp_socket_set_nonblock(lp_socket_t fd) {
#ifdef LP_WINDOWS
  u_long mode = 1;
  ioctlsocket(fd, FIONBIO, &mode);
#else
  int flags = fcntl(fd, F_GETFL, 0);
  if (flags >= 0) fcntl(fd, F_SETFL, flags | O_NONBLOCK);
#endif
}

static inline void lp_socket_set_int_opt(lp_socket_t fd, int level, int option, int value) {
#ifdef LP_WINDOWS
  setsockopt(fd, level, option, (const char *)&value, sizeof(value));
#else
  setsockopt(fd, level, option, &value, sizeof(value));
#endif
}

/* SO_RCVTIMEO is a timeval on POSIX and a millisecond DWORD on Windows. */
static inline void lp_socket_set_recv_timeout(lp_socket_t fd, int milliseconds) {
#ifdef LP_WINDOWS
  DWORD value = (DWORD)milliseconds;
  setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, (const char *)&value, sizeof(value));
#else
  struct timeval timeout;
  timeout.tv_sec = milliseconds / 1000;
  timeout.tv_usec = (milliseconds % 1000) * 1000;
  setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout));
#endif
}

#define LP_CAST_SOCKLEN(value) ((lp_socklen_t)(value))

/* Binds to 127.0.0.1 on an ephemeral port and starts listening. */
static inline int lp_socket_listen_loopback(lp_socket_t fd, int backlog) {
  struct sockaddr_in address;
  memset(&address, 0, sizeof(address));
  address.sin_family = AF_INET;
  address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  address.sin_port = 0;
  if (bind(fd, (struct sockaddr *)&address, LP_CAST_SOCKLEN(sizeof(address))) != 0) return -1;
  if (listen(fd, backlog) != 0) return -1;
  return 0;
}

static inline int lp_socket_local_port(lp_socket_t fd, int *out_port) {
  struct sockaddr_in address;
  lp_socklen_t length = LP_CAST_SOCKLEN(sizeof(address));
  memset(&address, 0, sizeof(address));
  if (getsockname(fd, (struct sockaddr *)&address, &length) != 0) return -1;
  if (out_port) *out_port = (int)ntohs(address.sin_port);
  return 0;
}

/* Waits until fd accepts a write, bounded by deadline_ms.
 * Returns 0 when writable, -1 on timeout, error or disconnect. */
static inline int lp_wait_writable(lp_socket_t fd, double deadline_ms) {
  for (;;) {
    double remaining = deadline_ms - lp_now_ms();
    if (remaining <= 0) return -1;
    int timeout = remaining > 250.0 ? 250 : (int)remaining;

#ifdef LP_WINDOWS
    WSAPOLLFD poll_fd;
    poll_fd.fd = fd;
    poll_fd.events = POLLOUT;
    poll_fd.revents = 0;
    int ready = WSAPoll(&poll_fd, 1, timeout);
    if (ready > 0) {
      if (poll_fd.revents & (POLLERR | POLLHUP | POLLNVAL)) return -1;
      if (poll_fd.revents & POLLOUT) return 0;
      continue;
    }
    if (ready == 0) continue;
    if (lp_socket_interrupted()) continue;
    return -1;
#else
    struct pollfd poll_fd;
    poll_fd.fd = fd;
    poll_fd.events = POLLOUT;
    poll_fd.revents = 0;
    int ready = poll(&poll_fd, 1, timeout);
    if (ready > 0) {
      if (poll_fd.revents & (POLLERR | POLLHUP | POLLNVAL)) return -1;
      if (poll_fd.revents & POLLOUT) return 0;
      continue;
    }
    if (ready < 0 && errno == EINTR) continue;
    if (ready < 0) return -1;
#endif
  }
}

/* Waits until fd has a pending connection, bounded by timeout_ms.
 * Returns 0 when readable, 1 on timeout, -1 on error. */
static inline int lp_wait_readable(lp_socket_t fd, int timeout_ms) {
#ifdef LP_WINDOWS
  WSAPOLLFD poll_fd;
  poll_fd.fd = fd;
  poll_fd.events = POLLIN;
  poll_fd.revents = 0;
  int ready = WSAPoll(&poll_fd, 1, timeout_ms);
  if (ready > 0) {
    if (poll_fd.revents & (POLLERR | POLLHUP | POLLNVAL)) return -1;
    return 0;
  }
  if (ready == 0) return 1;
  return -1;
#else
  struct pollfd poll_fd;
  poll_fd.fd = fd;
  poll_fd.events = POLLIN;
  poll_fd.revents = 0;
  int ready = poll(&poll_fd, 1, timeout_ms);
  if (ready > 0) return 0;
  if (ready == 0) return 1;
  return -1;
#endif
}

#endif /* LIVE_PSALMS_PLATFORM_H */
