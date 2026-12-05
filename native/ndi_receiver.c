/*
 * ndi_receiver.c — NDI input bridge for Live Psalms.
 *
 * Discovers NDI sources (NDI 6 runtime, loaded dynamically at runtime) and
 * receives one source, re-serving it as a local multipart MJPEG stream that the
 * renderer can display through the existing browser/MJPEG scene source path.
 *
 *   ndi_receiver --list [timeout_ms]
 *   ndi_receiver --serve "<source name>" [--quality 1-100]
 *
 * The receiver does not link or bundle libndi; install the NDI runtime (NDI
 * Tools / NDI SDK runtime). Set NDI_RUNTIME_DIR to a folder containing
 * libndi.so.6 if it is not on the loader path.
 */

#define _POSIX_C_SOURCE 200809L

#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <pthread.h>
#include <setjmp.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

#include "ndi/include/Processing.NDI.Lib.h"
#include "ndi/include/Processing.NDI.DynamicLoad.h"
#include "third_party/jpeg/jpeglib.h"

#define NDI_RECEIVER_VERSION "1.0.0"
#define MJPEG_MAX_CLIENTS 16

static volatile sig_atomic_t g_stop = 0;

static void handle_signal(int sig) {
  (void)sig;
  g_stop = 1;
}

static double now_ms(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1000000.0;
}

static void json_string(const char* s) {
  putchar('"');
  if (s) {
    for (const unsigned char* p = (const unsigned char*)s; *p; ++p) {
      switch (*p) {
        case '"': fputs("\\\"", stdout); break;
        case '\\': fputs("\\\\", stdout); break;
        case '\n': fputs("\\n", stdout); break;
        case '\r': fputs("\\r", stdout); break;
        case '\t': fputs("\\t", stdout); break;
        default:
          if (*p >= 0x20) putchar(*p);
          break;
      }
    }
  }
  putchar('"');
}

static void print_error(const char* message) {
  printf("{\"ok\":false,\"error\":");
  json_string(message);
  printf("}\n");
  fflush(stdout);
}

/* ── NDI runtime (dynamic) ─────────────────────────────────────────────── */

typedef const NDIlib_v6* (*ndi_v6_load_fn)(void);
static void* g_ndi_handle = NULL;
static const NDIlib_v6* g_ndi = NULL;

static int ndi_load(char* error, size_t error_size) {
  if (g_ndi) return 0;

  char env_path6[4096];
  char env_path[4096];
  const char* candidates[6];
  int count = 0;
  const char* env_dir = getenv("NDI_RUNTIME_DIR");
  if (env_dir && *env_dir) {
    snprintf(env_path6, sizeof(env_path6), "%s/libndi.so.6", env_dir);
    snprintf(env_path, sizeof(env_path), "%s/libndi.so", env_dir);
    candidates[count++] = env_path6;
    candidates[count++] = env_path;
  }
  candidates[count++] = "libndi.so.6";
  candidates[count++] = "libndi.so";

  const char* last_error = NULL;
  for (int i = 0; i < count; ++i) {
    g_ndi_handle = dlopen(candidates[i], RTLD_NOW | RTLD_LOCAL);
    if (g_ndi_handle) break;
    last_error = dlerror();
  }
  if (!g_ndi_handle) {
    if (last_error) snprintf(error, error_size, "NDI runtime not found: %s", last_error);
    else snprintf(error, error_size, "NDI runtime not found (install NDI Tools / libndi.so.6).");
    return 1;
  }

  ndi_v6_load_fn load = (ndi_v6_load_fn)dlsym(g_ndi_handle, "NDIlib_v6_load");
  if (!load) {
    dlclose(g_ndi_handle);
    g_ndi_handle = NULL;
    snprintf(error, error_size, "NDI runtime is too old; NDI 6 or newer is required.");
    return 1;
  }
  g_ndi = load();
  if (!g_ndi || !g_ndi->initialize()) {
    g_ndi = NULL;
    dlclose(g_ndi_handle);
    g_ndi_handle = NULL;
    snprintf(error, error_size, "The NDI runtime could not be initialized.");
    return 1;
  }
  return 0;
}

static void ndi_unload(void) {
  if (g_ndi) {
    g_ndi->destroy();
    g_ndi = NULL;
  }
  if (g_ndi_handle) {
    dlclose(g_ndi_handle);
    g_ndi_handle = NULL;
  }
}

