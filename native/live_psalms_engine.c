/*
 * live_psalms_engine.c — Native C Broadcast, Scene Streamer, V4L2/ALSA & RGBA Compositor Engine
 *
 * Complete Native C Broadcast Backend for Live Psalms (v2.0.0):
 *   1. Fast V4L2 (/dev/video*) + ALSA (/proc/asound/cards) device enumeration
 *   2. Native C Hardware H.264 Encoder Probing (h264_nvenc, h264_qsv, h264_vaapi, h264_amf, libx264)
 *   3. Native C Non-Blocking POSIX Socket RTMP/RTMPS Endpoint Reachability & Latency Probe
 *   4. Native C Broadcast Scene Streamer (--stream-scene):
 *      - High-throughput 4 MB aligned ring/pipe relay from Broadcast SceneCanvas (WebM/H.264/Opus)
 *      - Spawns and supervises FFmpeg CBR / Direct-Copy / 3D-LUT RTMP publisher
 *      - Real-time C telemetry parser emitting structured JSON events (state, stats, log)
 *   5. Native C WebCodecs H.264 + AAC Loopback TCP Multiplexer (--stream-webcodecs):
 *      - Dual local TCP listener sockets (TCP_NODELAY) in C for raw H.264 Annex-B + ADTS AAC
 *      - Feeds C-supervised FFmpeg RTMP muxer with wallclock pacing and JSON telemetry
 *   6. Native C Crash-Safe Broadcast Scene Recorder (--record):
 *      - Streams live Broadcast Scene input directly to fragmented MP4 / MKV / FLV on disk
 *   7. High-speed -O3 RGBA layer compositing & emergency blackout (--pipe, --benchmark)
 */

#define _POSIX_C_SOURCE 200809L

#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

#ifdef __linux__
#include <arpa/inet.h>
#include <linux/videodev2.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <pthread.h>
#include <sys/ioctl.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <sys/wait.h>
#endif

#include "frame_hub.h"

#if defined(__SSE2__) && (defined(__x86_64__) || defined(__i386__))
#include <emmintrin.h>
#define LP_HAVE_SSE2 1
#endif

#define ENGINE_VERSION "2.1.0"
#define ENGINE_PROTOCOL_VERSION 1
#define FRAME_MAGIC "LPF1"
#define STREAM_CHUNK_SIZE (256 * 1024)

/* Bounded relay buffer between the producer (renderer/pipe) and FFmpeg stdin.
 * When FFmpeg stops consuming, we stop reading stdin instead of blocking, so
 * the renderer sees ordinary socket backpressure and the stderr drain keeps
 * running.  A byte stream (WebM/H.264) cannot be trimmed without corrupting
 * the container, so overflow is handled by backpressure, never by dropping. */
#define RELAY_BUFFER_BYTES (4 * 1024 * 1024)
#define RELAY_HIGH_WATER (RELAY_BUFFER_BYTES - STREAM_CHUNK_SIZE)
#define STARTUP_TIMEOUT_MS 20000
#define STALL_TIMEOUT_MS 20000
#define SHUTDOWN_GRACE_MS 8000
#define TERM_GRACE_MS 2500
#define KILL_GRACE_MS 2000
#define STDERR_TAIL_LINES 4


typedef struct {
  uint32_t width;
  uint32_t height;
  uint32_t flags;       /* bit 0: emergency black */
  uint32_t payload_len; /* bytes of RGBA data */
} lpf_header_t;

static volatile sig_atomic_t g_stop_requested = 0;
/* While the FFmpeg supervisor is active, the handler only marks the stop
 * request.  The supervisor drains queued media, closes FFmpeg stdin and then
 * escalates.  Probes/other child helpers keep the immediate-signal behavior. */
static volatile sig_atomic_t g_defer_child_signal = 0;
static pid_t g_child_pid = -1;

/*
 * Delivers one signal to the child's process group (so a nested helper dies
 * too).  If the child has not completed setpgid yet, the group does not exist
 * and we fall back to the pid.  Delivering to both the group and the pid would
 * give FFmpeg two SIGINTs per call; after four it prints "Received > 3 system
 * signals, hard exiting" and skips the container trailer, which truncated
 * recordings in the soak test.
 */
static void signal_child(pid_t pid, int sig) {
  if (pid <= 0) return;
  if (kill(-pid, sig) == 0) return;
  if (errno == ESRCH) {
    kill(pid, sig);
  }
}

static void handle_sigterm(int sig) {
  (void)sig;
  g_stop_requested = 1;
  if (!g_defer_child_signal) signal_child(g_child_pid, SIGINT);
}

/* Installed once before any fork, so a SIGTERM during encoder probing or in
 * the fork/exec window still reaps the child instead of leaving it orphaned. */
static void install_engine_signals(void) {
  struct sigaction sa;
  memset(&sa, 0, sizeof(sa));
  sa.sa_handler = handle_sigterm;
  sigemptyset(&sa.sa_mask);
  sa.sa_flags = 0;
  sigaction(SIGINT, &sa, NULL);
  sigaction(SIGTERM, &sa, NULL);
  signal(SIGPIPE, SIG_IGN);
}

/* Places the freshly forked child in its own process group.  Called in the
 * child before exec. */
static void child_enter_own_group(void) {
  setpgid(0, 0);
}


static double now_ms(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1000000.0;
}

static void json_print_escaped(const char *s) {
  if (!s) {
    fputs("\"\"", stdout);
    return;
  }
  putchar('"');
  for (; *s; ++s) {
    unsigned char c = (unsigned char)*s;
    if (c == '"' || c == '\\') {
      putchar('\\');
      putchar(c);
    } else if (c == '\n') {
      fputs("\\n", stdout);
    } else if (c == '\r') {
      fputs("\\r", stdout);
    } else if (c == '\t') {
      fputs("\\t", stdout);
    } else if (c >= 0x20) {
      putchar(c);
    }
  }
  putchar('"');
}

static const char *resolve_ffmpeg_path(const char *override_path) {
  if (override_path && override_path[0] && access(override_path, X_OK) == 0) {
    return override_path;
  }
  const char *env_path = getenv("FFMPEG_PATH");
  if (env_path && env_path[0] && access(env_path, X_OK) == 0) {
    return env_path;
  }
  if (access("/usr/bin/ffmpeg", X_OK) == 0) return "/usr/bin/ffmpeg";
  if (access("/usr/local/bin/ffmpeg", X_OK) == 0) return "/usr/local/bin/ffmpeg";
  if (access("/opt/homebrew/bin/ffmpeg", X_OK) == 0) return "/opt/homebrew/bin/ffmpeg";
  return "ffmpeg";
}

/*
 * Exact round(value / 255) for value in [0, 65535] without an integer divide.
 *
 * The obvious (a * sa + b * inv + 127) / 255 costs three hardware divisions
 * per pixel, which made 1080p compositing slower than the H.264 encoder.  This
 * multiply/shift form is exact for the whole 16-bit range (verified
 * exhaustively for 0..65535) and is a few cycles instead.
 */
static inline uint32_t lp_div255(uint32_t value) {
  return ((value + 128U) * 257U) >> 16;
}

/* Fast integer RGBA alpha-over compositor: dst = src OVER dst */
static void composite_rgba_over_scalar(uint8_t *dst, const uint8_t *src, size_t pixel_count, uint8_t opacity) {
  const uint8_t *s = src;
  uint8_t *d = dst;
  const uint32_t layer_alpha = opacity;

  for (size_t i = 0; i < pixel_count; ++i, s += 4, d += 4) {
    uint32_t sa = layer_alpha == 255U ? (uint32_t)s[3] : lp_div255((uint32_t)s[3] * layer_alpha);
    if (sa == 0) continue;
    if (sa == 255U) {
      d[0] = s[0];
      d[1] = s[1];
      d[2] = s[2];
      d[3] = 255;
      continue;
    }
    const uint32_t inv_sa = 255U - sa;
    d[0] = (uint8_t)lp_div255((uint32_t)s[0] * sa + (uint32_t)d[0] * inv_sa);
    d[1] = (uint8_t)lp_div255((uint32_t)s[1] * sa + (uint32_t)d[1] * inv_sa);
    d[2] = (uint8_t)lp_div255((uint32_t)s[2] * sa + (uint32_t)d[2] * inv_sa);
    d[3] = 255;
  }
}

#if defined(LP_HAVE_SSE2)
/* Vectorised round(value / 255) for eight unsigned 16-bit lanes. */
static inline __m128i lp_div255_epi16(__m128i value) {
  return _mm_mulhi_epu16(_mm_add_epi16(value, _mm_set1_epi16(128)), _mm_set1_epi16(257));
}

/*
 * Four pixels per iteration.  Each u8 channel is widened to u16, multiplied by
 * the (broadcast) per-pixel alpha and divided by 255 with the same exact
 * multiply/shift identity as the scalar path.  The two rounded terms are added
 * and packed with saturation, so the result differs from the scalar path by at
 * most one 8-bit step (verified by --selftest).
 */
static void composite_rgba_over_sse2(uint8_t *dst, const uint8_t *src, size_t pixel_count, uint8_t opacity) {
  const __m128i zero = _mm_setzero_si128();
  const __m128i k255 = _mm_set1_epi16(255);
  const __m128i layer = _mm_set1_epi16(opacity);
  const __m128i alpha_mask = _mm_set1_epi32((int)0xFF000000u);
  size_t i = 0;

  for (; i + 4 <= pixel_count; i += 4) {
    const uint8_t *s = src + i * 4;
    uint8_t *d = dst + i * 4;
    __m128i vs = _mm_loadu_si128((const __m128i *)s);
    __m128i vd = _mm_loadu_si128((const __m128i *)d);
    __m128i s_lo = _mm_unpacklo_epi8(vs, zero);
    __m128i s_hi = _mm_unpackhi_epi8(vs, zero);
    __m128i d_lo = _mm_unpacklo_epi8(vd, zero);
    __m128i d_hi = _mm_unpackhi_epi8(vd, zero);

    /* Broadcast each pixel's alpha lane across its four channels. */
    __m128i a_lo = _mm_shufflelo_epi16(_mm_shufflehi_epi16(s_lo, 0xFF), 0xFF);
    __m128i a_hi = _mm_shufflelo_epi16(_mm_shufflehi_epi16(s_hi, 0xFF), 0xFF);
    __m128i sa_lo = lp_div255_epi16(_mm_mullo_epi16(a_lo, layer));
    __m128i sa_hi = lp_div255_epi16(_mm_mullo_epi16(a_hi, layer));
    __m128i inv_lo = _mm_sub_epi16(k255, sa_lo);
    __m128i inv_hi = _mm_sub_epi16(k255, sa_hi);

    __m128i ts_lo = lp_div255_epi16(_mm_mullo_epi16(s_lo, sa_lo));
    __m128i ts_hi = lp_div255_epi16(_mm_mullo_epi16(s_hi, sa_hi));
    __m128i td_lo = lp_div255_epi16(_mm_mullo_epi16(d_lo, inv_lo));
    __m128i td_hi = lp_div255_epi16(_mm_mullo_epi16(d_hi, inv_hi));

    __m128i packed = _mm_packus_epi16(_mm_add_epi16(ts_lo, td_lo), _mm_add_epi16(ts_hi, td_hi));
    packed = _mm_or_si128(packed, alpha_mask);
    _mm_storeu_si128((__m128i *)d, packed);
  }

  if (i < pixel_count) {
    composite_rgba_over_scalar(dst + i * 4, src + i * 4, pixel_count - i, opacity);
  }
}
#endif

static void composite_rgba_over(uint8_t *dst, const uint8_t *src, size_t pixel_count, uint8_t opacity) {
#if defined(LP_HAVE_SSE2)
  composite_rgba_over_sse2(dst, src, pixel_count, opacity);
#else
  composite_rgba_over_scalar(dst, src, pixel_count, opacity);
#endif
}

static int cmd_status(void) {
  long nprocs = sysconf(_SC_NPROCESSORS_ONLN);
  if (nprocs < 1) nprocs = 1;
  const char *ff = resolve_ffmpeg_path(NULL);
  int has_ffmpeg = (access(ff, X_OK) == 0);
#ifdef __linux__
  int has_v4l2 = 1;
  int has_alsa = (access("/proc/asound/cards", R_OK) == 0);
#else
  int has_v4l2 = 0;
  int has_alsa = 0;
#endif
  printf("{\"available\":true,\"engine\":\"live_psalms_engine.c\",\"version\":\"%s\","
         "\"protocolVersion\":%d,"
         "\"cores\":%ld,\"v4l2\":%s,\"alsa\":%s,\"ffmpeg\":%s,\"ffmpegPath\":",
         ENGINE_VERSION, ENGINE_PROTOCOL_VERSION, nprocs, has_v4l2 ? "true" : "false",
         has_alsa ? "true" : "false", has_ffmpeg ? "true" : "false");
  json_print_escaped(ff);
  printf(",\"capabilities\":[\"stream-scene\",\"record\",\"pipe-rgba\","
         "\"detect-encoders\",\"probe-encoder\",\"test-rtmp\",\"v4l2-alsa\","
         "\"rgba-compositor\",\"mjpeg-fanout\"],\"pid\":%d}\n",
         (int)getpid());
  fflush(stdout);
  return 0;
}

static int cmd_list_devices(void) {
  printf("{\"video\":[");
  int v_count = 0;

#ifdef __linux__
  for (int i = 0; i < 32; ++i) {
    char dev[32];
    snprintf(dev, sizeof(dev), "/dev/video%d", i);
    int fd = open(dev, O_RDONLY | O_NONBLOCK);
    if (fd < 0) continue;

    struct v4l2_capability cap;
    memset(&cap, 0, sizeof(cap));
    if (ioctl(fd, VIDIOC_QUERYCAP, &cap) == 0) {
      uint32_t caps = (cap.capabilities & V4L2_CAP_DEVICE_CAPS) ? cap.device_caps : cap.capabilities;
      if (caps & V4L2_CAP_VIDEO_CAPTURE) {
        if (v_count > 0) putchar(',');
        char label[128];
        snprintf(label, sizeof(label), "%s (%s)", (const char *)cap.card, dev);
        printf("{\"id\":");
        json_print_escaped(dev);
        printf(",\"label\":");
        json_print_escaped(label);
        printf("}");
        v_count++;
      }
    }
    close(fd);
  }
#endif

  printf("],\"audio\":[");
  int a_count = 0;

#ifdef __linux__
  FILE *fp = fopen("/proc/asound/cards", "r");
  if (fp) {
    char line[256];
    while (fgets(line, sizeof(line), fp)) {
      int card_idx = -1;
      char rest[200] = {0};
      if (sscanf(line, " %d [%*[^]]]: %199[^\n]", &card_idx, rest) == 2 && card_idx >= 0) {
        char id[32];
        snprintf(id, sizeof(id), "hw:%d,0", card_idx);
        if (a_count > 0) putchar(',');
        printf("{\"id\":");
        json_print_escaped(id);
        printf(",\"label\":");
        json_print_escaped(rest);
        printf("}");
        a_count++;
      }
    }
    fclose(fp);
  }
#endif

  printf("]}\n");
  fflush(stdout);
  return 0;
}

#ifdef __linux__
/*
 * Runs a short-lived child and captures its merged stdout/stderr into `out`.
 * Every waiter is bounded: the child is killed (whole process group) when the
 * deadline expires, so a hanging GPU probe can never wedge the engine or the
 * UI that is waiting for its JSON reply.
 *
 * Returns 0 when the child exited with status 0, 1 on a non-zero exit,
 * 2 when the deadline expired (child killed).
 */
static int run_child_capture(const char *const argv[], int timeout_ms, char *out, size_t out_sz,
                             int *exit_code) {
  if (out && out_sz) out[0] = '\0';
  if (exit_code) *exit_code = -1;

  int pipefd[2];
  if (pipe(pipefd) != 0) return 1;

  pid_t pid = fork();
  if (pid < 0) {
    close(pipefd[0]);
    close(pipefd[1]);
    return 1;
  }
  if (pid == 0) {
    child_enter_own_group();
    dup2(pipefd[1], STDOUT_FILENO);
    dup2(pipefd[1], STDERR_FILENO);
    close(pipefd[0]);
    close(pipefd[1]);
    int null_fd = open("/dev/null", O_RDONLY);
    if (null_fd >= 0) {
      dup2(null_fd, STDIN_FILENO);
      close(null_fd);
    }
    execvp(argv[0], (char *const *)argv);
    _exit(127);
  }

  close(pipefd[1]);
  setpgid(pid, pid);
  g_child_pid = pid;
  int flags = fcntl(pipefd[0], F_GETFL, 0);
  if (flags >= 0) fcntl(pipefd[0], F_SETFL, flags | O_NONBLOCK);

  size_t used = 0;
  double deadline = now_ms() + (timeout_ms > 0 ? timeout_ms : 3000);
  int reaped = 0;
  int status = 0;
  int timed_out = 0;

  for (;;) {
    struct pollfd pfd;
    pfd.fd = pipefd[0];
    pfd.events = POLLIN;
    pfd.revents = 0;
    (void)poll(&pfd, 1, 50);

    /* Drain whatever is available, keeping a bounded tail. */
    for (;;) {
      char chunk[512];
      ssize_t n = read(pipefd[0], chunk, sizeof(chunk));
      if (n <= 0) break;
      if (out && out_sz > 1 && used < out_sz - 1) {
        size_t room = out_sz - 1 - used;
        size_t copy = (size_t)n < room ? (size_t)n : room;
        memcpy(out + used, chunk, copy);
        used += copy;
        out[used] = '\0';
      }
    }

    pid_t rc = waitpid(pid, &status, WNOHANG);
    if (rc == pid) {
      reaped = 1;
    } else if (rc < 0 && errno != EINTR) {
      reaped = 1;
      status = 0;
    }

    if (reaped) {
      /* Final drain so the reason text is complete. */
      for (;;) {
        char chunk[512];
        ssize_t n = read(pipefd[0], chunk, sizeof(chunk));
        if (n <= 0) break;
        if (out && out_sz > 1 && used < out_sz - 1) {
          size_t room = out_sz - 1 - used;
          size_t copy = (size_t)n < room ? (size_t)n : room;
          memcpy(out + used, chunk, copy);
          used += copy;
          out[used] = '\0';
        }
      }
      break;
    }

    if (now_ms() > deadline) {
      timed_out = 1;
      signal_child(pid, SIGKILL);
      for (int attempts = 0; attempts < 40; ++attempts) {
        pid_t kill_rc = waitpid(pid, &status, WNOHANG);
        if (kill_rc == pid || (kill_rc < 0 && errno != EINTR)) break;
        struct timespec pause = { 0, 25 * 1000 * 1000 };
        nanosleep(&pause, NULL);
      }
      break;
    }
  }

  close(pipefd[0]);
  g_child_pid = -1;

  int code = (WIFEXITED(status) ? WEXITSTATUS(status) : -1);
  if (exit_code) *exit_code = code;
  if (timed_out) return 2;
  return code == 0 ? 0 : 1;
}

static const char *find_vaapi_render_node(void) {
  static const char *nodes[] = {
    "/dev/dri/renderD128", "/dev/dri/renderD129", "/dev/dri/renderD130",
    "/dev/dri/renderD131", "/dev/dri/card0"
  };
  for (size_t i = 0; i < sizeof(nodes) / sizeof(nodes[0]); ++i) {
    if (access(nodes[i], R_OK | W_OK) == 0) return nodes[i];
  }
  return NULL;
}

/*
 * VA-API rate control must match OBS: CBR if the driver supports it, else VBR,
 * else CQP.  Requesting an unsupported -rc_mode makes FFmpeg fail, so the
 * probe below tries each mode in order and caches the first that encodes.
 * These flags are mirrored in electron/encoder-config.cjs.
 */
static int append_vaapi_rate_control_args(const char **args, int a, const char *mode,
                                          const char *br_arg) {
  if (strcmp(mode, "CQP") == 0) {
    args[a++] = "-rc_mode"; args[a++] = "CQP";
    args[a++] = "-qp"; args[a++] = "20";
    args[a++] = "-bf"; args[a++] = "0";
  } else if (strcmp(mode, "VBR") == 0) {
    args[a++] = "-rc_mode"; args[a++] = "VBR";
    args[a++] = "-b:v"; args[a++] = br_arg;
    args[a++] = "-bufsize"; args[a++] = br_arg;
    args[a++] = "-rc_init_occupancy"; args[a++] = br_arg;
    args[a++] = "-bf"; args[a++] = "0";
  } else {
    args[a++] = "-rc_mode"; args[a++] = "CBR";
    args[a++] = "-b:v"; args[a++] = br_arg;
    args[a++] = "-maxrate"; args[a++] = br_arg;
    args[a++] = "-bufsize"; args[a++] = br_arg;
    args[a++] = "-rc_init_occupancy"; args[a++] = br_arg;
    args[a++] = "-bf"; args[a++] = "0";
  }
  return a;
}

static char g_vaapi_rc_mode[8] = {0};
static char g_vaapi_rc_ffmpeg[1024] = {0};

static const char *vaapi_rate_control_for(const char *ffmpeg_bin) {
  if (g_vaapi_rc_mode[0] && ffmpeg_bin &&
      strcmp(g_vaapi_rc_ffmpeg, ffmpeg_bin) == 0) {
    return g_vaapi_rc_mode;
  }
  return NULL;
}

static int encoder_is_hardware(const char *encoder) {
  if (!encoder) return 0;
  return strcmp(encoder, "libx264") != 0 && strcmp(encoder, "libx265") != 0 &&
         strcmp(encoder, "aac") != 0;
}

/*
 * Proves that an encoder initialises by encoding a handful of synthetic
 * frames.  Merely appearing in `ffmpeg -encoders` is not enough: NVENC/QSV/AMF
 * are listed by every build regardless of the GPU in the machine, and a
 * missing /dev/dri node makes VA-API fail at filter-graph setup.
 *
 * `reason` receives a human-readable explanation, which the UI shows instead
 * of a bare "unavailable".
 */
static int probe_encoder(const char *ffmpeg_bin, const char *encoder, int timeout_ms,
                         char *reason, size_t reason_sz) {
  if (reason && reason_sz) reason[0] = '\0';
  if (!encoder || !encoder[0]) {
    if (reason && reason_sz) snprintf(reason, reason_sz, "No encoder name supplied.");
    return 0;
  }

  char log[1200];
  int exit_code = -1;
  int rc;

  if (strcmp(encoder, "h264_vaapi") == 0) {
    const char *node = find_vaapi_render_node();
    if (!node) {
      if (reason && reason_sz) {
        snprintf(reason, reason_sz,
                 "No VA-API device found (/dev/dri/renderD128). Install the GPU driver "
                 "and check that the user can open the render node.");
      }
      return 0;
    }
    static const char *modes[] = { "CBR", "VBR", "CQP" };
    int vaapi_ok = 0;
    for (size_t i = 0; i < sizeof(modes) / sizeof(modes[0]); ++i) {
      const char *argv[48];
      int n = 0;
      argv[n++] = ffmpeg_bin;
      argv[n++] = "-hide_banner";
      argv[n++] = "-loglevel";
      argv[n++] = "error";
      argv[n++] = "-vaapi_device";
      argv[n++] = node;
      argv[n++] = "-f";
      argv[n++] = "lavfi";
      argv[n++] = "-i";
      argv[n++] = "color=c=black:s=320x240:r=10";
      argv[n++] = "-t";
      argv[n++] = "0.3";
      argv[n++] = "-vf";
      argv[n++] = "format=nv12,hwupload";
      argv[n++] = "-c:v";
      argv[n++] = "h264_vaapi";
      argv[n++] = "-profile:v";
      argv[n++] = "high";
      n = append_vaapi_rate_control_args(argv, n, modes[i], "1000k");
      argv[n++] = "-g";
      argv[n++] = "20";
      argv[n++] = "-r";
      argv[n++] = "10";
      argv[n++] = "-f";
      argv[n++] = "null";
      argv[n++] = "-";
      argv[n] = NULL;
      rc = run_child_capture(argv, timeout_ms, log, sizeof(log), &exit_code);
      if (rc == 0) {
        snprintf(g_vaapi_rc_mode, sizeof(g_vaapi_rc_mode), "%s", modes[i]);
        snprintf(g_vaapi_rc_ffmpeg, sizeof(g_vaapi_rc_ffmpeg), "%s", ffmpeg_bin);
        vaapi_ok = 1;
        break;
      }
    }
    if (!vaapi_ok) {
      g_vaapi_rc_mode[0] = '\0';
      g_vaapi_rc_ffmpeg[0] = '\0';
    }
  } else {
    const char *argv[] = {
      ffmpeg_bin, "-hide_banner", "-loglevel", "error",
      "-f", "lavfi", "-i", "color=c=black:s=320x240:r=10",
      "-t", "0.3", "-c:v", encoder, "-f", "null", "-", NULL
    };
    rc = run_child_capture(argv, timeout_ms, log, sizeof(log), &exit_code);
  }

  if (rc == 0) {
    if (reason && reason_sz) snprintf(reason, reason_sz, "Encoder initialised successfully.");
    return 1;
  }

  if (reason && reason_sz) {
    if (rc == 2) {
      snprintf(reason, reason_sz,
               "Encoder probe timed out after %d ms; the driver did not initialise.",
               timeout_ms);
    } else {
      /* Flatten the first meaningful stderr line for the UI. */
      char flat[300];
      size_t o = 0;
      for (size_t i = 0; log[i] && o < sizeof(flat) - 1; ++i) {
        char c = log[i];
        if (c == '\n' || c == '\r' || c == '\t') {
          if (o > 0 && flat[o - 1] != ' ') flat[o++] = ' ';
          continue;
        }
        flat[o++] = c;
      }
      flat[o] = '\0';
      if (o == 0) {
        snprintf(reason, reason_sz, "ffmpeg exited with code %d while initialising the encoder.",
                 exit_code);
      } else {
        snprintf(reason, reason_sz, "%.280s", flat);
      }
    }
  }
  return 0;
}
#else
static int probe_encoder(const char *ffmpeg_bin, const char *encoder, int timeout_ms,
                         char *reason, size_t reason_sz) {
  (void)ffmpeg_bin;
  (void)encoder;
  (void)timeout_ms;
  if (reason && reason_sz) snprintf(reason, reason_sz, "Encoder probing requires Linux.");
  return 0;
}
static int encoder_is_hardware(const char *encoder) { (void)encoder; return 0; }
#endif

/* Reads the first line of `ffmpeg -version`, with a hard timeout. */
static void read_ffmpeg_version(const char *ffmpeg_bin, char *out, size_t out_sz) {
  if (out && out_sz) out[0] = '\0';
#ifdef __linux__
  char log[1024];
  int exit_code = -1;
  const char *argv[] = { ffmpeg_bin, "-hide_banner", "-version", NULL };
  if (run_child_capture(argv, 2500, log, sizeof(log), &exit_code) == 0) {
    size_t i = 0;
    while (log[i] && log[i] != '\n' && log[i] != '\r' && i + 1 < out_sz) {
      out[i] = log[i];
      i += 1;
    }
    out[i] = '\0';
  }
#endif
}

static int cmd_probe_encoder(const char *ffmpeg_override, const char *encoder) {
  const char *ff = resolve_ffmpeg_path(ffmpeg_override);
  char reason[512];
  int available = probe_encoder(ff, encoder, 4000, reason, sizeof(reason));
  printf("{\"ok\":true,\"encoders\":[");
  if (available) json_print_escaped(encoder);
  printf("],\"encoder\":");
  json_print_escaped(encoder);
  printf(",\"available\":%s,\"hardware\":%s,\"reason\":",
         available ? "true" : "false", encoder_is_hardware(encoder) ? "true" : "false");
  json_print_escaped(reason);
  printf("}\n");
  fflush(stdout);
  return available ? 0 : 1;
}