/* ── Local MJPEG fan-out ───────────────────────────────────────────────── */

typedef struct {
  pthread_mutex_t mu;
  pthread_t accept_thread;
  volatile sig_atomic_t stop;
  int listen_fd;
  int clients[MJPEG_MAX_CLIENTS];
  uint8_t* latest_frame;
  size_t latest_len;
  size_t latest_cap;
} mjpeg_hub_t;

static int send_nonblock_all(int fd, const uint8_t* data, size_t len) {
  size_t off = 0;
  int retries = 0;
  while (off < len) {
    ssize_t n = send(fd, data + off, len - off, MSG_NOSIGNAL);
    if (n > 0) {
      off += (size_t)n;
      retries = 0;
      continue;
    }
    if (n < 0 && errno == EINTR) continue;
    if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
      if (off == 0) return 1;
      if (++retries > 50) return -1;
      struct timespec ts = { 0, 1000000 };
      nanosleep(&ts, NULL);
      continue;
    }
    return -1;
  }
  return 0;
}

static void hub_broadcast(mjpeg_hub_t* hub, const uint8_t* frame, size_t frame_len) {
  char part_header[160];
  int header_len = snprintf(
    part_header, sizeof(part_header),
    "--lpframe\r\nContent-Type: image/jpeg\r\nContent-Length: %zu\r\n\r\n",
    frame_len
  );
  if (header_len <= 0) return;

  pthread_mutex_lock(&hub->mu);
  if (frame_len > hub->latest_cap) {
    uint8_t* next = (uint8_t*)realloc(hub->latest_frame, frame_len);
    if (next) {
      hub->latest_frame = next;
      hub->latest_cap = frame_len;
    }
  }
  if (hub->latest_frame && frame_len <= hub->latest_cap) {
    memcpy(hub->latest_frame, frame, frame_len);
    hub->latest_len = frame_len;
  }

  for (int i = 0; i < MJPEG_MAX_CLIENTS; ++i) {
    int client = hub->clients[i];
    if (client < 0) continue;
    int result = send_nonblock_all(client, (const uint8_t*)part_header, (size_t)header_len);
    if (result == 0) result = send_nonblock_all(client, frame, frame_len);
    if (result == 0) result = send_nonblock_all(client, (const uint8_t*)"\r\n", 2);
    if (result < 0) {
      close(client);
      hub->clients[i] = -1;
    }
  }
  pthread_mutex_unlock(&hub->mu);
}

static void* hub_accept_loop(void* arg) {
  mjpeg_hub_t* hub = (mjpeg_hub_t*)arg;
  while (!hub->stop && !g_stop) {
    fd_set read_fds;
    FD_ZERO(&read_fds);
    FD_SET(hub->listen_fd, &read_fds);
    struct timeval timeout = { 0, 200000 };
    int selected = select(hub->listen_fd + 1, &read_fds, NULL, NULL, &timeout);
    if (selected <= 0) continue;

    int client = accept(hub->listen_fd, NULL, NULL);
    if (client < 0) continue;

    int no_delay = 1;
    setsockopt(client, IPPROTO_TCP, TCP_NODELAY, &no_delay, sizeof(no_delay));
    int send_buffer = 512 * 1024;
    setsockopt(client, SOL_SOCKET, SO_SNDBUF, &send_buffer, sizeof(send_buffer));

    char request[1024];
    (void)recv(client, request, sizeof(request), 0);

    const char* response =
      "HTTP/1.1 200 OK\r\n"
      "Content-Type: multipart/x-mixed-replace; boundary=lpframe\r\n"
      "Cache-Control: no-cache, no-store, must-revalidate\r\n"
      "Pragma: no-cache\r\n"
      "Connection: close\r\n"
      "Access-Control-Allow-Origin: *\r\n\r\n";

    int flags = fcntl(client, F_GETFL, 0);
    if (flags >= 0) fcntl(client, F_SETFL, flags | O_NONBLOCK);
    if (send_nonblock_all(client, (const uint8_t*)response, strlen(response)) != 0) {
      close(client);
      continue;
    }

    pthread_mutex_lock(&hub->mu);
    int slot = -1;
    for (int i = 0; i < MJPEG_MAX_CLIENTS; ++i) {
      if (hub->clients[i] < 0) {
        slot = i;
        break;
      }
    }
    if (slot < 0) {
      close(client);
    } else {
      hub->clients[slot] = client;
      if (hub->latest_frame && hub->latest_len > 0) {
        char part_header[160];
        int header_len = snprintf(
          part_header, sizeof(part_header),
          "--lpframe\r\nContent-Type: image/jpeg\r\nContent-Length: %zu\r\n\r\n",
          hub->latest_len
        );
        if (header_len > 0) {
          int result = send_nonblock_all(client, (const uint8_t*)part_header, (size_t)header_len);
          if (result == 0) result = send_nonblock_all(client, hub->latest_frame, hub->latest_len);
          if (result == 0) result = send_nonblock_all(client, (const uint8_t*)"\r\n", 2);
          if (result < 0) {
            close(client);
            hub->clients[slot] = -1;
          }
        }
      }
    }
    pthread_mutex_unlock(&hub->mu);
  }
  return NULL;
}