static int cmd_detect_encoders(const char *ffmpeg_override) {
  const char *ff = resolve_ffmpeg_path(ffmpeg_override);
  char version[256];
  read_ffmpeg_version(ff, version, sizeof(version));

  static const char *candidates[] = {
    "libx264", "h264_nvenc", "h264_qsv", "h264_vaapi", "h264_amf", "h264_v4l2m2m"
  };
  const size_t candidate_count = sizeof(candidates) / sizeof(candidates[0]);
  char reasons[6][512];
  int available[6];
  int tested[6];
  memset(reasons, 0, sizeof(reasons));
  memset(available, 0, sizeof(available));
  memset(tested, 0, sizeof(tested));

  /* Sequential probes with a total budget.  Unavailable encoders normally
   * fail in well under a second; a stuck driver is killed by its own timeout. */
  double deadline = now_ms() + 12000.0;
  for (size_t i = 0; i < candidate_count; ++i) {
    if (now_ms() > deadline) {
      snprintf(reasons[i], sizeof(reasons[i]),
               "Detection budget exhausted before this encoder could be probed.");
      tested[i] = 0;
      continue;
    }
    tested[i] = 1;
    available[i] = probe_encoder(ff, candidates[i], 4000, reasons[i], sizeof(reasons[i]));
  }

  printf("{\"engine\":\"live_psalms_engine.c\",\"protocolVersion\":%d,"
         "\"ffmpeg\":{\"path\":", ENGINE_PROTOCOL_VERSION);
  json_print_escaped(ff);
  printf(",\"available\":%s,\"version\":", access(ff, X_OK) == 0 ? "true" : "false");
  json_print_escaped(version);
  printf("},\"encoders\":[");
  int first = 1;
  for (size_t i = 0; i < candidate_count; ++i) {
    if (!available[i]) continue;
    if (!first) putchar(',');
    first = 0;
    json_print_escaped(candidates[i]);
  }
  printf("],\"encoderDetails\":[");
  for (size_t i = 0; i < candidate_count; ++i) {
    if (i) putchar(',');
    printf("{\"name\":");
    json_print_escaped(candidates[i]);
    printf(",\"available\":%s,\"tested\":%s,\"hardware\":%s,\"reason\":",
           available[i] ? "true" : "false",
           tested[i] ? "true" : "false",
           encoder_is_hardware(candidates[i]) ? "true" : "false");
    json_print_escaped(reasons[i]);
    printf("}");
  }
  printf("],\"supported\":{\"resolutions\":[\"854x480\",\"1280x720\",\"1920x1080\","
         "\"2560x1440\",\"3840x2160\"],\"fps\":[24,25,30,50,60]}}\n");
  fflush(stdout);
  return 0;
}

/* Native C non-blocking TCP socket probe for RTMP/RTMPS server endpoints */
static int cmd_test_rtmp(const char *rtmp_url) {
#ifdef __linux__
  if (!rtmp_url || !rtmp_url[0]) {
    printf("{\"ok\":false,\"error\":\"Missing RTMP URL\"}\n");
    return 1;
  }
  int default_port = 1935;
  const char *p = rtmp_url;
  if (strncmp(p, "rtmps://", 8) == 0) {
    default_port = 443;
    p += 8;
  } else if (strncmp(p, "rtmp://", 7) == 0) {
    default_port = 1935;
    p += 7;
  } else if (strncmp(p, "srt://", 6) == 0) {
    default_port = 9000;
    p += 6;
  }

  char host[256] = {0};
  int port = default_port;
  const char *slash = strchr(p, '/');
  size_t host_port_len = slash ? (size_t)(slash - p) : strlen(p);
  if (host_port_len == 0 || host_port_len >= sizeof(host)) {
    printf("{\"ok\":false,\"error\":\"Invalid RTMP hostname\"}\n");
    return 1;
  }
  memcpy(host, p, host_port_len);
  host[host_port_len] = '\0';

  char *colon = strchr(host, ':');
  if (colon) {
    *colon = '\0';
    int parsed_port = atoi(colon + 1);
    if (parsed_port > 0 && parsed_port < 65536) port = parsed_port;
  }

  char port_str[16];
  snprintf(port_str, sizeof(port_str), "%d", port);

  struct addrinfo hints, *res = NULL;
  memset(&hints, 0, sizeof(hints));
  hints.ai_family = AF_UNSPEC;
  hints.ai_socktype = SOCK_STREAM;

  double t0 = now_ms();
  int gai = getaddrinfo(host, port_str, &hints, &res);
  if (gai != 0 || !res) {
    printf("{\"ok\":false,\"host\":");
    json_print_escaped(host);
    printf(",\"port\":%d,\"error\":", port);
    json_print_escaped(gai_strerror(gai));
    printf("}\n");
    return 1;
  }

  int sock = socket(res->ai_family, res->ai_socktype, res->ai_protocol);
  if (sock < 0) {
    freeaddrinfo(res);
    printf("{\"ok\":false,\"error\":\"Socket creation failed\"}\n");
    return 1;
  }

  int flags = fcntl(sock, F_GETFL, 0);
  fcntl(sock, F_SETFL, flags | O_NONBLOCK);

  int rc = connect(sock, res->ai_addr, res->ai_addrlen);
  if (rc < 0 && errno != EINPROGRESS) {
    close(sock);
    freeaddrinfo(res);
    printf("{\"ok\":false,\"host\":");
    json_print_escaped(host);
    printf(",\"port\":%d,\"error\":\"Immediate connect failure\"}\n", port);
    return 1;
  }

  fd_set wfds;
  FD_ZERO(&wfds);
  FD_SET(sock, &wfds);
  struct timeval tv;
  tv.tv_sec = 4;
  tv.tv_usec = 0;

  int sel = select(sock + 1, NULL, &wfds, NULL, &tv);
  if (sel <= 0) {
    close(sock);
    freeaddrinfo(res);
    printf("{\"ok\":false,\"host\":");
    json_print_escaped(host);
    printf(",\"port\":%d,\"error\":\"Connection timed out\"}\n", port);
    return 1;
  }

  int so_error = 0;
  socklen_t len = sizeof(so_error);
  getsockopt(sock, SOL_SOCKET, SO_ERROR, &so_error, &len);
  close(sock);
  freeaddrinfo(res);

  double latency = now_ms() - t0;
  if (so_error != 0) {
    printf("{\"ok\":false,\"host\":");
    json_print_escaped(host);
    printf(",\"port\":%d,\"error\":", port);
    json_print_escaped(strerror(so_error));
    printf("}\n");
    return 1;
  }

  printf("{\"ok\":true,\"engine\":\"live_psalms_engine.c\",\"host\":");
  json_print_escaped(host);
  printf(",\"port\":%d,\"latencyMs\":%.1f,\"message\":\"Connected to %s:%d (%.1f ms)\"}\n",
         port, latency, host, port, latency);
  fflush(stdout);
  return 0;
#else
  (void)rtmp_url;
  printf("{\"ok\":false,\"error\":\"POSIX sockets unavailable\"}\n");
  return 1;
#endif
}

static int cmd_benchmark(int width, int height, int frames) {
  if (width <= 0 || height <= 0 || frames <= 0) {
    fprintf(stderr, "Invalid benchmark arguments\n");
    return 1;
  }
  size_t pixels = (size_t)width * (size_t)height;
  size_t bytes = pixels * 4;
  uint8_t *dst = (uint8_t *)malloc(bytes);
  uint8_t *src = (uint8_t *)malloc(bytes);
  if (!dst || !src) {
    free(dst);
    free(src);
    fprintf(stderr, "Out of memory\n");
    return 1;
  }
  memset(dst, 24, bytes);
  for (size_t i = 0; i < pixels; ++i) {
    src[i * 4 + 0] = (uint8_t)(i & 0xFF);
    src[i * 4 + 1] = 128;
    src[i * 4 + 2] = 220;
    src[i * 4 + 3] = 180;
  }

  double t0 = now_ms();
  for (int f = 0; f < frames; ++f) {
    composite_rgba_over(dst, src, pixels, 220);
  }
  double elapsed = now_ms() - t0;
  if (elapsed < 0.001) elapsed = 0.001;

  double fps = ((double)frames * 1000.0) / elapsed;
  double mb_per_sec = (((double)bytes * (double)frames) / (1024.0 * 1024.0)) / (elapsed / 1000.0);

  printf("{\"ok\":true,\"width\":%d,\"height\":%d,\"frames\":%d,"
         "\"elapsedMs\":%.2f,\"fps\":%.1f,\"throughputMBps\":%.1f,\"simd\":\"%s\"}\n",
         width, height, frames, elapsed, fps, mb_per_sec,
#if defined(LP_HAVE_SSE2)
         "sse2"
#else
         "scalar"
#endif
  );
  fflush(stdout);

  free(dst);
  free(src);
  return 0;
}

static int read_exact(int fd, void *buf, size_t len) {
  uint8_t *p = (uint8_t *)buf;
  size_t remaining = len;
  while (remaining > 0) {
    ssize_t n = read(fd, p, remaining);
    if (n == 0) return 0; /* EOF */
    if (n < 0) {
      if (errno == EINTR) continue;
      return -1;
    }
    p += n;
    remaining -= (size_t)n;
  }
  return 1;
}

static int write_exact(int fd, const void *buf, size_t len) {
  const uint8_t *p = (const uint8_t *)buf;
  size_t remaining = len;
  while (remaining > 0) {
    ssize_t n = write(fd, p, remaining);
    if (n < 0) {
      if (errno == EINTR) continue;
      return -1;
    }
    p += n;
    remaining -= (size_t)n;
  }
  return 0;
}

#ifdef __linux__
/* `-progress pipe:2` writes one key=value pair per line and ends each report
 * with `progress=continue|end`.  These are accumulated here and emitted as one
 * stats event, which keeps the UI telemetry live even though FFmpeg only prints
 * its classic single-line report when stderr is a terminal. */
static struct {
  long frames;
  double fps;
  double bitrate_kbps;
  long dropped;
  double speed;
  double time_sec;
  int have;
} g_progress;

static int handle_progress_line(const char *line, int *announced_live) {
  if (strncmp(line, "frame=", 6) == 0) {
    g_progress.frames = strtol(line + 6, NULL, 10);
    g_progress.have = 1;
    return 1;
  }
  if (strncmp(line, "fps=", 4) == 0) {
    g_progress.fps = strtod(line + 4, NULL);
    g_progress.have = 1;
    return 1;
  }
  if (strncmp(line, "bitrate=", 8) == 0) {
    const char *v = line + 8;
    if (strncmp(v, "N/A", 3) != 0) g_progress.bitrate_kbps = strtod(v, NULL);
    g_progress.have = 1;
    return 1;
  }
  if (strncmp(line, "drop_frames=", 12) == 0) {
    g_progress.dropped = strtol(line + 12, NULL, 10);
    g_progress.have = 1;
    return 1;
  }
  if (strncmp(line, "speed=", 6) == 0) {
    const char *v = line + 6;
    if (strncmp(v, "N/A", 3) != 0) g_progress.speed = strtod(v, NULL);
    g_progress.have = 1;
    return 1;
  }
  if (strncmp(line, "out_time_us=", 12) == 0) {
    g_progress.time_sec = strtod(line + 12, NULL) / 1000000.0;
    g_progress.have = 1;
    return 1;
  }
  if (strncmp(line, "out_time_ms=", 12) == 0) {
    /* Historical ffmpeg bug: out_time_ms is microseconds as well. */
    g_progress.time_sec = strtod(line + 12, NULL) / 1000000.0;
    g_progress.have = 1;
    return 1;
  }
  if (strncmp(line, "progress=", 9) == 0) {
    if (g_progress.have) {
      if (!*announced_live) {
        *announced_live = 1;
        printf("{\"event\":\"state\",\"state\":\"live\",\"engine\":\"live_psalms_engine.c\"}\n");
      }
      printf("{\"event\":\"stats\",\"frames\":%ld,\"fps\":%.1f,\"bitrateKbps\":%.1f,"
             "\"dropped\":%ld,\"speed\":%.2f,\"timeSeconds\":%.1f,\"source\":\"progress\"}\n",
             g_progress.frames, g_progress.fps, g_progress.bitrate_kbps,
             g_progress.dropped, g_progress.speed, g_progress.time_sec);
      fflush(stdout);
      g_progress.have = 0;
    }
    return 1;
  }
  return 0;
}

/* Parses a single FFmpeg stderr line and emits structured JSON telemetry on stdout */
static void parse_and_emit_ffmpeg_line(const char *line, int *announced_live, int *publish_attempted, char *last_err, size_t last_err_sz) {
  while (*line && isspace((unsigned char)*line)) line++;
  if (!*line) return;

  if (handle_progress_line(line, announced_live)) return;

  if (strstr(line, "Sending publish command") != NULL) {
    *publish_attempted = 1;
  }
  if (strstr(line, "error") || strstr(line, "Error") || strstr(line, "failed") ||
      strstr(line, "Failed") || strstr(line, "refused") || strstr(line, "denied") ||
      strstr(line, "handshake") || strstr(line, "timed out") || strstr(line, "End of file")) {
    snprintf(last_err, last_err_sz, "%.*s", (int)(last_err_sz - 1), line);
  }

  const char *p_frame = strstr(line, "frame=");
  const char *p_fps = strstr(line, "fps=");
  const char *p_br = strstr(line, "bitrate=");
  const char *p_drop = strstr(line, "drop=");
  const char *p_speed = strstr(line, "speed=");
  const char *p_time = strstr(line, "time=");

  if (p_frame || p_fps || p_br) {
    long frames = 0;
    double fps = 0.0;
    double bitrate_kbps = 0.0;
    long dropped = 0;
    double speed = 0.0;
    double time_sec = 0.0;

    if (p_frame) frames = strtol(p_frame + 6, NULL, 10);
    if (p_fps) fps = strtod(p_fps + 4, NULL);
    if (p_br) {
      const char *v = p_br + 8;
      while (*v && isspace((unsigned char)*v)) v++;
      if (strncmp(v, "N/A", 3) != 0) bitrate_kbps = strtod(v, NULL);
    }
    if (p_drop) dropped = strtol(p_drop + 5, NULL, 10);
    if (p_speed) {
      const char *v = p_speed + 6;
      while (*v && isspace((unsigned char)*v)) v++;
      if (strncmp(v, "N/A", 3) != 0) speed = strtod(v, NULL);
    }
    if (p_time) {
      int hh = 0, mm = 0;
      double ss = 0.0;
      if (sscanf(p_time + 5, "%d:%d:%lf", &hh, &mm, &ss) == 3) {
        time_sec = hh * 3600.0 + mm * 60.0 + ss;
      }
    }

    if (!*announced_live) {
      *announced_live = 1;
      printf("{\"event\":\"state\",\"state\":\"live\",\"engine\":\"live_psalms_engine.c\"}\n");
    }
    printf("{\"event\":\"stats\",\"frames\":%ld,\"fps\":%.1f,\"bitrateKbps\":%.1f,"
           "\"dropped\":%ld,\"speed\":%.2f,\"timeSeconds\":%.1f}\n",
           frames, fps, bitrate_kbps, dropped, speed, time_sec);
    fflush(stdout);
    return;
  }

  printf("{\"event\":\"log\",\"message\":");
  json_print_escaped(line);
  printf("}\n");
  fflush(stdout);
}