static int hub_start(mjpeg_hub_t* hub, int* port_out) {
  memset(hub, 0, sizeof(*hub));
  hub->listen_fd = -1;
  for (int i = 0; i < MJPEG_MAX_CLIENTS; ++i) hub->clients[i] = -1;
  pthread_mutex_init(&hub->mu, NULL);

  int fd = socket(AF_INET, SOCK_STREAM, 0);
  if (fd < 0) return 1;
  int reuse = 1;
  setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &reuse, sizeof(reuse));

  struct sockaddr_in address;
  memset(&address, 0, sizeof(address));
  address.sin_family = AF_INET;
  address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  address.sin_port = 0;
  if (bind(fd, (struct sockaddr*)&address, sizeof(address)) != 0 || listen(fd, 16) != 0) {
    close(fd);
    return 1;
  }

  socklen_t address_len = sizeof(address);
  if (getsockname(fd, (struct sockaddr*)&address, &address_len) != 0) {
    close(fd);
    return 1;
  }
  hub->listen_fd = fd;
  *port_out = ntohs(address.sin_port);

  if (pthread_create(&hub->accept_thread, NULL, hub_accept_loop, hub) != 0) {
    close(fd);
    hub->listen_fd = -1;
    return 1;
  }
  return 0;
}

static void hub_stop(mjpeg_hub_t* hub) {
  hub->stop = 1;
  if (hub->listen_fd >= 0) {
    shutdown(hub->listen_fd, SHUT_RDWR);
    close(hub->listen_fd);
    hub->listen_fd = -1;
  }
  pthread_join(hub->accept_thread, NULL);

  pthread_mutex_lock(&hub->mu);
  for (int i = 0; i < MJPEG_MAX_CLIENTS; ++i) {
    if (hub->clients[i] >= 0) {
      close(hub->clients[i]);
      hub->clients[i] = -1;
    }
  }
  free(hub->latest_frame);
  hub->latest_frame = NULL;
  hub->latest_len = 0;
  hub->latest_cap = 0;
  pthread_mutex_unlock(&hub->mu);
  pthread_mutex_destroy(&hub->mu);
}

/* ── JPEG encoding ─────────────────────────────────────────────────────── */

typedef struct {
  uint8_t* data;
  size_t length;
  size_t capacity;
} jpeg_buffer_t;

typedef struct {
  struct jpeg_error_mgr pub;
  jmp_buf jump;
} jpeg_error_handler_t;

static void jpeg_fail(j_common_ptr compressor) {
  jpeg_error_handler_t* handler = (jpeg_error_handler_t*)compressor->err;
  longjmp(handler->jump, 1);
}