/* ── FFmpeg supervisor ──────────────────────────────────────────────────
 *
 * The previous supervisor read a 256 KiB chunk from stdin and then wrote it to
 * the child with a blocking write().  When FFmpeg stopped draining its stdin
 * (a slow encoder, a congested RTMP socket, a full muxing queue) that write
 * blocked, so the stderr pipe stopped being drained; once FFmpeg filled its
 * stderr pipe it blocked writing there, and neither side could make progress.
 * That is a textbook two-pipe deadlock and it froze the whole broadcast.
 *
 * This supervisor is a single poll() loop over three descriptors:
 *
 *   stdin  (readable)  -> bounded relay buffer -> child stdin (writable)
 *   child stderr (readable) -> parsed JSON telemetry, always drained
 *
 * Neither direction ever blocks.  If FFmpeg stops consuming, the relay buffer
 * fills, we stop reading stdin (normal backpressure to the producer) and keep
 * draining stderr.  Every phase has a deadline, and shutdown escalates
 * SIGINT -> SIGKILL with a reaping wait at each step.
 */

static void set_nonblocking(int fd) {
  int flags = fcntl(fd, F_GETFL, 0);
  if (flags >= 0) fcntl(fd, F_SETFL, flags | O_NONBLOCK);
}

static int wait_child_wnohang(pid_t pid, int *status_out) {
  int status = 0;
  pid_t rc = waitpid(pid, &status, WNOHANG);
  if (rc == pid) {
    if (status_out) *status_out = status;
    return 1;
  }
  if (rc < 0) {
    if (errno == EINTR) return 0;
    if (status_out) *status_out = 0;
    return 1; /* already reaped elsewhere: treat as exited */
  }
  return 0;
}

/* Drains up to one page of stderr and parses complete lines.
 * Returns 1 when bytes were read, 0 when the pipe is empty, -1 on EOF. */
static int drain_stderr(int fd, char *accum, size_t accum_cap, size_t *accum_len,
                        int *announced_live, int *publish_attempted,
                        char *last_err, size_t last_err_sz) {
  char tmp[2048];
  ssize_t n = read(fd, tmp, sizeof(tmp));
  if (n == 0) return -1;
  if (n < 0) {
    if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) return 0;
    return -1;
  }
  for (ssize_t i = 0; i < n; ++i) {
    char c = tmp[i];
    if (c == '\n' || c == '\r') {
      if (*accum_len > 0) {
        accum[*accum_len] = '\0';
        parse_and_emit_ffmpeg_line(accum, announced_live, publish_attempted, last_err, last_err_sz);
        *accum_len = 0;
      }
    } else if (*accum_len + 1 < accum_cap) {
      accum[(*accum_len)++] = c;
    }
  }
  return 1;
}

static void terminate_process_group(pid_t pid, int sig) {
  signal_child(pid, sig);
}

static int supervise_ffmpeg_process(pid_t pid, int child_stdin_fd, int child_stderr_fd) {
  enum {
    SUP_RUN = 0,
    SUP_DRAIN,
    SUP_WAIT_EXIT,
    SUP_SIGINT_WAIT,
    SUP_SIGKILL_WAIT
  };
  enum {
    STOP_REASON_NONE = 0,
    STOP_REASON_INPUT_EOF,
    STOP_REASON_OPERATOR,
    STOP_REASON_STARTUP_FAILED,
    STOP_REASON_STALLED,
    STOP_REASON_CHILD_INPUT_CLOSED,
    STOP_REASON_SUPERVISOR_ERROR
  };

  g_child_pid = pid;
  g_defer_child_signal = 1;

  int stdin_open = 1;                       /* our own stdin (renderer) */
  int input_eof = 0;
  int relay_input_enabled = 1;
  int to_child_open = (child_stdin_fd >= 0);
  int stderr_open = (child_stderr_fd >= 0);

  if (to_child_open) set_nonblocking(child_stdin_fd);
  if (stderr_open) set_nonblocking(child_stderr_fd);

  size_t relay_cap = RELAY_BUFFER_BYTES;
  uint8_t *relay = (uint8_t *)malloc(relay_cap);
  if (!relay) {
    relay_cap = 64 * 1024;
    relay = (uint8_t *)malloc(relay_cap);
  }
  if (!relay) {
    if (to_child_open) close(child_stdin_fd);
    if (stderr_open) close(child_stderr_fd);
    if (!wait_child_wnohang(pid, NULL)) terminate_process_group(pid, SIGKILL);
    printf("{\"event\":\"state\",\"state\":\"error\",\"error\":\"Out of memory starting the encoder.\"}\n");
    fflush(stdout);
    return 1;
  }
  size_t relay_len = 0;

  printf("{\"event\":\"state\",\"state\":\"connecting\",\"engine\":\"live_psalms_engine.c\","
         "\"pid\":%d,\"relayBytes\":%zu}\n", (int)pid, relay_cap);
  fflush(stdout);

  int announced_live = 0;
  int publish_attempted = 0;
  char last_err[512] = {0};
  char stderr_accum[4096];
  size_t stderr_len = 0;

  double started = now_ms();
  double startup_deadline = started + STARTUP_TIMEOUT_MS;
  double relay_since = started;
  double last_delivery = started;
  double drain_deadline = 0;
  double exit_deadline = 0;
  double escalation_deadline = 0;

  int phase = SUP_RUN;
  int shutdown_started = 0;
  int shutdown_reason = STOP_REASON_NONE;
  int startup_failed = 0;
  int stalled = 0;
  int sigint_sent = 0;
  int sigkill_sent = 0;
  int drain_timeout = 0;
  int relay_lost = 0;
  int child_closed_stdin_unexpected = 0;
  int exit_watchdog_fired = 0;
  int poll_error = 0;
  int backpressure = 0;
  int exit_status = 0;
  int reaped = 0;
  unsigned long long bytes_from_producer = 0;
  unsigned long long bytes_to_encoder = 0;

  while (!reaped) {
    if (wait_child_wnohang(pid, &exit_status)) {
      reaped = 1;
      break;
    }

    double now = now_ms();

    /* Startup and input-drain watchdogs are independent: neither depends on
     * FFmpeg writing stderr, and a stderr flood cannot mask a stalled relay. */
    if (phase == SUP_RUN && !shutdown_started && !g_stop_requested && !input_eof) {
      double queued_since = last_delivery > relay_since ? last_delivery : relay_since;
      if (bytes_to_encoder == 0 && relay_len == 0 && now >= startup_deadline) {
        startup_failed = 1;
        printf("{\"event\":\"log\",\"message\":\"Encoder did not start within %d ms; stopping it.\"}\n",
               STARTUP_TIMEOUT_MS);
        fflush(stdout);
      } else if (relay_len > 0 && to_child_open && now - queued_since > STALL_TIMEOUT_MS) {
        stalled = 1;
        printf("{\"event\":\"log\",\"message\":\"Encoder stopped consuming data (%zu bytes queued); stopping it.\"}\n",
               relay_len);
        fflush(stdout);
      }
    }

    /* Start one bounded shutdown sequence.  An operator stop or input EOF is a
     * graceful drain; startup/stall failures escalate immediately because the
     * encoder is known not to be consuming media. */
    if (!shutdown_started && (g_stop_requested || input_eof || startup_failed || stalled)) {
      shutdown_started = 1;
      relay_input_enabled = 0;
      if (shutdown_reason == STOP_REASON_NONE) {
        if (startup_failed) shutdown_reason = STOP_REASON_STARTUP_FAILED;
        else if (stalled) shutdown_reason = STOP_REASON_STALLED;
        else if (g_stop_requested) shutdown_reason = STOP_REASON_OPERATOR;
        else shutdown_reason = STOP_REASON_INPUT_EOF;
      }
      if (!to_child_open && relay_len > 0) {
        relay_lost = 1;
        relay_len = 0;
      }
      if (startup_failed || stalled) {
        if (relay_len == 0 && to_child_open) {
          close(child_stdin_fd);
          child_stdin_fd = -1;
          to_child_open = 0;
        }
        phase = SUP_SIGINT_WAIT;
        signal_child(pid, SIGINT);
        sigint_sent = 1;
        escalation_deadline = now + TERM_GRACE_MS;
      } else if (relay_len > 0 && to_child_open) {
        phase = SUP_DRAIN;
        drain_deadline = now + SHUTDOWN_GRACE_MS;
      } else {
        if (to_child_open) {
          close(child_stdin_fd);
          child_stdin_fd = -1;
          to_child_open = 0;
        }
        phase = SUP_WAIT_EXIT;
        exit_deadline = now + SHUTDOWN_GRACE_MS;
      }
    }

    /* Input-drain watchdog: queued media gets a bounded window to reach FFmpeg
     * before stdin is closed or the encoder is signalled. */
    if (phase == SUP_DRAIN) {
      if (relay_len == 0) {
        if (to_child_open) {
          close(child_stdin_fd);
          child_stdin_fd = -1;
          to_child_open = 0;
        }
        phase = SUP_WAIT_EXIT;
        exit_deadline = now + SHUTDOWN_GRACE_MS;
      } else if (now >= drain_deadline) {
        drain_timeout = 1;
        printf("{\"event\":\"log\",\"message\":\"Encoder did not drain queued media within %d ms; stopping it.\"}\n",
               SHUTDOWN_GRACE_MS);
        fflush(stdout);
        phase = SUP_SIGINT_WAIT;
        signal_child(pid, SIGINT);
        sigint_sent = 1;
        escalation_deadline = now + TERM_GRACE_MS;
      }
    }

    /* Process-exit watchdog: after stdin has been closed, FFmpeg gets a fixed
     * window to exit.  Continued logging must not extend this independent
     * watchdog forever. */
    if (phase == SUP_WAIT_EXIT && now >= exit_deadline) {
      exit_watchdog_fired = 1;
      printf("{\"event\":\"log\",\"message\":\"Encoder did not exit within %d ms after its input closed; stopping it.\"}\n",
             SHUTDOWN_GRACE_MS);
      fflush(stdout);
      phase = SUP_SIGINT_WAIT;
      signal_child(pid, SIGINT);
      sigint_sent = 1;
      escalation_deadline = now + TERM_GRACE_MS;
    }

    if (phase == SUP_SIGINT_WAIT && now >= escalation_deadline) {
      printf("{\"event\":\"log\",\"message\":\"Encoder did not stop after SIGINT; sending SIGKILL.\"}\n");
      fflush(stdout);
      phase = SUP_SIGKILL_WAIT;
      signal_child(pid, SIGKILL);
      sigkill_sent = 1;
      escalation_deadline = now + KILL_GRACE_MS;
    } else if (phase == SUP_SIGKILL_WAIT && now >= escalation_deadline) {
      printf("{\"event\":\"log\",\"message\":\"Encoder process %d could not be reaped after SIGKILL.\"}\n",
             (int)pid);
      fflush(stdout);
      break;
    }

    struct pollfd fds[3];
    int nfds = 0;
    int idx_producer = -1;
    int idx_encoder = -1;
    int idx_stderr = -1;

    if (phase == SUP_RUN && relay_input_enabled && stdin_open && !input_eof && relay_len < relay_cap) {
      fds[nfds].fd = STDIN_FILENO;
      fds[nfds].events = POLLIN;
      fds[nfds].revents = 0;
      idx_producer = nfds++;
    }
    if (to_child_open && relay_len > 0) {
      fds[nfds].fd = child_stdin_fd;
      fds[nfds].events = POLLOUT;
      fds[nfds].revents = 0;
      idx_encoder = nfds++;
    }
    if (stderr_open) {
      fds[nfds].fd = child_stderr_fd;
      fds[nfds].events = POLLIN;
      fds[nfds].revents = 0;
      idx_stderr = nfds++;
    }

    if (nfds == 0) {
      struct timespec pause = { 0, 50 * 1000 * 1000 };
      nanosleep(&pause, NULL);
      continue;
    }

    int ready = poll(fds, (nfds_t)nfds, 100);
    if (ready < 0) {
      if (errno == EINTR) continue;
      poll_error = 1;
      break;
    }
    if (ready == 0) continue;

    if (idx_producer >= 0) {
      short revents = fds[idx_producer].revents;
      if (revents & (POLLIN | POLLHUP | POLLERR)) {
        size_t space = relay_cap - relay_len;
        if (space > STREAM_CHUNK_SIZE) space = STREAM_CHUNK_SIZE;
        if (space > 0) {
          ssize_t n = read(STDIN_FILENO, relay + relay_len, space);
          if (n > 0) {
            if (relay_len == 0) relay_since = now;
            relay_len += (size_t)n;
            bytes_from_producer += (unsigned long long)n;
          } else if (n == 0) {
            stdin_open = 0;
            input_eof = 1;
            relay_input_enabled = 0;
          } else if (errno != EAGAIN && errno != EWOULDBLOCK && errno != EINTR) {
            stdin_open = 0;
            input_eof = 1;
            relay_input_enabled = 0;
          }
        }
      }
    }

    if (idx_encoder >= 0) {
      short revents = fds[idx_encoder].revents;
      if (revents & (POLLOUT | POLLERR | POLLHUP)) {
        ssize_t n = write(child_stdin_fd, relay, relay_len);
        if (n > 0) {
          bytes_to_encoder += (unsigned long long)n;
          last_delivery = now;
          relay_len -= (size_t)n;
          if (relay_len > 0) memmove(relay, relay + n, relay_len);
          if (backpressure && relay_len < relay_cap / 2) {
            backpressure = 0;
            printf("{\"event\":\"log\",\"message\":\"Encoder backpressure cleared.\"}\n");
            fflush(stdout);
          }
          if (relay_len == 0 && to_child_open && phase != SUP_RUN) {
            close(child_stdin_fd);
            child_stdin_fd = -1;
            to_child_open = 0;
          }
          if (relay_len == 0 && phase == SUP_DRAIN) {
            phase = SUP_WAIT_EXIT;
            exit_deadline = now + SHUTDOWN_GRACE_MS;
          }
        } else if (n < 0 && errno != EAGAIN && errno != EWOULDBLOCK && errno != EINTR) {
          /* Encoder closed its stdin (it is exiting). Keep draining stderr. */
          int had_pending = relay_len > 0;
          close(child_stdin_fd);
          child_stdin_fd = -1;
          to_child_open = 0;
          if (had_pending) {
            relay_lost = 1;
            relay_len = 0;
          }
          if (phase == SUP_RUN || phase == SUP_DRAIN) {
            if (phase == SUP_RUN) {
              child_closed_stdin_unexpected = 1;
              if (!shutdown_started) {
                shutdown_started = 1;
                shutdown_reason = STOP_REASON_CHILD_INPUT_CLOSED;
                relay_input_enabled = 0;
              }
            }
            phase = SUP_WAIT_EXIT;
            exit_deadline = now + SHUTDOWN_GRACE_MS;
          }
        }
      }
    }

    if (idx_stderr >= 0) {
      short revents = fds[idx_stderr].revents;
      if (revents & (POLLIN | POLLHUP | POLLERR)) {
        int drained = drain_stderr(child_stderr_fd, stderr_accum, sizeof(stderr_accum), &stderr_len,
                                   &announced_live, &publish_attempted, last_err, sizeof(last_err));
        if (drained < 0) {
          close(child_stderr_fd);
          child_stderr_fd = -1;
          stderr_open = 0;
        }
      }
    }

    if (!backpressure && relay_len >= RELAY_HIGH_WATER) {
      backpressure = 1;
      printf("{\"event\":\"log\",\"message\":\"Encoder is not consuming input; pausing the producer (backpressure).\"}\n");
      fflush(stdout);
    }
  }

  /* Final stderr drain: ffmpeg writes its exit reason in the last lines. */
  if (stderr_open) {
    for (int i = 0; i < 64; ++i) {
      int drained = drain_stderr(child_stderr_fd, stderr_accum, sizeof(stderr_accum), &stderr_len,
                                 &announced_live, &publish_attempted, last_err, sizeof(last_err));
      if (drained <= 0) break;
    }
    if (stderr_len > 0) {
      stderr_accum[stderr_len] = '\0';
      parse_and_emit_ffmpeg_line(stderr_accum, &announced_live, &publish_attempted, last_err, sizeof(last_err));
      stderr_len = 0;
    }
    close(child_stderr_fd);
    child_stderr_fd = -1;
    stderr_open = 0;
  }
  if (to_child_open) {
    if (relay_len > 0) relay_lost = 1;
    close(child_stdin_fd);
    child_stdin_fd = -1;
    to_child_open = 0;
  }
  relay_len = 0;
  free(relay);
  relay = NULL;

  if (!reaped) {
    /* Bounded final kill/reap attempt.  Always escalate against the child's
     * process group, including the last-resort cleanup after a supervisor
     * poll error or a missed SIGKILL deadline. */
    signal_child(pid, SIGKILL);
    sigkill_sent = 1;
    for (int i = 0; i < 80 && !reaped; ++i) {
      struct timespec pause = { 0, 25 * 1000 * 1000 };
      nanosleep(&pause, NULL);
      if (wait_child_wnohang(pid, &exit_status)) reaped = 1;
    }
  }

  g_child_pid = -1;

  int exited = reaped && WIFEXITED(exit_status);
  int signaled = reaped && WIFSIGNALED(exit_status);
  int exit_code = exited ? WEXITSTATUS(exit_status) : -1;
  int term_signal = signaled ? WTERMSIG(exit_status) : 0;
  int expected_shutdown =
    shutdown_started &&
    (shutdown_reason == STOP_REASON_INPUT_EOF || shutdown_reason == STOP_REASON_OPERATOR);
  int forced = sigkill_sent;

  int failed = 0;
  if (!reaped) failed = 1;
  if (startup_failed || stalled) failed = 1;
  if (poll_error) failed = 1;
  if (forced) failed = 1;
  if (child_closed_stdin_unexpected) failed = 1;
  if (!shutdown_started) {
    if (reaped) failed = 1;  /* exited before any input EOF / stop request */
  } else if (reaped) {
    if (signaled) {
      int expected_signal =
        (term_signal == SIGINT && sigint_sent) ||
        (term_signal == SIGKILL && sigkill_sent);
      if (!expected_signal) failed = 1;
    } else if (exited) {
      if (exit_code != 0) {
        /* FFmpeg conventionally exits 255 after handling our SIGINT.  Any
         * other nonzero status is a real failure, even during shutdown. */
        if (!(sigint_sent && exit_code == 255)) failed = 1;
      }
    } else {
      failed = 1;
    }
  }

  const char *shutdown_reason_text =
    shutdown_reason == STOP_REASON_INPUT_EOF ? "input-eof" :
    shutdown_reason == STOP_REASON_OPERATOR ? "operator-stop" :
    shutdown_reason == STOP_REASON_STARTUP_FAILED ? "startup-failed" :
    shutdown_reason == STOP_REASON_STALLED ? "stalled" :
    shutdown_reason == STOP_REASON_CHILD_INPUT_CLOSED ? "child-input-closed" :
    shutdown_reason == STOP_REASON_SUPERVISOR_ERROR ? "supervisor-error" :
    "unexpected";

  char dynamic_error[256];
  const char *err_msg = "The native broadcast encoder exited unexpectedly.";
  int expected_termination =
    shutdown_started && expected_shutdown &&
    ((signaled && ((term_signal == SIGINT && sigint_sent) ||
                   (term_signal == SIGKILL && sigkill_sent))) ||
     (exited && (exit_code == 0 || (sigint_sent && exit_code == 255))));
  if (failed) {
    if (startup_failed) {
      err_msg = "The encoder did not start. Check the FFmpeg installation and the selected encoder.";
    } else if (stalled) {
      err_msg = "The encoder stopped consuming data. FFmpeg or the network destination is stalled.";
    } else if (!reaped) {
      err_msg = "The encoder process could not be reaped; a forced kill was sent.";
    } else if (poll_error) {
      err_msg = "The supervisor lost the ability to poll the encoder; it was stopped.";
    } else if (!expected_termination && exited && exit_code != 0) {
      if (publish_attempted) {
        err_msg = "The server rejected the stream. Check the stream key and that live streaming is enabled.";
      } else if (last_err[0]) {
        err_msg = last_err;
      } else {
        if (shutdown_started && expected_shutdown) {
          snprintf(dynamic_error, sizeof(dynamic_error),
                   "The encoder exited with code %d during shutdown.", exit_code);
        } else {
          snprintf(dynamic_error, sizeof(dynamic_error),
                   "The encoder exited unexpectedly with code %d.", exit_code);
        }
        err_msg = dynamic_error;
      }
    } else if (!expected_termination && signaled) {
      int expected_signal =
        (term_signal == SIGINT && sigint_sent) ||
        (term_signal == SIGKILL && sigkill_sent);
      if (!expected_signal) {
        snprintf(dynamic_error, sizeof(dynamic_error),
                 "The encoder was terminated unexpectedly by signal %d.", term_signal);
        err_msg = dynamic_error;
      } else if (forced) {
        err_msg = "The encoder did not stop gracefully and was force-terminated.";
      } else if (drain_timeout) {
        err_msg = "The encoder did not drain queued media during shutdown.";
      } else if (child_closed_stdin_unexpected) {
        err_msg = "The encoder closed its input unexpectedly.";
      } else if (relay_lost) {
        err_msg = "The encoder closed its input before queued media could be drained.";
      } else if (last_err[0]) {
        err_msg = last_err;
      }
    } else if (!shutdown_started && exited) {
      snprintf(dynamic_error, sizeof(dynamic_error),
               "The encoder exited unexpectedly with code %d before the input ended.", exit_code);
      err_msg = dynamic_error;
    } else if (forced) {
      err_msg = "The encoder did not stop gracefully and was force-terminated.";
    } else if (drain_timeout) {
      err_msg = "The encoder did not drain queued media during shutdown.";
    } else if (child_closed_stdin_unexpected) {
      err_msg = "The encoder closed its input unexpectedly.";
    } else if (relay_lost) {
      err_msg = "The encoder closed its input before queued media could be drained.";
    } else if (publish_attempted) {
      err_msg = "The server rejected the stream. Check the stream key and that live streaming is enabled.";
    } else if (last_err[0]) {
      err_msg = last_err;
    }
    printf("{\"event\":\"state\",\"state\":\"error\",\"code\":%d,\"signal\":%d,"
           "\"error\":", exit_code, term_signal);
    json_print_escaped(err_msg);
    printf(",\"startupFailed\":%s,\"stalled\":%s,\"reaped\":%s,"
           "\"signaled\":%s,\"exited\":%s,\"forced\":%s,\"shutdownExpected\":%s,"
           "\"shutdownReason\":\"%s\",\"drainTimeout\":%s,\"relayLost\":%s,"
           "\"exitWatchdog\":%s,\"bytesFromProducer\":%llu,\"bytesToEncoder\":%llu}\n",
           startup_failed ? "true" : "false",
           stalled ? "true" : "false",
           reaped ? "true" : "false",
           signaled ? "true" : "false",
           exited ? "true" : "false",
           forced ? "true" : "false",
           expected_shutdown ? "true" : "false",
           shutdown_reason_text,
           drain_timeout ? "true" : "false",
           relay_lost ? "true" : "false",
           exit_watchdog_fired ? "true" : "false",
           bytes_from_producer, bytes_to_encoder);
  } else {
    printf("{\"event\":\"state\",\"state\":\"ended\",\"code\":%d,\"signal\":%d,"
           "\"reaped\":%s,\"signaled\":%s,\"exited\":%s,\"forced\":%s,"
           "\"shutdownExpected\":%s,\"shutdownReason\":\"%s\","
           "\"drainTimeout\":%s,\"relayLost\":%s,\"exitWatchdog\":%s,"
           "\"bytesFromProducer\":%llu,\"bytesToEncoder\":%llu}\n",
           exit_code, term_signal,
           reaped ? "true" : "false",
           signaled ? "true" : "false",
           exited ? "true" : "false",
           forced ? "true" : "false",
           expected_shutdown ? "true" : "false",
           shutdown_reason_text,
           drain_timeout ? "true" : "false",
           relay_lost ? "true" : "false",
           exit_watchdog_fired ? "true" : "false",
           bytes_from_producer, bytes_to_encoder);
  }
  fflush(stdout);
  if (!failed) return 0;
  if (exited && exit_code > 0) return exit_code;
  if (signaled && term_signal > 0) return 128 + term_signal;
  return 1;
}


/* Parses "WxH" into even, validated dimensions.  Returns 0 on success. */
static int parse_resolution(const char *spec, int *width_out, int *height_out) {
  int w = 0, h = 0;
  if (!spec || sscanf(spec, "%dx%d", &w, &h) != 2) return -1;
  if (w < 320 || h < 180 || w > 7680 || h > 4320) return -1;
  *width_out = w & ~1;
  *height_out = h & ~1;
  return 0;
}

static int validate_fps(int fps) {
  return fps >= 1 && fps <= 120;
}

/* Builds the output filter chain.  Stream copy cannot scale, so the caller
 * must not ask for a filter in that case. */
static void build_video_filter(char *out, size_t out_sz, int width, int height, int fps,
                               const char *lut_path) {
  out[0] = '\0';
  size_t used = (size_t)snprintf(out, out_sz,
    "scale=%d:%d:force_original_aspect_ratio=decrease,"
    "pad=%d:%d:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=%d",
    width, height, width, height, fps);
  if (used >= out_sz) {
    out[out_sz - 1] = '\0';
    return;
  }
  if (lut_path && lut_path[0]) {
    snprintf(out + used, out_sz - used, ",lut3d=file='%s'", lut_path);
  }
}

/*
 * Native C Broadcast Scene Streamer:
 *   live_psalms_engine --stream-scene <ffmpeg_path> <rtmp_url> <WxH> <fps> <bitrate_kbps> <encoder> <copy_flag> <delay_ms> [lut_path]
 */