static int encode_jpeg(const uint8_t* rgb, int width, int height, int quality, jpeg_buffer_t* output) {
  output->length = 0;
  if (quality < 1) quality = 1;
  if (quality > 100) quality = 100;

  struct jpeg_compress_struct compressor;
  jpeg_error_handler_t error;
  compressor.err = jpeg_std_error(&error.pub);
  error.pub.error_exit = jpeg_fail;

  int created = 0;
  if (setjmp(error.jump)) {
    if (created) jpeg_destroy_compress(&compressor);
    output->length = 0;
    return 0;
  }

  jpeg_create_compress(&compressor);
  created = 1;

  unsigned char* buffer = output->data;
  unsigned long size = output->capacity;
  jpeg_mem_dest(&compressor, &buffer, &size);

  compressor.image_width = (JDIMENSION)width;
  compressor.image_height = (JDIMENSION)height;
  compressor.input_components = 3;
  compressor.in_color_space = JCS_RGB;
  compressor.dct_method = JDCT_FASTEST;
  jpeg_set_defaults(&compressor);
  jpeg_set_quality(&compressor, quality, TRUE);
  jpeg_start_compress(&compressor, TRUE);

  while (compressor.next_scanline < compressor.image_height) {
    JSAMPROW row = (JSAMPROW)(rgb + (size_t)compressor.next_scanline * (size_t)width * 3);
    jpeg_write_scanlines(&compressor, &row, 1);
  }

  jpeg_finish_compress(&compressor);
  output->data = buffer;
  output->length = (size_t)size;
  output->capacity = (size_t)size;
  jpeg_destroy_compress(&compressor);
  return 1;
}

/* ── NDI frame → RGB ───────────────────────────────────────────────────── */

static uint8_t clamp_byte(int value) {
  return value < 0 ? 0 : (value > 255 ? 255 : (uint8_t)value);
}

static void yuv_to_rgb(int y, int u, int v, uint8_t* out) {
  int c = y - 16;
  int d = u - 128;
  int e = v - 128;
  out[0] = clamp_byte((298 * c + 409 * e + 128) >> 8);
  out[1] = clamp_byte((298 * c - 100 * d - 208 * e + 128) >> 8);
  out[2] = clamp_byte((298 * c + 516 * d + 128) >> 8);
}

static void frame_to_rgb(const NDIlib_video_frame_v2_t* frame, uint8_t* rgb) {
  const int width = frame->xres;
  const int height = frame->yres;
  const uint8_t* source = frame->p_data;
  if (!source || width <= 0 || height <= 0) {
    memset(rgb, 0, (size_t)(width > 0 ? width : 0) * (size_t)(height > 0 ? height : 0) * 3);
    return;
  }

  if (frame->FourCC == NDIlib_FourCC_type_BGRX || frame->FourCC == NDIlib_FourCC_type_BGRA) {
    int stride = frame->line_stride_in_bytes > 0 ? frame->line_stride_in_bytes : width * 4;
    for (int y = 0; y < height; ++y) {
      const uint8_t* s = source + (size_t)y * (size_t)stride;
      uint8_t* d = rgb + (size_t)y * (size_t)width * 3;
      for (int x = 0; x < width; ++x, s += 4, d += 3) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
      }
    }
    return;
  }

  if (frame->FourCC == NDIlib_FourCC_type_RGBX || frame->FourCC == NDIlib_FourCC_type_RGBA) {
    int stride = frame->line_stride_in_bytes > 0 ? frame->line_stride_in_bytes : width * 4;
    for (int y = 0; y < height; ++y) {
      const uint8_t* s = source + (size_t)y * (size_t)stride;
      uint8_t* d = rgb + (size_t)y * (size_t)width * 3;
      for (int x = 0; x < width; ++x, s += 4, d += 3) {
        d[0] = s[0];
        d[1] = s[1];
        d[2] = s[2];
      }
    }
    return;
  }

  if (frame->FourCC == NDIlib_FourCC_type_UYVY) {
    int stride = frame->line_stride_in_bytes > 0 ? frame->line_stride_in_bytes : width * 2;
    for (int y = 0; y < height; ++y) {
      const uint8_t* s = source + (size_t)y * (size_t)stride;
      uint8_t* d = rgb + (size_t)y * (size_t)width * 3;
      for (int x = 0; x + 1 < width; x += 2, s += 4, d += 6) {
        int u = s[1];
        int v = s[3];
        yuv_to_rgb(s[0], u, v, d);
        yuv_to_rgb(s[2], u, v, d + 3);
      }
      if (width & 1) {
        memset(d, 0, 3);
      }
    }
    return;
  }

  memset(rgb, 0, (size_t)width * (size_t)height * 3);
}

/* ── Discovery ─────────────────────────────────────────────────────────── */