static int cmd_stream_scene(int argc, char **argv) {
#ifdef __linux__
  const char *ff = resolve_ffmpeg_path(argc > 2 ? argv[2] : NULL);
  const char *rtmp_url = (argc > 3) ? argv[3] : "";
  const char *res = (argc > 4) ? argv[4] : "1920x1080";
  int fps = (argc > 5) ? atoi(argv[5]) : 30;
  int bitrate = (argc > 6) ? atoi(argv[6]) : 6000;
  const char *encoder = (argc > 7 && argv[7][0]) ? argv[7] : "libx264";
  int copy_video = (argc > 8) ? atoi(argv[8]) : 0;
  int delay_ms = (argc > 9) ? atoi(argv[9]) : 0;
  const char *lut_path = (argc > 10) ? argv[10] : "";

  if (!rtmp_url[0]) {
    printf("{\"event\":\"state\",\"state\":\"error\",\"error\":\"Missing RTMP destination URL\"}\n");
    fflush(stdout);
    return 1;
  }

  int width = 0, height = 0;
  if (parse_resolution(res, &width, &height) != 0) {
    printf("{\"event\":\"state\",\"state\":\"error\",\"error\":");
    char msg[256];
    snprintf(msg, sizeof(msg), "Invalid output resolution '%s'. Use WxH between 320x180 and 7680x4320.", res);
    json_print_escaped(msg);
    printf("}\n");
    fflush(stdout);
    return 1;
  }
  if (!validate_fps(fps)) {
    printf("{\"event\":\"state\",\"state\":\"error\",\"error\":\"Invalid frame rate %d (1-120).\"}\n", fps);
    fflush(stdout);
    return 1;
  }
  if (bitrate < 400 || bitrate > 80000) {
    printf("{\"event\":\"state\",\"state\":\"error\",\"error\":\"Invalid bitrate %d kbps (400-80000).\"}\n", bitrate);
    fflush(stdout);
    return 1;
  }
  if (lut_path && lut_path[0]) {
    if (strstr(lut_path, "'") != NULL || access(lut_path, R_OK) != 0) {
      printf("{\"event\":\"state\",\"state\":\"error\",\"error\":\"The LUT file could not be read, or its path contains a quote.\"}\n");
      fflush(stdout);
      return 1;
    }
  }

  /* Resolve the encoder with real probes; never claim a hardware encoder that
   * cannot initialise on this machine. */
  const char *effective_enc = "libx264";
  char fallback_reason[512] = {0};
  if (!copy_video) {
    if (strcmp(encoder, "auto") == 0) {
      static const char *hw[] = {"h264_nvenc", "h264_qsv", "h264_vaapi", "h264_amf", "h264_v4l2m2m"};
      int found = 0;
      for (size_t i = 0; i < sizeof(hw) / sizeof(hw[0]); ++i) {
        char reason[512];
        if (probe_encoder(ff, hw[i], 4000, reason, sizeof(reason))) {
          effective_enc = hw[i];
          found = 1;
          break;
        }
      }
      if (!found) {
        effective_enc = "libx264";
        snprintf(fallback_reason, sizeof(fallback_reason),
                 "No hardware encoder initialised; using libx264 (CPU).");
      }
    } else if (strcmp(encoder, "libx264") != 0) {
      char reason[512];
      if (probe_encoder(ff, encoder, 4000, reason, sizeof(reason))) {
        effective_enc = encoder;
      } else {
        snprintf(fallback_reason, sizeof(fallback_reason), "%s", reason);
        printf("{\"event\":\"log\",\"message\":\"");
        fputs(encoder, stdout);
        printf(" is unavailable: ");
        json_print_escaped(reason);
        printf(" Falling back to libx264.\"}\n");
        fflush(stdout);
        effective_enc = "libx264";
      }
    }
  }

  char vaapi_rc_mode[8] = "CBR";
  if (!copy_video && strcmp(effective_enc, "h264_vaapi") == 0) {
    const char *rc = vaapi_rate_control_for(ff);
    if (!rc) {
      char rc_reason[512];
      if (probe_encoder(ff, "h264_vaapi", 4000, rc_reason, sizeof(rc_reason))) {
        rc = vaapi_rate_control_for(ff);
      }
    }
    if (rc) snprintf(vaapi_rc_mode, sizeof(vaapi_rc_mode), "%s", rc);
  }

  char filter[2048];
  build_video_filter(filter, sizeof(filter), width, height, fps, lut_path);
  if (!copy_video && strcmp(effective_enc, "h264_vaapi") == 0) {
    /* VA-API needs system memory uploaded into a VA-API surface first. */
    size_t used = strlen(filter);
    snprintf(filter + used, sizeof(filter) - used, ",format=nv12,hwupload");
  }

  if (g_stop_requested) return 1;
  int in_pipe[2];
  int err_pipe[2];
  if (pipe(in_pipe) != 0 || pipe(err_pipe) != 0) {
    perror("pipe");
    return 1;
  }

  g_defer_child_signal = 1;
  if (g_stop_requested) {
    g_defer_child_signal = 0;
    close(in_pipe[0]);
    close(in_pipe[1]);
    close(err_pipe[0]);
    close(err_pipe[1]);
    return 1;
  }
  pid_t pid = fork();
  if (pid < 0) {
    perror("fork");
    g_defer_child_signal = 0;
    close(in_pipe[0]);
    close(in_pipe[1]);
    close(err_pipe[0]);
    close(err_pipe[1]);
    return 1;
  }

  if (pid == 0) {
    child_enter_own_group();
    dup2(in_pipe[0], STDIN_FILENO);
    dup2(err_pipe[1], STDERR_FILENO);
    int null_fd = open("/dev/null", O_WRONLY);
    if (null_fd >= 0) {
      dup2(null_fd, STDOUT_FILENO);
      close(null_fd);
    }
    close(in_pipe[0]);
    close(in_pipe[1]);
    close(err_pipe[0]);
    close(err_pipe[1]);

    char br_arg[32], gop_arg[16], fps_arg[16], audio_filter[160], mid_arg[16];
    snprintf(br_arg, sizeof(br_arg), "%dk", bitrate);
    snprintf(gop_arg, sizeof(gop_arg), "%d", fps * 2);
    snprintf(fps_arg, sizeof(fps_arg), "%d", fps);
    /* Keep the AAC timeline monotonic when the capture device drops and comes
     * back: aresample absorbs the timestamp regression that would otherwise
     * make the muxer clamp every frame ("Non-monotonic DTS"). */
    if (delay_ms > 0) {
      snprintf(audio_filter, sizeof(audio_filter),
               "aresample=async=1,adelay=%d|%d", delay_ms, delay_ms);
    } else {
      snprintf(audio_filter, sizeof(audio_filter), "%s", "aresample=async=1");
    }
    /* Bound interleaving above the configured A/V offset, so the forced flush
     * can never fire while the audio is legitimately delayed. */
    snprintf(mid_arg, sizeof(mid_arg), "%d", 2000000 + delay_ms * 1000);

    const char *args[96];
    int a = 0;
    args[a++] = ff;
    args[a++] = "-hide_banner";
    args[a++] = "-loglevel";
    args[a++] = "info";
    args[a++] = "-progress";
    args[a++] = "pipe:2";
    args[a++] = "-f";
    args[a++] = "webm";
    args[a++] = "-fflags";
    args[a++] = "+genpts";
    args[a++] = "-i";
    args[a++] = "pipe:0";

    if (!copy_video) {
      args[a++] = "-fps_mode";
      args[a++] = "cfr";
      args[a++] = "-vf";
      args[a++] = filter;
    }

    if (copy_video) {
      args[a++] = "-c:v";
      args[a++] = "copy";
    } else if (strcmp(effective_enc, "h264_nvenc") == 0) {
      args[a++] = "-c:v"; args[a++] = "h264_nvenc";
      args[a++] = "-preset"; args[a++] = "p5";
      args[a++] = "-tune"; args[a++] = "hq";
      args[a++] = "-multipass"; args[a++] = "qres";
      args[a++] = "-rc"; args[a++] = "cbr";
      args[a++] = "-profile:v"; args[a++] = "high";
      args[a++] = "-bf"; args[a++] = "2";
      args[a++] = "-spatial-aq"; args[a++] = "1";
      args[a++] = "-aq-strength"; args[a++] = "8";
      args[a++] = "-b:v"; args[a++] = br_arg;
      args[a++] = "-maxrate"; args[a++] = br_arg;
      args[a++] = "-bufsize"; args[a++] = br_arg;
      args[a++] = "-pix_fmt"; args[a++] = "yuv420p";
      args[a++] = "-g"; args[a++] = gop_arg;
      args[a++] = "-r"; args[a++] = fps_arg;
    } else if (strcmp(effective_enc, "h264_qsv") == 0) {
      args[a++] = "-c:v"; args[a++] = "h264_qsv";
      args[a++] = "-preset"; args[a++] = "medium";
      args[a++] = "-profile:v"; args[a++] = "high";
      args[a++] = "-bf"; args[a++] = "3";
      args[a++] = "-async_depth"; args[a++] = "4";
      args[a++] = "-b:v"; args[a++] = br_arg;
      args[a++] = "-maxrate"; args[a++] = br_arg;
      args[a++] = "-bufsize"; args[a++] = br_arg;
      args[a++] = "-pix_fmt"; args[a++] = "nv12";
      args[a++] = "-g"; args[a++] = gop_arg;
      args[a++] = "-r"; args[a++] = fps_arg;
    } else if (strcmp(effective_enc, "h264_vaapi") == 0) {
      const char *node = find_vaapi_render_node();
      if (node) {
        args[a++] = "-vaapi_device"; args[a++] = node;
      }
      /* The filter chain uploads and formats for VA-API before h264_vaapi. */
      args[a++] = "-c:v"; args[a++] = "h264_vaapi";
      args[a++] = "-profile:v"; args[a++] = "high";
      a = append_vaapi_rate_control_args(args, a, vaapi_rc_mode, br_arg);
      args[a++] = "-g"; args[a++] = gop_arg;
      args[a++] = "-r"; args[a++] = fps_arg;
    } else if (strcmp(effective_enc, "h264_amf") == 0) {
      args[a++] = "-c:v"; args[a++] = "h264_amf";
      args[a++] = "-quality"; args[a++] = "quality";
      args[a++] = "-rc"; args[a++] = "cbr";
      args[a++] = "-profile:v"; args[a++] = "high";
      args[a++] = "-bf"; args[a++] = "2";
      args[a++] = "-b:v"; args[a++] = br_arg;
      args[a++] = "-maxrate"; args[a++] = br_arg;
      args[a++] = "-bufsize"; args[a++] = br_arg;
      args[a++] = "-pix_fmt"; args[a++] = "yuv420p";
      args[a++] = "-g"; args[a++] = gop_arg;
      args[a++] = "-r"; args[a++] = fps_arg;
    } else if (strcmp(effective_enc, "h264_v4l2m2m") == 0) {
      args[a++] = "-c:v"; args[a++] = "h264_v4l2m2m";
      args[a++] = "-b:v"; args[a++] = br_arg;
      args[a++] = "-maxrate"; args[a++] = br_arg;
      args[a++] = "-bufsize"; args[a++] = br_arg;
      args[a++] = "-g"; args[a++] = gop_arg;
      args[a++] = "-r"; args[a++] = fps_arg;
    } else {
      args[a++] = "-c:v"; args[a++] = "libx264";
      args[a++] = "-preset"; args[a++] = "veryfast";
      args[a++] = "-threads"; args[a++] = "0";
      args[a++] = "-profile:v"; args[a++] = "high";
      args[a++] = "-b:v"; args[a++] = br_arg;
      args[a++] = "-minrate"; args[a++] = br_arg;
      args[a++] = "-maxrate"; args[a++] = br_arg;
      args[a++] = "-bufsize"; args[a++] = br_arg;
      args[a++] = "-x264-params"; args[a++] = "nal-hrd=cbr:force-cfr=1:filler=1:sliced-threads=0";
      args[a++] = "-pix_fmt"; args[a++] = "yuv420p";
      args[a++] = "-g"; args[a++] = gop_arg;
      args[a++] = "-r"; args[a++] = fps_arg;
    }

    args[a++] = "-af";
    args[a++] = audio_filter;

    args[a++] = "-c:a"; args[a++] = "aac";
    args[a++] = "-b:a"; args[a++] = "192k";
    args[a++] = "-ar"; args[a++] = "48000";
    args[a++] = "-ac"; args[a++] = "2";
    /* Bound muxer interleaving: a dry audio stream must not hold video
     * indefinitely.  (0 would disable FFmpeg's forced flush entirely.) */
    args[a++] = "-max_interleave_delta"; args[a++] = mid_arg;
    args[a++] = "-y";
    args[a++] = "-rtmp_buffer"; args[a++] = "3000";
    args[a++] = "-rtmp_live"; args[a++] = "live";
    args[a++] = "-f"; args[a++] = "flv";
    args[a++] = rtmp_url;
    args[a] = NULL;

    execvp(ff, (char *const *)args);
    _exit(127);
  }

  close(in_pipe[0]);
  close(err_pipe[1]);
  setpgid(pid, pid);
  g_child_pid = pid;

  printf("{\"event\":\"config\",\"engine\":\"live_psalms_engine.c\",\"version\":\"%s\","
         "\"encoder\":", ENGINE_VERSION);
  json_print_escaped(effective_enc);
  printf(",\"encoderRequested\":");
  json_print_escaped(encoder);
  printf(",\"fallbackReason\":");
  json_print_escaped(fallback_reason);
  printf(",\"width\":%d,\"height\":%d,\"fps\":%d,\"bitrateKbps\":%d,"
         "\"copyVideo\":%s,\"resolutionApplied\":%s,\"audioDelayMs\":%d,\"filter\":",
         width, height, fps, bitrate,
         copy_video ? "true" : "false",
         copy_video ? "false" : "true",
         delay_ms);
  json_print_escaped(copy_video ? "" : filter);
  printf("}\n");
  if (copy_video) {
    printf("{\"event\":\"log\",\"message\":\"Stream copy cannot rescale or reframe; the output keeps the geometry produced by the renderer.\"}\n");
  }
  fflush(stdout);

  int rc = supervise_ffmpeg_process(pid, in_pipe[1], err_pipe[0]);
  g_defer_child_signal = 0;
  return rc;
#else
  (void)argc;
  (void)argv;
  return 1;
#endif
}
#endif /* outer __linux__ block for the supervisor and streamer */

/*
 * Native C Crash-Safe Broadcast Recorder:
 *   live_psalms_engine --record <ffmpeg_path> <file_path> <WxH> <fps> <bitrate_kbps> <audio_kbps> <ext>
 */
static int cmd_record(int argc, char **argv) {
#ifdef __linux__
  const char *ff = resolve_ffmpeg_path(argc > 2 ? argv[2] : NULL);
  const char *file_path = (argc > 3) ? argv[3] : "";
  const char *res = (argc > 4) ? argv[4] : "1920x1080";
  int fps = (argc > 5) ? atoi(argv[5]) : 30;
  int bitrate = (argc > 6) ? atoi(argv[6]) : 6000;
  int audio_br = (argc > 7) ? atoi(argv[7]) : 192;
  const char *ext = (argc > 8) ? argv[8] : "mp4";

  if (!file_path[0]) {
    fprintf(stderr, "Missing output recording path\n");
    return 1;
  }

  int w = 1920, h = 1080;
  if (parse_resolution(res, &w, &h) != 0) {
    fprintf(stderr, "Invalid recording resolution '%s'\n", res);
    return 1;
  }
  if (!validate_fps(fps)) {
    fprintf(stderr, "Invalid recording frame rate %d\n", fps);
    return 1;
  }
  if (bitrate < 400 || bitrate > 80000) {
    fprintf(stderr, "Invalid recording bitrate %d\n", bitrate);
    return 1;
  }

  if (g_stop_requested) return 1;
  int in_pipe[2];
  int err_pipe[2];
  if (pipe(in_pipe) != 0 || pipe(err_pipe) != 0) return 1;

  g_defer_child_signal = 1;
  if (g_stop_requested) {
    g_defer_child_signal = 0;
    close(in_pipe[0]);
    close(in_pipe[1]);
    close(err_pipe[0]);
    close(err_pipe[1]);
    return 1;
  }
  pid_t pid = fork();
  if (pid < 0) {
    g_defer_child_signal = 0;
    return 1;
  }

  if (pid == 0) {
    child_enter_own_group();
    dup2(in_pipe[0], STDIN_FILENO);
    dup2(err_pipe[1], STDERR_FILENO);
    int null_out = open("/dev/null", O_WRONLY);
    if (null_out >= 0) {
      dup2(null_out, STDOUT_FILENO);
      close(null_out);
    }
    close(in_pipe[0]);
    close(in_pipe[1]);
    close(err_pipe[0]);
    close(err_pipe[1]);

    char vf_arg[256], br_arg[32], abr_arg[32], gop_arg[16];
    snprintf(vf_arg, sizeof(vf_arg),
             "scale=%d:%d:force_original_aspect_ratio=decrease,pad=%d:%d:(ow-iw)/2:(oh-ih)/2,fps=%d",
             w, h, w, h, fps);
    snprintf(br_arg, sizeof(br_arg), "%dk", bitrate);
    snprintf(abr_arg, sizeof(abr_arg), "%dk", audio_br);
    snprintf(gop_arg, sizeof(gop_arg), "%d", fps * 2);

    const char *args[48];
    int a = 0;
    args[a++] = ff;
    args[a++] = "-hide_banner";
    args[a++] = "-loglevel"; args[a++] = "info";
    args[a++] = "-progress"; args[a++] = "pipe:2";
    args[a++] = "-f"; args[a++] = "webm";
    args[a++] = "-fflags"; args[a++] = "+genpts";
    args[a++] = "-i"; args[a++] = "pipe:0";
    args[a++] = "-fps_mode"; args[a++] = "cfr";
    args[a++] = "-c:v"; args[a++] = "libx264";
    args[a++] = "-preset"; args[a++] = "veryfast";
    args[a++] = "-b:v"; args[a++] = br_arg;
    args[a++] = "-pix_fmt"; args[a++] = "yuv420p";
    args[a++] = "-vf"; args[a++] = vf_arg;
    args[a++] = "-g"; args[a++] = gop_arg;
    /* Same re-timing as the live path: a device drop must not make the
     * recording muxer see a backwards AAC timeline. */
    args[a++] = "-af"; args[a++] = "aresample=async=1";
    args[a++] = "-c:a"; args[a++] = "aac";
    args[a++] = "-b:a"; args[a++] = abr_arg;
    args[a++] = "-ar"; args[a++] = "48000";
    args[a++] = "-ac"; args[a++] = "2";
    args[a++] = "-max_interleave_delta"; args[a++] = "2000000";
    if (strcmp(ext, "mp4") == 0) {
      args[a++] = "-movflags";
      args[a++] = "frag_keyframe+empty_moov";
    }
    args[a++] = "-y";
    args[a++] = file_path;
    args[a] = NULL;

    execvp(ff, (char *const *)args);
    _exit(127);
  }

  close(in_pipe[0]);
  close(err_pipe[1]);
  setpgid(pid, pid);
  g_child_pid = pid;
  printf("{\"event\":\"state\",\"state\":\"recording\",\"file\":");
  json_print_escaped(file_path);
  printf(",\"width\":%d,\"height\":%d,\"fps\":%d}\n", w, h, fps);
  fflush(stdout);
  int rc = supervise_ffmpeg_process(pid, in_pipe[1], err_pipe[0]);
  g_defer_child_signal = 0;
  return rc;
#else
  (void)argc;
  (void)argv;
  return 1;
#endif
}