static int cmd_list(int timeout_ms) {
  char error[512];
  if (ndi_load(error, sizeof(error)) != 0) {
    printf("{\"ok\":false,\"available\":false,\"error\":");
    json_string(error);
    printf("}\n");
    fflush(stdout);
    return 2;
  }

  NDIlib_find_create_t find_settings;
  memset(&find_settings, 0, sizeof(find_settings));
  find_settings.show_local_sources = true;
  NDIlib_find_instance_t finder = g_ndi->find_create_v2(&find_settings);
  if (!finder) {
    print_error("Could not create the NDI finder.");
    ndi_unload();
    return 2;
  }

  uint32_t source_count = 0;
  const NDIlib_source_t* sources = g_ndi->find_get_current_sources(finder, &source_count);
  if (source_count == 0) {
    g_ndi->find_wait_for_sources(finder, (uint32_t)(timeout_ms > 0 ? timeout_ms : 2000));
    sources = g_ndi->find_get_current_sources(finder, &source_count);
  }

  printf("{\"ok\":true,\"available\":true,\"version\":");
  json_string(g_ndi->version());
  printf(",\"sources\":[");
  for (uint32_t i = 0; i < source_count; ++i) {
    if (i) putchar(',');
    printf("{\"name\":");
    json_string(sources[i].p_ndi_name);
    printf(",\"url\":");
    json_string(sources[i].p_url_address);
    putchar('}');
  }
  printf("]}\n");
  fflush(stdout);

  g_ndi->find_destroy(finder);
  ndi_unload();
  return 0;
}

static int find_source(
  const char* wanted,
  char* name_out,
  size_t name_size,
  char* url_out,
  size_t url_size,
  int timeout_ms
) {
  NDIlib_find_create_t find_settings;
  memset(&find_settings, 0, sizeof(find_settings));
  find_settings.show_local_sources = true;
  NDIlib_find_instance_t finder = g_ndi->find_create_v2(&find_settings);
  if (!finder) return 2;

  const double deadline = now_ms() + (timeout_ms > 0 ? timeout_ms : 10000);
  for (;;) {
    uint32_t source_count = 0;
    const NDIlib_source_t* sources = g_ndi->find_get_current_sources(finder, &source_count);
    for (uint32_t i = 0; i < source_count; ++i) {
      if (!sources[i].p_ndi_name) continue;
      if (strcmp(sources[i].p_ndi_name, wanted) == 0) {
        snprintf(name_out, name_size, "%s", sources[i].p_ndi_name);
        snprintf(url_out, url_size, "%s", sources[i].p_url_address ? sources[i].p_url_address : "");
        g_ndi->find_destroy(finder);
        return 0;
      }
    }
    if (now_ms() >= deadline) break;
    g_ndi->find_wait_for_sources(finder, 500);
  }
  g_ndi->find_destroy(finder);
  return 1;
}

/* ── Serve ─────────────────────────────────────────────────────────────── */

static int cmd_serve(const char* wanted_source, int quality) {
  char error[512];
  if (ndi_load(error, sizeof(error)) != 0) {
    printf("{\"ok\":false,\"error\":");
    json_string(error);
    printf("}\n");
    fflush(stdout);
    return 2;
  }

  char source_name[512] = { 0 };
  char source_url[2048] = { 0 };
  int found = find_source(wanted_source, source_name, sizeof(source_name), source_url, sizeof(source_url), 10000);
  if (found != 0) {
    snprintf(error, sizeof(error), "NDI source not found: %s", wanted_source);
    print_error(error);
    ndi_unload();
    return 2;
  }

  NDIlib_recv_create_v3_t receive_settings;
  memset(&receive_settings, 0, sizeof(receive_settings));
  receive_settings.source_to_connect_to.p_ndi_name = source_name;
  receive_settings.source_to_connect_to.p_url_address = source_url[0] ? source_url : NULL;
  receive_settings.color_format = NDIlib_recv_color_format_BGRX_BGRA;
  receive_settings.bandwidth = NDIlib_recv_bandwidth_highest;
  receive_settings.allow_video_fields = false;
  receive_settings.p_ndi_recv_name = "Live Psalms NDI Input";

  NDIlib_recv_instance_t receiver = g_ndi->recv_create_v3(&receive_settings);
  if (!receiver) {
    print_error("Could not create the NDI receiver.");
    ndi_unload();
    return 2;
  }

  mjpeg_hub_t hub;
  int port = 0;
  if (hub_start(&hub, &port) != 0) {
    print_error("Could not start the local MJPEG server.");
    g_ndi->recv_destroy(receiver);
    ndi_unload();
    return 2;
  }

  printf(
    "{\"ok\":true,\"event\":\"ready\",\"url\":\"http://127.0.0.1:%d/videofeed\",\"source\":",
    port
  );
  json_string(source_name);
  printf("}\n");
  fflush(stdout);

  uint8_t* rgb = NULL;
  size_t rgb_capacity = 0;
  jpeg_buffer_t jpeg = { 0 };
  int last_width = 0;
  int last_height = 0;
  unsigned long long frames = 0;
  unsigned long long frames_since_stats = 0;
  double last_stats = now_ms();

  while (!g_stop) {
    NDIlib_video_frame_v2_t video;
    memset(&video, 0, sizeof(video));
    NDIlib_frame_type_e frame_type = g_ndi->recv_capture_v2(receiver, &video, NULL, NULL, 200);

    if (frame_type == NDIlib_frame_type_video) {
      int width = video.xres;
      int height = video.yres;
      if (width > 0 && height > 0) {
        size_t needed = (size_t)width * (size_t)height * 3;
        if (needed > rgb_capacity) {
          uint8_t* next = (uint8_t*)realloc(rgb, needed);
          if (next) {
            rgb = next;
            rgb_capacity = needed;
          }
        }
        if (rgb && needed <= rgb_capacity) {
          frame_to_rgb(&video, rgb);
          if (encode_jpeg(rgb, width, height, quality, &jpeg) && jpeg.length > 0) {
            hub_broadcast(&hub, jpeg.data, jpeg.length);
            frames += 1;
            frames_since_stats += 1;
          }
          if (width != last_width || height != last_height) {
            printf(
              "{\"event\":\"video\",\"width\":%d,\"height\":%d,\"fourcc\":%u}\n",
              width,
              height,
              (unsigned)video.FourCC
            );
            fflush(stdout);
            last_width = width;
            last_height = height;
          }
        }
      }
      g_ndi->recv_free_video_v2(receiver, &video);
    } else if (frame_type == NDIlib_frame_type_error) {
      print_error("The NDI source disconnected.");
      break;
    }

    double current = now_ms();
    if (current - last_stats >= 2000.0) {
      double elapsed = (current - last_stats) / 1000.0;
      printf(
        "{\"event\":\"stats\",\"fps\":%.1f,\"frames\":%llu,\"width\":%d,\"height\":%d}\n",
        elapsed > 0 ? (double)frames_since_stats / elapsed : 0.0,
        frames,
        last_width,
        last_height
      );
      fflush(stdout);
      last_stats = current;
      frames_since_stats = 0;
    }
  }

  free(rgb);
  free(jpeg.data);
  hub_stop(&hub);
  g_ndi->recv_destroy(receiver);
  ndi_unload();
  return 0;
}

int main(int argc, char** argv) {
  signal(SIGTERM, handle_signal);
  signal(SIGINT, handle_signal);
  signal(SIGPIPE, SIG_IGN);

  const char* mode = argc > 1 ? argv[1] : "";
  if (strcmp(mode, "--version") == 0) {
    printf("{\"version\":\"%s\"}\n", NDI_RECEIVER_VERSION);
    return 0;
  }

  if (strcmp(mode, "--list") == 0) {
    int timeout_ms = argc > 2 ? atoi(argv[2]) : 2000;
    return cmd_list(timeout_ms);
  }

  if (strcmp(mode, "--serve") == 0) {
    if (argc < 3) {
      print_error("Usage: ndi_receiver --serve \"<source name>\" [--quality 1-100]");
      return 2;
    }
    int quality = 80;
    for (int i = 3; i < argc; ++i) {
      if (strcmp(argv[i], "--quality") == 0 && i + 1 < argc) {
        quality = atoi(argv[++i]);
      }
    }
    return cmd_serve(argv[2], quality);
  }

  fprintf(
    stderr,
    "ndi_receiver %s\n"
    "Usage:\n"
    "  ndi_receiver --list [timeout_ms]\n"
    "  ndi_receiver --serve \"<source name>\" [--quality 1-100]\n",
    NDI_RECEIVER_VERSION
  );
  return 2;
}