static int cmd_pipe(int width, int height, int fps, const char *out_target, int bitrate_kbps, const char *format) {
#ifdef __linux__
  int pipefd[2];
  if (pipe(pipefd) != 0) {
    perror("pipe");
    return 1;
  }

  pid_t pid = fork();
  if (pid < 0) {
    perror("fork");
    close(pipefd[0]);
    close(pipefd[1]);
    return 1;
  }

  if (pid == 0) {
    child_enter_own_group();
    dup2(pipefd[0], STDIN_FILENO);
    close(pipefd[0]);
    close(pipefd[1]);

    char res_arg[32], fps_arg[16], br_arg[32], gop_arg[16];
    snprintf(res_arg, sizeof(res_arg), "%dx%d", width, height);
    snprintf(fps_arg, sizeof(fps_arg), "%d", fps);
    snprintf(br_arg, sizeof(br_arg), "%dk", bitrate_kbps);
    snprintf(gop_arg, sizeof(gop_arg), "%d", fps * 2);

    const char *fmt = (format && format[0]) ? format : "flv";
    const char *ff = resolve_ffmpeg_path(NULL);
    execlp(ff, ff,
           "-f", "rawvideo", "-pix_fmt", "rgba", "-s", res_arg, "-r", fps_arg, "-i", "pipe:0",
           "-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency",
           "-b:v", br_arg, "-pix_fmt", "yuv420p", "-g", gop_arg,
           "-f", fmt, out_target, (char *)NULL);
    _exit(127);
  }

  close(pipefd[0]);
  setpgid(pid, pid);
  size_t frame_bytes = (size_t)width * (size_t)height * 4;
  uint8_t *frame_buf = (uint8_t *)malloc(frame_bytes);
  if (!frame_buf) {
    close(pipefd[1]);
    waitpid(pid, NULL, 0);
    return 1;
  }

  /* Raw video frames cannot be trimmed without corrupting the picture, so the
   * only safe policies are "finish this frame" or "stop the pipe".  A bounded
   * write removes the old blocking write() that could wedge the producer. */
  set_nonblocking(pipefd[1]);
  g_child_pid = pid;

  for (;;) {
    char magic[4];
    int r = read_exact(STDIN_FILENO, magic, 4);
    if (r <= 0) break;
    if (memcmp(magic, FRAME_MAGIC, 4) != 0) break;

    lpf_header_t hdr;
    if (read_exact(STDIN_FILENO, &hdr, sizeof(hdr)) <= 0) break;
    if (hdr.payload_len != frame_bytes) break;
    if (read_exact(STDIN_FILENO, frame_buf, frame_bytes) <= 0) break;

    if (hdr.flags & 1U) {
      memset(frame_buf, 0, frame_bytes);
      for (size_t i = 3; i < frame_bytes; i += 4) frame_buf[i] = 255;
    }

    size_t off = 0;
    double deadline = now_ms() + 5000.0;
    int failed = 0;
    while (off < frame_bytes) {
      ssize_t n = write(pipefd[1], frame_buf + off, frame_bytes - off);
      if (n > 0) {
        off += (size_t)n;
        continue;
      }
      if (n < 0 && errno == EINTR) continue;
      if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
        double remaining = deadline - now_ms();
        if (remaining <= 0) {
          failed = 1;
          break;
        }
        struct pollfd pfd;
        pfd.fd = pipefd[1];
        pfd.events = POLLOUT;
        pfd.revents = 0;
        (void)poll(&pfd, 1, remaining > 250.0 ? 250 : (int)remaining);
        continue;
      }
      failed = 1;
      break;
    }
    if (failed) break;
  }

  free(frame_buf);
  close(pipefd[1]);

  int status = 0;
  int reaped = 0;
  for (int i = 0; i < 80 && !reaped; ++i) {
    if (wait_child_wnohang(pid, &status)) {
      reaped = 1;
      break;
    }
    struct timespec pause = { 0, 100 * 1000 * 1000 };
    nanosleep(&pause, NULL);
  }
  if (!reaped) {
    terminate_process_group(pid, SIGINT);
    for (int i = 0; i < 30 && !reaped; ++i) {
      struct timespec pause = { 0, 100 * 1000 * 1000 };
      nanosleep(&pause, NULL);
      if (wait_child_wnohang(pid, &status)) reaped = 1;
    }
  }
  if (!reaped) {
    terminate_process_group(pid, SIGKILL);
    (void)wait_child_wnohang(pid, &status);
  }
  g_child_pid = -1;
  return WIFEXITED(status) ? WEXITSTATUS(status) : 0;
#else
  (void)width;
  (void)height;
  (void)fps;
  (void)out_target;
  (void)bitrate_kbps;
  (void)format;
  fprintf(stderr, "Pipe mode requires POSIX/Linux\n");
  return 1;
#endif
}

static int find_jpeg_marker(const uint8_t *buf, size_t len, uint8_t b1, uint8_t b2, size_t start) {
  if (len < 2 || start >= len - 1) return -1;
  for (size_t i = start; i < len - 1; i++) {
    if (buf[i] == b1 && buf[i + 1] == b2) return (int)i;
  }
  return -1;
}

static int parse_http_url(const char *url, char *host, size_t host_sz, char *port, size_t port_sz, char *path, size_t path_sz) {
  if (strncmp(url, "http://", 7) != 0) return -1;
  const char *p = url + 7;
  const char *slash = strchr(p, '/');
  const char *host_end = slash ? slash : (p + strlen(p));
  const char *colon = NULL;
  for (const char *c = p; c < host_end; c++) {
    if (*c == ':') {
      colon = c;
      break;
    }
  }
  size_t hlen = colon ? (size_t)(colon - p) : (size_t)(host_end - p);
  if (hlen == 0 || hlen >= host_sz) return -1;
  memcpy(host, p, hlen);
  host[hlen] = '\0';

  if (colon && colon + 1 < host_end) {
    size_t plen = (size_t)(host_end - (colon + 1));
    if (plen == 0 || plen >= port_sz) return -1;
    memcpy(port, colon + 1, plen);
    port[plen] = '\0';
  } else {
    snprintf(port, port_sz, "80");
  }

  if (slash) {
    snprintf(path, path_sz, "%s", slash);
  } else {
    snprintf(path, path_sz, "/");
  }
  return 0;
}

static int cmd_mjpeg_proxy(int argc, char **argv) {
#ifdef __linux__
  signal(SIGTERM, handle_sigterm);
  signal(SIGINT, handle_sigterm);
  signal(SIGPIPE, SIG_IGN);

  for (int argi = 2; argi < argc && !g_stop_requested; argi++) {
    char host[256], port[32], path[1024];
    if (parse_http_url(argv[argi], host, sizeof(host), port, sizeof(port), path, sizeof(path)) != 0) {
      continue;
    }

    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    struct addrinfo *res = NULL;
    if (getaddrinfo(host, port, &hints, &res) != 0 || !res) {
      continue;
    }

    int sock = -1;
    for (struct addrinfo *rp = res; rp != NULL; rp = rp->ai_next) {
      sock = socket(rp->ai_family, rp->ai_socktype, rp->ai_protocol);
      if (sock < 0) continue;
      struct timeval tv;
      tv.tv_sec = 5;
      tv.tv_usec = 0;
      setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
      setsockopt(sock, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
      int nodelay = 1;
      setsockopt(sock, IPPROTO_TCP, TCP_NODELAY, &nodelay, sizeof(nodelay));
      if (connect(sock, rp->ai_addr, rp->ai_addrlen) == 0) break;
      close(sock);
      sock = -1;
    }
    freeaddrinfo(res);
    if (sock < 0) continue;

    char req[1536];
    int req_len = snprintf(
      req, sizeof(req),
      "GET %s HTTP/1.1\r\nHost: %s:%s\r\nConnection: close\r\nAccept: multipart/x-mixed-replace,image/jpeg,*/*\r\n\r\n",
      path, host, port
    );
    if (req_len <= 0 || write_exact(sock, req, (size_t)req_len) < 0) {
      close(sock);
      continue;
    }

    size_t cap = 512 * 1024;
    size_t max_cap = 4 * 1024 * 1024;
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) {
      close(sock);
      return 1;
    }
    size_t len = 0;
    int headers_done = 0;
    int status_ok = 0;
    int got_frame = 0;

    while (!g_stop_requested) {
      if (len + 65536 > cap) {
        if (cap < max_cap) {
          size_t next_cap = cap * 2;
          if (next_cap > max_cap) next_cap = max_cap;
          uint8_t *nb = (uint8_t *)realloc(buf, next_cap);
          if (nb) {
            buf = nb;
            cap = next_cap;
          }
        }
        if (len + 65536 > cap) {
          len = 0;
        }
      }

      ssize_t n = recv(sock, buf + len, 65536, 0);
      if (n <= 0) break;
      len += (size_t)n;

      if (!headers_done) {
        for (size_t i = 0; i + 3 < len; i++) {
          if (buf[i] == '\r' && buf[i + 1] == '\n' && buf[i + 2] == '\r' && buf[i + 3] == '\n') {
            buf[i] = '\0';
            if (strstr((const char *)buf, " 200 ") != NULL) {
              status_ok = 1;
            }
            size_t body_off = i + 4;
            size_t rem = len - body_off;
            if (rem > 0) memmove(buf, buf + body_off, rem);
            len = rem;
            headers_done = 1;
            break;
          }
        }
        if (!headers_done) {
          if (len > 16384) break;
          continue;
        }
        if (!status_ok) break;
      }

      for (;;) {
        /* Prefer multipart Content-Length header when present (avoids truncating on EXIF FF D9) */
        int cl_pos = -1;
        size_t scan_limit = len < 2048 ? len : 2048;
        for (size_t i = 0; i + 15 < scan_limit; i++) {
          if ((buf[i] == 'C' || buf[i] == 'c') &&
              strncasecmp((const char *)(buf + i), "content-length:", 15) == 0) {
            cl_pos = (int)i;
            break;
          }
        }

        if (cl_pos >= 0) {
          /* Find end of multipart headers (\r\n\r\n) after Content-Length */
          int hdr_end = -1;
          for (size_t i = (size_t)cl_pos; i + 3 < len && i < (size_t)cl_pos + 1024; i++) {
            if (buf[i] == '\r' && buf[i + 1] == '\n' && buf[i + 2] == '\r' && buf[i + 3] == '\n') {
              hdr_end = (int)(i + 4);
              break;
            }
          }
          if (hdr_end < 0) break; /* wait for complete part headers */

          const char *num_p = (const char *)(buf + cl_pos + 15);
          while (*num_p == ' ' || *num_p == '\t') num_p++;
          unsigned long cl_val = strtoul(num_p, NULL, 10);
          if (cl_val == 0 || cl_val > 4 * 1024 * 1024) {
            /* Malformed Content-Length, advance past header */
            size_t rem = len - (size_t)hdr_end;
            if (rem > 0) memmove(buf, buf + hdr_end, rem);
            len = rem;
            continue;
          }
          if (len < (size_t)hdr_end + (size_t)cl_val) break; /* wait for full JPEG body */

          const uint8_t *frame_ptr = buf + hdr_end;
          uint32_t frame_len = (uint32_t)cl_val;
          if (frame_len >= 4 && frame_ptr[0] == 0xFF && frame_ptr[1] == 0xD8) {
            uint8_t hdr[8];
            hdr[0] = 'L'; hdr[1] = 'P'; hdr[2] = 'J'; hdr[3] = 'F';
            hdr[4] = (uint8_t)(frame_len & 0xFF);
            hdr[5] = (uint8_t)((frame_len >> 8) & 0xFF);
            hdr[6] = (uint8_t)((frame_len >> 16) & 0xFF);
            hdr[7] = (uint8_t)((frame_len >> 24) & 0xFF);
            if (write_exact(STDOUT_FILENO, hdr, 8) < 0 ||
                write_exact(STDOUT_FILENO, frame_ptr, frame_len) < 0) {
              free(buf);
              close(sock);
              return 0;
            }
            got_frame = 1;
          }
          size_t consumed = (size_t)hdr_end + (size_t)cl_val;
          size_t rem = len - consumed;
          if (rem > 0) memmove(buf, buf + consumed, rem);
          len = rem;
          continue;
        }

        /* Fallback when server omits Content-Length: scan for JPEG SOI..EOI */
        int soi = find_jpeg_marker(buf, len, 0xFF, 0xD8, 0);
        if (soi < 0) {
          if (len > 512) {
            memmove(buf, buf + (len - 512), 512);
            len = 512;
          }
          break;
        }
        /* Wait briefly if multipart header containing Content-Length might still be arriving */
        if (soi > 0) {
          memmove(buf, buf + soi, len - (size_t)soi);
          len -= (size_t)soi;
        }
        int eoi = find_jpeg_marker(buf, len, 0xFF, 0xD9, 2);
        if (eoi < 0) break;

        uint32_t frame_len = (uint32_t)(eoi + 2);
        uint8_t hdr[8];
        hdr[0] = 'L'; hdr[1] = 'P'; hdr[2] = 'J'; hdr[3] = 'F';
        hdr[4] = (uint8_t)(frame_len & 0xFF);
        hdr[5] = (uint8_t)((frame_len >> 8) & 0xFF);
        hdr[6] = (uint8_t)((frame_len >> 16) & 0xFF);
        hdr[7] = (uint8_t)((frame_len >> 24) & 0xFF);
        if (write_exact(STDOUT_FILENO, hdr, 8) < 0 ||
            write_exact(STDOUT_FILENO, buf, frame_len) < 0) {
          free(buf);
          close(sock);
          return 0;
        }
        got_frame = 1;
        size_t rem = len - frame_len;
        if (rem > 0) memmove(buf, buf + frame_len, rem);
        len = rem;
      }
    }

    free(buf);
    close(sock);
    if (got_frame) return 0;
  }

  return 1;
#else
  (void)argc;
  (void)argv;
  fprintf(stderr, "MJPEG proxy requires POSIX/Linux\n");
  return 1;
#endif
}

static int cmd_mjpeg_http(int argc, char **argv) {
#ifdef __linux__
  signal(SIGTERM, handle_sigterm);
  signal(SIGINT, handle_sigterm);
  signal(SIGPIPE, SIG_IGN);

  frame_hub_config_t hub_config;
  memset(&hub_config, 0, sizeof(hub_config));
  hub_config.boundary = "lpframe";
  frame_hub_t *hub = NULL;
  int port_num = 0;
  if (frame_hub_start(&hub, &port_num, &hub_config) != 0) {
    return 1;
  }

  printf("{\"ok\":true,\"port\":%d,\"url\":\"http://127.0.0.1:%d/video\"}\n", port_num, port_num);
  fflush(stdout);

  size_t cap = 512 * 1024;
  size_t max_cap = 4 * 1024 * 1024;
  uint8_t *buf = (uint8_t *)malloc(cap);

  while (!g_stop_requested && buf) {
    int connected_any = 0;
    for (int argi = 2; argi < argc && !g_stop_requested; argi++) {
      char host[256], port[32], path[1024];
      if (parse_http_url(argv[argi], host, sizeof(host), port, sizeof(port), path, sizeof(path)) != 0) {
        continue;
      }

      struct addrinfo hints;
      memset(&hints, 0, sizeof(hints));
      hints.ai_family = AF_UNSPEC;
      hints.ai_socktype = SOCK_STREAM;
      struct addrinfo *res = NULL;
      if (getaddrinfo(host, port, &hints, &res) != 0 || !res) continue;

      int sock = -1;
      for (struct addrinfo *rp = res; rp != NULL; rp = rp->ai_next) {
        sock = socket(rp->ai_family, rp->ai_socktype, rp->ai_protocol);
        if (sock < 0) continue;
        struct timeval tv = { 5, 0 };
        setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
        setsockopt(sock, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
        int nodelay = 1;
        setsockopt(sock, IPPROTO_TCP, TCP_NODELAY, &nodelay, sizeof(nodelay));
        if (connect(sock, rp->ai_addr, rp->ai_addrlen) == 0) break;
        close(sock);
        sock = -1;
      }
      freeaddrinfo(res);
      if (sock < 0) continue;

      char req[1536];
      int req_len = snprintf(
        req, sizeof(req),
        "GET %s HTTP/1.1\r\nHost: %s:%s\r\nConnection: close\r\nAccept: multipart/x-mixed-replace,image/jpeg,*/*\r\n\r\n",
        path, host, port
      );
      if (req_len <= 0 || write_exact(sock, req, (size_t)req_len) < 0) {
        close(sock);
        continue;
      }

      size_t len = 0;
      int headers_done = 0;
      int status_ok = 0;

      while (!g_stop_requested) {
        if (len + 65536 > cap) {
          if (cap < max_cap) {
            size_t next_cap = cap * 2;
            if (next_cap > max_cap) next_cap = max_cap;
            uint8_t *nb = (uint8_t *)realloc(buf, next_cap);
            if (nb) {
              buf = nb;
              cap = next_cap;
            }
          }
          if (len + 65536 > cap) len = 0;
        }

        ssize_t n = recv(sock, buf + len, 65536, 0);
        if (n <= 0) break;
        len += (size_t)n;

        if (!headers_done) {
          for (size_t i = 0; i + 3 < len; i++) {
            if (buf[i] == '\r' && buf[i + 1] == '\n' && buf[i + 2] == '\r' && buf[i + 3] == '\n') {
              buf[i] = '\0';
              if (strstr((const char *)buf, " 200 ") != NULL) status_ok = 1;
              size_t body_off = i + 4;
              size_t rem = len - body_off;
              if (rem > 0) memmove(buf, buf + body_off, rem);
              len = rem;
              headers_done = 1;
              break;
            }
          }
          if (!headers_done) {
            if (len > 16384) break;
            continue;
          }
          if (!status_ok) break;
          connected_any = 1;
        }

        for (;;) {
          int cl_pos = -1;
          size_t scan_limit = len < 2048 ? len : 2048;
          for (size_t i = 0; i + 15 < scan_limit; i++) {
            if ((buf[i] == 'C' || buf[i] == 'c') &&
                strncasecmp((const char *)(buf + i), "content-length:", 15) == 0) {
              cl_pos = (int)i;
              break;
            }
          }

          if (cl_pos >= 0) {
            int hdr_end = -1;
            for (size_t i = (size_t)cl_pos; i + 3 < len && i < (size_t)cl_pos + 1024; i++) {
              if (buf[i] == '\r' && buf[i + 1] == '\n' && buf[i + 2] == '\r' && buf[i + 3] == '\n') {
                hdr_end = (int)(i + 4);
                break;
              }
            }
            if (hdr_end < 0) break;

            const char *num_p = (const char *)(buf + cl_pos + 15);
            while (*num_p == ' ' || *num_p == '\t') num_p++;
            unsigned long cl_val = strtoul(num_p, NULL, 10);
            if (cl_val == 0 || cl_val > 4 * 1024 * 1024) {
              size_t rem = len - (size_t)hdr_end;
              if (rem > 0) memmove(buf, buf + hdr_end, rem);
              len = rem;
              continue;
            }
            if (len < (size_t)hdr_end + (size_t)cl_val) break;

            const uint8_t *frame_ptr = buf + hdr_end;
            if (cl_val >= 4 && frame_ptr[0] == 0xFF && frame_ptr[1] == 0xD8) {
              frame_hub_publish(hub, frame_ptr, (size_t)cl_val);
            }
            size_t consumed = (size_t)hdr_end + (size_t)cl_val;
            size_t rem = len - consumed;
            if (rem > 0) memmove(buf, buf + consumed, rem);
            len = rem;
            continue;
          }

          int soi = find_jpeg_marker(buf, len, 0xFF, 0xD8, 0);
          if (soi < 0) {
            if (len > 512) {
              memmove(buf, buf + (len - 512), 512);
              len = 512;
            }
            break;
          }
          if (soi > 0) {
            memmove(buf, buf + soi, len - (size_t)soi);
            len -= (size_t)soi;
          }
          int eoi = find_jpeg_marker(buf, len, 0xFF, 0xD9, 2);
          if (eoi < 0) break;

          size_t frame_len = (size_t)(eoi + 2);
          frame_hub_publish(hub, buf, frame_len);
          size_t rem = len - frame_len;
          if (rem > 0) memmove(buf, buf + frame_len, rem);
          len = rem;
        }
      }

      close(sock);
      if (connected_any) break;
    }

    if (!g_stop_requested) {
      struct timespec ts = { 0, 500000000 }; /* 500ms reconnect delay */
      nanosleep(&ts, NULL);
    }
  }

  free(buf);
  g_stop_requested = 1;
  frame_hub_stop(hub);
  return 0;
#else
  (void)argc;
  (void)argv;
  fprintf(stderr, "MJPEG HTTP server requires POSIX/Linux\n");
  return 1;
#endif
}

/*
 * Verifies the vectorised compositor against the scalar reference on random
 * data, including transparent/opaque pixels and a non-multiple-of-four pixel
 * count (the scalar tail).  The two paths may differ by at most one 8-bit step
 * because each rounded term is added after division by 255.
 */
static int cmd_selftest(void) {
  enum { TEST_PIXELS = 4099, TEST_TRIALS = 24 };
  const size_t bytes = (size_t)TEST_PIXELS * 4;
  uint8_t *base = (uint8_t *)malloc(bytes);
  uint8_t *expected = (uint8_t *)malloc(bytes);
  uint8_t *actual = (uint8_t *)malloc(bytes);
  if (!base || !expected || !actual) {
    free(base);
    free(expected);
    free(actual);
    printf("{\"ok\":false,\"error\":\"out of memory\"}\n");
    return 1;
  }

  unsigned int seed = 0x12345678u;
  int max_diff = 0;
  long long mismatched_pixels = 0;

  for (int trial = 0; trial < TEST_TRIALS; ++trial) {
    uint8_t opacity = (uint8_t)(trial == 0 ? 0 : (trial == 1 ? 255 : (trial * 37) & 0xFF));
    for (size_t i = 0; i < bytes; i += 4) {
      for (int c = 0; c < 4; ++c) {
        seed = seed * 1103515245u + 12345u;
        base[i + (size_t)c] = (uint8_t)(seed >> 16);
      }
      if ((i & 0x3F) == 0) base[i + 3] = 0;
      if ((i & 0x7F) == 0x40) base[i + 3] = 255;
    }
    memcpy(expected, base, bytes);
    memcpy(actual, base, bytes);
    composite_rgba_over_scalar(expected, base, TEST_PIXELS, opacity);
#if defined(LP_HAVE_SSE2)
    composite_rgba_over_sse2(actual, base, TEST_PIXELS, opacity);
#else
    composite_rgba_over_scalar(actual, base, TEST_PIXELS, opacity);
#endif
    for (size_t px = 0; px < TEST_PIXELS; ++px) {
      int pixel_diff = 0;
      for (int c = 0; c < 3; ++c) {
        int diff = (int)expected[px * 4 + (size_t)c] - (int)actual[px * 4 + (size_t)c];
        if (diff < 0) diff = -diff;
        if (diff > pixel_diff) pixel_diff = diff;
      }
      if (pixel_diff > 0) mismatched_pixels += 1;
      if (pixel_diff > max_diff) max_diff = pixel_diff;
    }
  }

  free(base);
  free(expected);
  free(actual);

  int ok = max_diff <= 1;
  printf("{\"ok\":%s,\"backend\":\"%s\",\"pixels\":%d,\"trials\":%d,"
         "\"maxChannelDiff\":%d,\"mismatchedPixels\":%lld}\n",
         ok ? "true" : "false",
#if defined(LP_HAVE_SSE2)
         "sse2",
#else
         "scalar",
#endif
         TEST_PIXELS, TEST_TRIALS, max_diff, mismatched_pixels);
  fflush(stdout);
  return ok ? 0 : 1;
}

int main(int argc, char **argv) {
  /* Installed before any fork so a SIGTERM during probing or in the
   * fork/exec window still terminates and reaps the child. */
  install_engine_signals();

  if (argc < 2) {
    return cmd_status();
  }
  if (strcmp(argv[1], "--status") == 0) {
    return cmd_status();
  }
  if (strcmp(argv[1], "--version") == 0) {
    printf("{\"version\":\"%s\",\"protocolVersion\":%d}\n", ENGINE_VERSION, ENGINE_PROTOCOL_VERSION);
    fflush(stdout);
    return 0;
  }
  if (strcmp(argv[1], "--list-devices") == 0) {
    return cmd_list_devices();
  }
  if (strcmp(argv[1], "--detect-encoders") == 0) {
    return cmd_detect_encoders(argc > 2 ? argv[2] : NULL);
  }
  if (strcmp(argv[1], "--probe-encoder") == 0) {
    return cmd_probe_encoder(argc > 2 ? argv[2] : NULL, argc > 3 ? argv[3] : "libx264");
  }
  if (strcmp(argv[1], "--test-rtmp") == 0) {
    return cmd_test_rtmp(argc > 2 ? argv[2] : "");
  }
  if (strcmp(argv[1], "--stream-scene") == 0) {
    return cmd_stream_scene(argc, argv);
  }
  if (strcmp(argv[1], "--record") == 0) {
    return cmd_record(argc, argv);
  }
  if (strcmp(argv[1], "--mjpeg-proxy") == 0) {
    return cmd_mjpeg_proxy(argc, argv);
  }
  if (strcmp(argv[1], "--mjpeg-http") == 0) {
    return cmd_mjpeg_http(argc, argv);
  }
  if (strcmp(argv[1], "--selftest") == 0) {
    return cmd_selftest();
  }
  if (strcmp(argv[1], "--benchmark") == 0) {
    int w = (argc > 2) ? atoi(argv[2]) : 1920;
    int h = (argc > 3) ? atoi(argv[3]) : 1080;
    int f = (argc > 4) ? atoi(argv[4]) : 60;
    return cmd_benchmark(w, h, f);
  }
  if (strcmp(argv[1], "--pipe") == 0) {
    int w = (argc > 2) ? atoi(argv[2]) : 1920;
    int h = (argc > 3) ? atoi(argv[3]) : 1080;
    int fps = (argc > 4) ? atoi(argv[4]) : 30;
    const char *out = (argc > 5) ? argv[5] : "";
    int br = (argc > 6) ? atoi(argv[6]) : 4500;
    const char *fmt = (argc > 7) ? argv[7] : "flv";
    if (!out[0]) {
      fprintf(stderr, "Missing output target for --pipe\n");
      return 1;
    }
    return cmd_pipe(w, h, fps, out, br, fmt);
  }
  fprintf(stderr, "Unknown option: %s\n", argv[1]);
  return 1;
}
