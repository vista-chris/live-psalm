/*
 * ndi_receiver.c — NDI input bridge for Live Psalms.
 *
 * Discovers NDI sources (NDI 6 runtime, loaded dynamically at runtime) and
 * receives one source, re-serving it as a local multipart MJPEG stream that the
 * renderer can display through the existing browser/MJPEG scene source path.
 *
 *   ndi_receiver --list [timeout_ms]
 *   ndi_receiver --serve "<source name>" [--quality 1-100] [--fps 1-60]
 *     [--max-width px] [--bandwidth highest|lowest|audio_only]
 *     [--behavior pause|keepalive|reset] [--timeout frame|clear3s]
 *     [--av-sync source_timing|network] [--framesync]
 *     [--hardware-acceleration] [--fix-alpha-blending]
 *     [--latency-mode normal|low|lowest] [--enable-audio|--disable-audio]
 *
 * The receiver does not link or bundle libndi; install the NDI runtime (NDI
 * Tools / NDI SDK runtime). Set NDI_RUNTIME_DIR to a folder containing
 * libndi.so.6 (Linux) or Processing.NDI.Lib.x64.dll (Windows) if it is not on
 * the loader path.
 */

/* Must precede every system header: with a strict -std=c99/c11 glibc only
 * exposes clock_gettime/nanosleep when this is requested explicitly.
 * platform.h carries the same guarded fallback for other translation units. */
#if !defined(_WIN32) && !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif

#include "platform.h"

#include <setjmp.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "ndi/include/Processing.NDI.Lib.h"
#include "ndi/include/Processing.NDI.DynamicLoad.h"
#include "frame_hub.h"

#if defined(__SSE2__) || defined(_M_X64) || (defined(_M_IX86_FP) && _M_IX86_FP >= 2)
#include <emmintrin.h>
#define LP_HAVE_SSE2 1
#else
#define LP_HAVE_SSE2 0
#endif

#ifdef LP_WINDOWS
/* Windows needs no third-party JPEG library: frames are encoded with the
 * OS-provided Windows Imaging Component, so the packaged receiver has no
 * runtime DLL dependency beyond the NDI runtime itself. */
#define COBJMACROS
#include <wincodec.h>
#include <ole2.h>
#include <ocidl.h>
#include <oleauto.h>
#else
#include "third_party/jpeg/jpeglib.h"
#endif

#define NDI_RECEIVER_VERSION "1.2.0"
#define MJPEG_MAX_CLIENTS 16

static volatile sig_atomic_t g_stop = 0;

static void handle_signal(int sig) {
  (void)sig;
  g_stop = 1;
}

static double now_ms(void) {
  return lp_now_ms();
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

static char* base64_encode(const uint8_t* data, size_t len, size_t* out_len) {
  static const char table[] =
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  size_t encoded_len = ((len + 2) / 3) * 4;
  char* out = (char*)malloc(encoded_len + 1);
  if (!out) return NULL;
  size_t i = 0;
  size_t o = 0;
  while (i + 2 < len) {
    uint32_t v = ((uint32_t)data[i] << 16) | ((uint32_t)data[i + 1] << 8) | data[i + 2];
    out[o++] = table[(v >> 18) & 63];
    out[o++] = table[(v >> 12) & 63];
    out[o++] = table[(v >> 6) & 63];
    out[o++] = table[v & 63];
    i += 3;
  }
  if (i < len) {
    uint32_t v = (uint32_t)data[i] << 16;
    if (i + 1 < len) v |= (uint32_t)data[i + 1] << 8;
    out[o++] = table[(v >> 18) & 63];
    out[o++] = table[(v >> 12) & 63];
    out[o++] = i + 1 < len ? table[(v >> 6) & 63] : '=';
    out[o++] = '=';
  }
  out[o] = '\0';
  if (out_len) *out_len = o;
  return out;
}

/*
 * Audio is carried over the same JSON-lines stdout channel as receiver state.
 * The renderer receives contiguous stereo float32 PCM through the existing
 * main-process relay, so no additional loopback HTTP hub is required.
 */
static void publish_audio_event(const NDIlib_audio_frame_v3_t* frame) {
  if (!frame || !frame->p_data || frame->no_samples <= 0 || frame->no_channels <= 0) return;
  if (frame->FourCC != NDIlib_FourCC_audio_type_FLTP) return;
  int samples = frame->no_samples;
  int stride = frame->channel_stride_in_bytes;
  if (stride <= 0) stride = samples * (int)sizeof(float);
  const float* left = (const float*)frame->p_data;
  const float* right = frame->no_channels > 1
    ? (const float*)(frame->p_data + stride)
    : left;
  size_t interleaved_bytes = (size_t)samples * 2 * sizeof(float);
  float* interleaved = (float*)malloc(interleaved_bytes);
  if (!interleaved) return;
  for (int i = 0; i < samples; ++i) {
    interleaved[i * 2] = left[i];
    interleaved[i * 2 + 1] = right[i];
  }
  size_t encoded_len = 0;
  char* encoded = base64_encode((const uint8_t*)interleaved, interleaved_bytes, &encoded_len);
  free(interleaved);
  if (!encoded) return;
  printf(
    "{\"ok\":true,\"event\":\"audio\",\"sampleRate\":%d,\"channels\":2,\"samples\":%d,"
    "\"timestamp\":%lld,\"timecode\":%lld,\"pcm\":\"%s\"}\n",
    frame->sample_rate,
    samples,
    (long long)frame->timestamp,
    (long long)frame->timecode,
    encoded
  );
  fflush(stdout);
  free(encoded);
}

/* ── NDI runtime (dynamic) ─────────────────────────────────────────────── */

typedef const NDIlib_v6* (*ndi_v6_load_fn)(void);
static lp_lib_t g_ndi_handle = NULL;
static const NDIlib_v6* g_ndi = NULL;

/* The runtime file name differs per platform: the NDI SDK ships libndi.so.6
 * on Linux and Processing.NDI.Lib.x64.dll on Windows. */
#ifdef LP_WINDOWS
#define NDI_LIBRARY_NAME "Processing.NDI.Lib.x64.dll"
#else
#define NDI_LIBRARY_NAME "libndi.so.6"
#endif

static int ndi_load(char* error, size_t error_size) {
  if (g_ndi) return 0;

  const char* candidates[12];
  int count = 0;

#ifdef LP_WINDOWS
  /* NDI Tools and the NDI SDK install the runtime under Program Files.  The
   * installer's PATH entry is only inherited by processes started after it
   * ran, so the known layouts are probed directly as well. */
  char windows_paths[9][4096];
  int windows_path_count = 0;
  const char* windows_runtime_dir = getenv("NDI_RUNTIME_DIR");
  if (windows_runtime_dir && *windows_runtime_dir) {
    snprintf(windows_paths[windows_path_count], sizeof(windows_paths[0]),
             "%s\\%s", windows_runtime_dir, NDI_LIBRARY_NAME);
    candidates[count++] = windows_paths[windows_path_count++];
  }
  static const char* const windows_layouts[] = {
    "\\NDI\\NDI 6 SDK\\Bin\\x64",
    "\\NDI\\NDI 6 Tools\\Runtime",
    "\\NDI\\NDI 5 SDK\\Bin\\x64",
    "\\NDI\\NDI 5 Tools\\Runtime",
    "\\NDI\\NDI 6 Runtime"
  };
  const char* windows_program_files = getenv("ProgramFiles");
  if (windows_program_files && *windows_program_files) {
    for (size_t i = 0;
         i < sizeof(windows_layouts) / sizeof(windows_layouts[0]) && windows_path_count < 8;
         ++i) {
      snprintf(windows_paths[windows_path_count], sizeof(windows_paths[0]),
               "%s%s\\%s", windows_program_files, windows_layouts[i], NDI_LIBRARY_NAME);
      candidates[count++] = windows_paths[windows_path_count++];
    }
  }
  const char* windows_program_files_x86 = getenv("ProgramFiles(x86)");
  if (windows_program_files_x86 && *windows_program_files_x86 && windows_path_count < 8) {
    snprintf(windows_paths[windows_path_count], sizeof(windows_paths[0]),
             "%s\\NDI\\NDI 5 Tools\\Runtime\\%s", windows_program_files_x86, NDI_LIBRARY_NAME);
    candidates[count++] = windows_paths[windows_path_count++];
  }
  /* Bare name: lets the Windows loader search the application directory and
   * PATH, which covers a runtime installed after the app was launched. */
  candidates[count++] = NDI_LIBRARY_NAME;
#else
  char env_path6[4096];
  char env_path[4096];
  char home_lib_path6[4096];
  char home_lib_path[4096];
  char home_sdk_path6[4096];
  char home_sdk_path[4096];
  char home_legacy_path6[4096];
  char home_legacy_path[4096];
  const char* env_dir = getenv("NDI_RUNTIME_DIR");
  if (env_dir && *env_dir) {
    snprintf(env_path6, sizeof(env_path6), "%s/libndi.so.6", env_dir);
    snprintf(env_path, sizeof(env_path), "%s/libndi.so", env_dir);
    candidates[count++] = env_path6;
    candidates[count++] = env_path;
  }

  /* The SDK installer does not need root; accept the common per-user
     locations as well as the system loader path. */
  const char* home = getenv("HOME");
  if (home && *home) {
    snprintf(home_lib_path6, sizeof(home_lib_path6),
             "%s/.local/lib/ndi/libndi.so.6", home);
    snprintf(home_lib_path, sizeof(home_lib_path),
             "%s/.local/lib/ndi/libndi.so", home);
    snprintf(home_sdk_path6, sizeof(home_sdk_path6),
             "%s/.local/opt/ndi-sdk/lib/libndi.so.6", home);
    snprintf(home_sdk_path, sizeof(home_sdk_path),
             "%s/.local/opt/ndi-sdk/lib/libndi.so", home);
    snprintf(home_legacy_path6, sizeof(home_legacy_path6),
             "%s/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6", home);
    snprintf(home_legacy_path, sizeof(home_legacy_path),
             "%s/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so", home);
    candidates[count++] = home_lib_path6;
    candidates[count++] = home_lib_path;
    candidates[count++] = home_sdk_path6;
    candidates[count++] = home_sdk_path;
    candidates[count++] = home_legacy_path6;
    candidates[count++] = home_legacy_path;
  }
  candidates[count++] = "libndi.so.6";
  candidates[count++] = "libndi.so";
#endif

  char last_error[256] = { 0 };
  for (int i = 0; i < count; ++i) {
    g_ndi_handle = lp_dlopen(candidates[i]);
    if (g_ndi_handle) break;
    const char* message = lp_dlerror();
    if (message && *message) snprintf(last_error, sizeof(last_error), "%s", message);
  }
  if (!g_ndi_handle) {
    if (last_error[0]) snprintf(error, error_size, "NDI runtime not found: %s", last_error);
    else snprintf(error, error_size,
                  "NDI runtime not found (install NDI Tools / " NDI_LIBRARY_NAME ").");
    return 1;
  }

  ndi_v6_load_fn load = (ndi_v6_load_fn)lp_dlsym(g_ndi_handle, "NDIlib_v6_load");
  if (!load) {
    lp_dlclose(g_ndi_handle);
    g_ndi_handle = NULL;
    snprintf(error, error_size, "NDI runtime is too old; NDI 6 or newer is required.");
    return 1;
  }
  g_ndi = load();
  if (!g_ndi || !g_ndi->initialize()) {
    g_ndi = NULL;
    lp_dlclose(g_ndi_handle);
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
    lp_dlclose(g_ndi_handle);
    g_ndi_handle = NULL;
  }
}

/* ── Local MJPEG fan-out ─────────────────────────────────────────────────
 *
 * The frame fan-out lives in frame_hub.c so the NDI receiver and the MJPEG
 * bridge share one bounded, non-blocking implementation.  The old in-file hub
 * held a single mutex while sending to every client, so one slow tablet
 * stalled frame reception for everyone (and stalled NDI itself once the
 * runtime's frame queue overflowed).  frame_hub gives every client its own
 * sender thread and a single latest-frame slot.
 */

/* ── Scaling ───────────────────────────────────────────────────────────── */

/*
 * Bilinear RGB downscale.  NDI cameras commonly deliver 1080p or 4K; the
 * operator preview and most scene tiles only ever show a few hundred pixels,
 * so encoding the native raster wastes CPU in the receiver thread and in every
 * browser decoder.  Bilinear is cheap and good enough for a monitoring feed.
 */
static void resize_rgb_bilinear(const uint8_t* src, int sw, int sh,
                                uint8_t* dst, int dw, int dh) {
  for (int y = 0; y < dh; ++y) {
    double sy = ((double)y + 0.5) * (double)sh / (double)dh - 0.5;
    if (sy < 0) sy = 0;
    int y0 = (int)sy;
    int y1 = y0 + 1 < sh ? y0 + 1 : y0;
    double fy = sy - (double)y0;
    const uint8_t* row0 = src + (size_t)y0 * (size_t)sw * 3;
    const uint8_t* row1 = src + (size_t)y1 * (size_t)sw * 3;
    uint8_t* out = dst + (size_t)y * (size_t)dw * 3;
    for (int x = 0; x < dw; ++x) {
      double sx = ((double)x + 0.5) * (double)sw / (double)dw - 0.5;
      if (sx < 0) sx = 0;
      int x0 = (int)sx;
      int x1 = x0 + 1 < sw ? x0 + 1 : x0;
      double fx = sx - (double)x0;
      for (int c = 0; c < 3; ++c) {
        double top = (double)row0[x0 * 3 + c] * (1.0 - fx) + (double)row0[x1 * 3 + c] * fx;
        double bottom = (double)row1[x0 * 3 + c] * (1.0 - fx) + (double)row1[x1 * 3 + c] * fx;
        int value = (int)(top * (1.0 - fy) + bottom * fy + 0.5);
        out[x * 3 + c] = (uint8_t)(value < 0 ? 0 : (value > 255 ? 255 : value));
      }
    }
  }
}

/* ── JPEG encoding ─────────────────────────────────────────────────────── */

typedef struct {
  uint8_t* data;
  size_t length;
  size_t capacity;
} jpeg_buffer_t;

#ifdef LP_WINDOWS

/* ── JPEG encoding via the Windows Imaging Component ───────────────────────
 *
 * Windows has no guaranteed libjpeg, and bundling one would add a DLL the
 * installer has to carry.  WIC ships with the OS, encodes on the receive
 * thread and needs no extra runtime file.
 */

static IWICImagingFactory* g_wic_factory = NULL;

static int wic_ensure(void) {
  if (g_wic_factory) return 1;
  /* Frames are encoded on the NDI receive thread, so COM must be usable from
   * a thread pool: request an MTA.  A different existing apartment model is
   * tolerated rather than treated as a failure. */
  HRESULT hr = CoInitializeEx(NULL, COINIT_MULTITHREADED);
  if (FAILED(hr) && hr != RPC_E_CHANGED_MODE) {
    /* Fall through: COM may already be initialised by the host. */
  }
  hr = CoCreateInstance(&CLSID_WICImagingFactory, NULL, CLSCTX_INPROC_SERVER,
                        &IID_IWICImagingFactory, (void**)&g_wic_factory);
  if (FAILED(hr)) {
    g_wic_factory = NULL;
    return 0;
  }
  return 1;
}

static int encode_jpeg(const uint8_t* rgb, int width, int height, int quality, jpeg_buffer_t* output) {
  output->length = 0;
  if (!rgb || width <= 0 || height <= 0) return 0;
  if (!wic_ensure()) return 0;
  if (quality < 1) quality = 1;
  if (quality > 100) quality = 100;

  IWICBitmap* bitmap = NULL;
  IWICFormatConverter* converter = NULL;
  IStream* stream = NULL;
  IWICStream* wic_stream = NULL;
  IWICBitmapEncoder* encoder = NULL;
  IWICBitmapFrameEncode* frame = NULL;
  IPropertyBag2* properties = NULL;
  int ok = 0;
  HRESULT hr;

  do {
    const UINT stride = (UINT)width * 3u;
    const UINT bytes = stride * (UINT)height;

    hr = IWICImagingFactory_CreateBitmapFromMemory(
      g_wic_factory, (UINT)width, (UINT)height, &GUID_WICPixelFormat24bppRGB,
      stride, bytes, (BYTE*)rgb, &bitmap);
    if (FAILED(hr)) break;

    /* The JPEG encoder's native input order is BGR.  Convert explicitly so
     * the frame never depends on implicit encoder-side conversion. */
    hr = IWICImagingFactory_CreateFormatConverter(g_wic_factory, &converter);
    if (FAILED(hr)) break;
    hr = IWICFormatConverter_Initialize(converter, (IWICBitmapSource*)bitmap,
                                        &GUID_WICPixelFormat24bppBGR,
                                        WICBitmapDitherTypeNone, NULL, 0.0,
                                        WICBitmapPaletteTypeCustom);
    if (FAILED(hr)) break;

    hr = CreateStreamOnHGlobal(NULL, TRUE, &stream);
    if (FAILED(hr)) break;
    hr = IWICImagingFactory_CreateStream(g_wic_factory, &wic_stream);
    if (FAILED(hr)) break;
    hr = IWICStream_InitializeFromIStream(wic_stream, stream);
    if (FAILED(hr)) break;

    hr = IWICImagingFactory_CreateEncoder(g_wic_factory, &GUID_ContainerFormatJpeg,
                                          NULL, &encoder);
    if (FAILED(hr)) break;
    hr = IWICBitmapEncoder_Initialize(encoder, (IStream*)wic_stream, WICBitmapEncoderNoCache);
    if (FAILED(hr)) break;
    hr = IWICBitmapEncoder_CreateNewFrame(encoder, &frame, &properties);
    if (FAILED(hr)) break;

    if (properties) {
      PROPBAG2 option;
      memset(&option, 0, sizeof(option));
      option.pstrName = (LPOLESTR)L"ImageQuality";
      VARIANT value;
      VariantInit(&value);
      value.vt = VT_R4;
      value.fltVal = (float)quality / 100.0f;
      (void)IPropertyBag2_Write(properties, 1, &option, &value);
      VariantClear(&value);
    }

    hr = IWICBitmapFrameEncode_Initialize(frame, NULL);
    if (FAILED(hr)) break;
    hr = IWICBitmapFrameEncode_SetSize(frame, (UINT)width, (UINT)height);
    if (FAILED(hr)) break;
    WICPixelFormatGUID format = GUID_WICPixelFormat24bppBGR;
    (void)IWICBitmapFrameEncode_SetPixelFormat(frame, &format);
    hr = IWICBitmapFrameEncode_WriteSource(frame, (IWICBitmapSource*)converter, NULL);
    if (FAILED(hr)) break;
    hr = IWICBitmapFrameEncode_Commit(frame);
    if (FAILED(hr)) break;
    hr = IWICBitmapEncoder_Commit(encoder);
    if (FAILED(hr)) break;

    STATSTG stat;
    memset(&stat, 0, sizeof(stat));
    hr = IStream_Stat(stream, &stat, STATFLAG_NONAME);
    if (FAILED(hr)) break;
    if (stat.cbSize.QuadPart <= 0 || stat.cbSize.QuadPart > (ULONGLONG)(16 * 1024 * 1024)) break;
    const size_t size = (size_t)stat.cbSize.QuadPart;

    if (size > output->capacity) {
      uint8_t* next = (uint8_t*)realloc(output->data, size);
      if (!next) break;
      output->data = next;
      output->capacity = size;
    }
    LARGE_INTEGER origin;
    origin.QuadPart = 0;
    if (FAILED(IStream_Seek(stream, origin, STREAM_SEEK_SET, NULL))) break;
    ULONG read = 0;
    hr = IStream_Read(stream, output->data, (ULONG)size, &read);
    if (FAILED(hr) || read != (ULONG)size) break;
    output->length = size;
    ok = 1;
  } while (0);

  if (properties) IPropertyBag2_Release(properties);
  if (frame) IWICBitmapFrameEncode_Release(frame);
  if (encoder) IWICBitmapEncoder_Release(encoder);
  if (wic_stream) IWICStream_Release(wic_stream);
  if (stream) IStream_Release(stream);
  if (converter) IWICFormatConverter_Release(converter);
  if (bitmap) IWICBitmap_Release(bitmap);
  return ok;
}

#else /* POSIX: libjpeg */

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

#endif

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

static uint8_t unpremultiply_channel(uint8_t channel, uint8_t alpha) {
  if (alpha == 0) return 0;
  if (alpha == 255) return channel;
  int value = ((int)channel * 255 + alpha / 2) / alpha;
  return clamp_byte(value);
}

static void frame_to_rgb(const NDIlib_video_frame_v2_t* frame, uint8_t* rgb, int fix_alpha) {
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
        if (fix_alpha && frame->FourCC == NDIlib_FourCC_type_BGRA) {
          uint8_t alpha = s[3];
          d[0] = unpremultiply_channel(s[2], alpha);
          d[1] = unpremultiply_channel(s[1], alpha);
          d[2] = unpremultiply_channel(s[0], alpha);
        } else {
          d[0] = s[2];
          d[1] = s[1];
          d[2] = s[0];
        }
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
        if (fix_alpha && frame->FourCC == NDIlib_FourCC_type_RGBA) {
          uint8_t alpha = s[3];
          d[0] = unpremultiply_channel(s[0], alpha);
          d[1] = unpremultiply_channel(s[1], alpha);
          d[2] = unpremultiply_channel(s[2], alpha);
        } else {
          d[0] = s[0];
          d[1] = s[1];
          d[2] = s[2];
        }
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

/* Raw display path: emit RGBA8 directly for putImageData/drawImage in
 * Chromium, avoiding JPEG encode and JPEG decode on every NDI frame. */
static void frame_to_rgba_scalar(const NDIlib_video_frame_v2_t* frame, uint8_t* rgba, int fix_alpha) {
  const int width = frame->xres;
  const int height = frame->yres;
  const uint8_t* source = frame->p_data;
  if (!source || width <= 0 || height <= 0) {
    if (rgba && width > 0 && height > 0) memset(rgba, 0, (size_t)width * (size_t)height * 4);
    return;
  }

  if (frame->FourCC == NDIlib_FourCC_type_BGRX || frame->FourCC == NDIlib_FourCC_type_BGRA) {
    const int alpha_mode = frame->FourCC == NDIlib_FourCC_type_BGRA;
    const int stride = frame->line_stride_in_bytes > 0 ? frame->line_stride_in_bytes : width * 4;
    for (int y = 0; y < height; ++y) {
      const uint8_t* s = source + (size_t)y * (size_t)stride;
      uint8_t* d = rgba + (size_t)y * (size_t)width * 4;
      for (int x = 0; x < width; ++x, s += 4, d += 4) {
        const uint8_t alpha = alpha_mode ? s[3] : 255;
        if (fix_alpha && alpha_mode) {
          d[0] = unpremultiply_channel(s[2], alpha);
          d[1] = unpremultiply_channel(s[1], alpha);
          d[2] = unpremultiply_channel(s[0], alpha);
        } else {
          d[0] = s[2];
          d[1] = s[1];
          d[2] = s[0];
        }
        d[3] = alpha;
      }
    }
    return;
  }

  if (frame->FourCC == NDIlib_FourCC_type_RGBX || frame->FourCC == NDIlib_FourCC_type_RGBA) {
    const int alpha_mode = frame->FourCC == NDIlib_FourCC_type_RGBA;
    const int stride = frame->line_stride_in_bytes > 0 ? frame->line_stride_in_bytes : width * 4;
    for (int y = 0; y < height; ++y) {
      const uint8_t* s = source + (size_t)y * (size_t)stride;
      uint8_t* d = rgba + (size_t)y * (size_t)width * 4;
      for (int x = 0; x < width; ++x, s += 4, d += 4) {
        const uint8_t alpha = alpha_mode ? s[3] : 255;
        if (fix_alpha && alpha_mode) {
          d[0] = unpremultiply_channel(s[0], alpha);
          d[1] = unpremultiply_channel(s[1], alpha);
          d[2] = unpremultiply_channel(s[2], alpha);
        } else {
          d[0] = s[0];
          d[1] = s[1];
          d[2] = s[2];
        }
        d[3] = alpha;
      }
    }
    return;
  }

  if (frame->FourCC == NDIlib_FourCC_type_UYVY) {
    const int stride = frame->line_stride_in_bytes > 0 ? frame->line_stride_in_bytes : width * 2;
    for (int y = 0; y < height; ++y) {
      const uint8_t* s = source + (size_t)y * (size_t)stride;
      uint8_t* d = rgba + (size_t)y * (size_t)width * 4;
      for (int x = 0; x + 1 < width; x += 2, s += 4, d += 8) {
        uint8_t rgb0[3];
        uint8_t rgb1[3];
        const int u = s[1];
        const int v = s[3];
        yuv_to_rgb(s[0], u, v, rgb0);
        yuv_to_rgb(s[2], u, v, rgb1);
        d[0] = rgb0[0]; d[1] = rgb0[1]; d[2] = rgb0[2]; d[3] = 255;
        d[4] = rgb1[0]; d[5] = rgb1[1]; d[6] = rgb1[2]; d[7] = 255;
      }
      if (width & 1) {
        d[0] = 0; d[1] = 0; d[2] = 0; d[3] = 255;
      }
    }
    return;
  }

  memset(rgba, 0, (size_t)width * (size_t)height * 4);
}

#if LP_HAVE_SSE2
/* Converts 4 pixels at a time from BGRX/BGRA or RGBX/RGBA to RGBA8.  Loads
 * and stores are unaligned so arbitrary line strides and odd row widths work.
 * fix_alpha unpremultiply remains on the scalar path because it needs a
 * per-pixel integer divide. */
static void frame_to_rgba_sse2(const NDIlib_video_frame_v2_t* frame, uint8_t* rgba,
                               int swap_rb, int alpha_mode) {
  const int width = frame->xres;
  const int height = frame->yres;
  const uint8_t* source = frame->p_data;
  const int stride = frame->line_stride_in_bytes > 0 ? frame->line_stride_in_bytes : width * 4;
  const __m128i rb_mask = _mm_set1_epi32(0x00FF00FF);
  const __m128i ga_mask = _mm_set1_epi32(alpha_mode ? (int)0xFF00FF00u : 0x0000FF00);
  const __m128i alpha_mask = _mm_set1_epi32((int)0xFF000000u);
  for (int y = 0; y < height; ++y) {
    const uint8_t* s = source + (size_t)y * (size_t)stride;
    uint8_t* d = rgba + (size_t)y * (size_t)width * 4;
    int x = 0;
    if (swap_rb) {
      for (; x + 4 <= width; x += 4) {
        __m128i v = _mm_loadu_si128((const __m128i*)(s + (size_t)x * 4));
        __m128i rb = _mm_and_si128(v, rb_mask);
        rb = _mm_or_si128(_mm_slli_epi32(rb, 16), _mm_srli_epi32(rb, 16));
        __m128i out = _mm_or_si128(rb, _mm_and_si128(v, ga_mask));
        if (!alpha_mode) out = _mm_or_si128(out, alpha_mask);
        _mm_storeu_si128((__m128i*)(d + (size_t)x * 4), out);
      }
      const uint8_t* sp = s + (size_t)x * 4;
      uint8_t* dp = d + (size_t)x * 4;
      for (; x < width; ++x, sp += 4, dp += 4) {
        const uint8_t alpha = alpha_mode ? sp[3] : 255;
        dp[0] = sp[2]; dp[1] = sp[1]; dp[2] = sp[0]; dp[3] = alpha;
      }
    } else {
      for (; x + 4 <= width; x += 4) {
        __m128i v = _mm_loadu_si128((const __m128i*)(s + (size_t)x * 4));
        if (!alpha_mode) v = _mm_or_si128(v, alpha_mask);
        _mm_storeu_si128((__m128i*)(d + (size_t)x * 4), v);
      }
      const uint8_t* sp = s + (size_t)x * 4;
      uint8_t* dp = d + (size_t)x * 4;
      for (; x < width; ++x, sp += 4, dp += 4) {
        const uint8_t alpha = alpha_mode ? sp[3] : 255;
        dp[0] = sp[0]; dp[1] = sp[1]; dp[2] = sp[2]; dp[3] = alpha;
      }
    }
  }
}
#endif

static void frame_to_rgba(const NDIlib_video_frame_v2_t* frame, uint8_t* rgba, int fix_alpha) {
  if (!frame || !rgba) return;
  const int is_bgr = frame->FourCC == NDIlib_FourCC_type_BGRX ||
                     frame->FourCC == NDIlib_FourCC_type_BGRA;
  const int is_rgb = frame->FourCC == NDIlib_FourCC_type_RGBX ||
                     frame->FourCC == NDIlib_FourCC_type_RGBA;
  const int alpha_mode = frame->FourCC == NDIlib_FourCC_type_BGRA ||
                         frame->FourCC == NDIlib_FourCC_type_RGBA;
  const int needs_alpha_fix = fix_alpha && alpha_mode;
  if ((is_bgr || is_rgb) && !needs_alpha_fix) {
    if (!frame->p_data || frame->xres <= 0 || frame->yres <= 0) {
      frame_to_rgba_scalar(frame, rgba, fix_alpha);
      return;
    }
#if LP_HAVE_SSE2
    frame_to_rgba_sse2(frame, rgba, is_bgr, alpha_mode);
#else
    frame_to_rgba_scalar(frame, rgba, fix_alpha);
#endif
    return;
  }
  frame_to_rgba_scalar(frame, rgba, fix_alpha);
}

/* Fixed-point coordinate helpers for the fused convert+downscale path.
 * Coordinates are 16.16 fixed point; Q16 fraction weights are exact enough to
 * match the float reference within one code value. */
static int64_t floor_div_i64(int64_t a, int64_t b) {
  int64_t q = a / b;
  int64_t r = a % b;
  if (r < 0) {
    r += b;
    q -= 1;
  }
  return q;
}

static void map_coord_setup(int src, int dst, int64_t* q, int64_t* r,
                            int64_t* step_q, int64_t* step_r) {
  const int64_t numerator = (int64_t)src * 32768 - (int64_t)dst * 32768;
  *q = floor_div_i64(numerator, (int64_t)dst);
  *r = numerator - (*q) * (int64_t)dst;
  const int64_t step = (int64_t)src * 65536;
  *step_q = step / (int64_t)dst;
  *step_r = step % (int64_t)dst;
}

static inline void map_coord_sample(int64_t q, int src, int* i0, int* i1, uint32_t* frac) {
  if (q < 0) {
    *i0 = 0;
    *i1 = src > 1 ? 1 : 0;
    *frac = 0;
    return;
  }
  int64_t base = q >> 16;
  if (base >= src) base = src - 1;
  uint32_t f = (uint32_t)(q & 65535);
  if (base >= src - 1) {
    base = src - 1;
    f = 0;
  }
  *i0 = (int)base;
  *i1 = base + 1 < src ? (int)(base + 1) : (int)base;
  *frac = f;
}

static inline void map_coord_advance(int64_t* q, int64_t* r, int64_t step_q,
                                     int64_t step_r, int dst) {
  *q += step_q;
  *r += step_r;
  if (*r >= dst) {
    *r -= dst;
    *q += 1;
  }
}

enum {
  LP_SRC_BGRX = 0,
  LP_SRC_BGRA,
  LP_SRC_RGBX,
  LP_SRC_RGBA,
  LP_SRC_UYVY
};

/* Reads one source pixel in RGBA order, applying the same unpremultiply and
 * BGRX/RGBX alpha=255 rules as frame_to_rgba_scalar(). */
static inline void decode_source_pixel(const uint8_t* row, int width, int x, int mode,
                                       int fix_alpha, uint8_t out[4]) {
  if (mode == LP_SRC_UYVY) {
    if (x + 1 >= width) {
      out[0] = 0; out[1] = 0; out[2] = 0; out[3] = 255;
      return;
    }
    const uint8_t* pair = row + (size_t)(x >> 1) * 4;
    const uint8_t y = (x & 1) ? pair[2] : pair[0];
    uint8_t rgb[3];
    yuv_to_rgb(y, pair[1], pair[3], rgb);
    out[0] = rgb[0]; out[1] = rgb[1]; out[2] = rgb[2]; out[3] = 255;
    return;
  }
  const uint8_t* p = row + (size_t)x * 4;
  if (mode == LP_SRC_BGRX || mode == LP_SRC_BGRA) {
    const int has_alpha = mode == LP_SRC_BGRA;
    const uint8_t alpha = has_alpha ? p[3] : 255;
    if (fix_alpha && has_alpha) {
      out[0] = unpremultiply_channel(p[2], alpha);
      out[1] = unpremultiply_channel(p[1], alpha);
      out[2] = unpremultiply_channel(p[0], alpha);
    } else {
      out[0] = p[2]; out[1] = p[1]; out[2] = p[0];
    }
    out[3] = alpha;
  } else {
    const int has_alpha = mode == LP_SRC_RGBA;
    const uint8_t alpha = has_alpha ? p[3] : 255;
    if (fix_alpha && has_alpha) {
      out[0] = unpremultiply_channel(p[0], alpha);
      out[1] = unpremultiply_channel(p[1], alpha);
      out[2] = unpremultiply_channel(p[2], alpha);
    } else {
      out[0] = p[0]; out[1] = p[1]; out[2] = p[2];
    }
    out[3] = alpha;
  }
}

static inline uint8_t bilinear_channel(uint8_t p00, uint8_t p10, uint8_t p01, uint8_t p11,
                                       uint32_t fx, uint32_t fy) {
  const int64_t top = (int64_t)p00 * (65536 - (int64_t)fx) + (int64_t)p10 * (int64_t)fx;
  const int64_t bottom = (int64_t)p01 * (65536 - (int64_t)fx) + (int64_t)p11 * (int64_t)fx;
  int64_t value = top * (65536 - (int64_t)fy) + bottom * (int64_t)fy;
  value = (value + (1LL << 31)) >> 32;
  if (value < 0) return 0;
  if (value > 255) return 255;
  return (uint8_t)value;
}

/* Fused source-colour conversion and fixed-point bilinear downscale directly
 * into the destination RGBA8 buffer.  No full-resolution RGBA intermediate is
 * allocated or written. */
static void frame_to_rgba_scaled(const NDIlib_video_frame_v2_t* frame, uint8_t* dst,
                                 int dw, int dh, int fix_alpha) {
  if (!dst || dw <= 0 || dh <= 0) return;
  const int sw = frame ? frame->xres : 0;
  const int sh = frame ? frame->yres : 0;
  if (!frame || !frame->p_data || sw <= 0 || sh <= 0) {
    memset(dst, 0, (size_t)dw * (size_t)dh * 4u);
    return;
  }
  int mode = -1;
  switch (frame->FourCC) {
    case NDIlib_FourCC_type_BGRX: mode = LP_SRC_BGRX; break;
    case NDIlib_FourCC_type_BGRA: mode = LP_SRC_BGRA; break;
    case NDIlib_FourCC_type_RGBX: mode = LP_SRC_RGBX; break;
    case NDIlib_FourCC_type_RGBA: mode = LP_SRC_RGBA; break;
    case NDIlib_FourCC_type_UYVY: mode = LP_SRC_UYVY; break;
    default: break;
  }
  if (mode < 0) {
    memset(dst, 0, (size_t)dw * (size_t)dh * 4u);
    return;
  }
  const int native_stride = mode == LP_SRC_UYVY ? sw * 2 : sw * 4;
  const int stride = frame->line_stride_in_bytes > 0 ? frame->line_stride_in_bytes : native_stride;

  int64_t yq = 0, yr = 0, ystep_q = 0, ystep_r = 0;
  int64_t xq0 = 0, xr0 = 0, xstep_q = 0, xstep_r = 0;
  map_coord_setup(sh, dh, &yq, &yr, &ystep_q, &ystep_r);
  map_coord_setup(sw, dw, &xq0, &xr0, &xstep_q, &xstep_r);

  for (int y = 0; y < dh; ++y) {
    int y0 = 0, y1 = 0; uint32_t fy = 0;
    map_coord_sample(yq, sh, &y0, &y1, &fy);
    const uint8_t* row0 = frame->p_data + (size_t)y0 * (size_t)stride;
    const uint8_t* row1 = frame->p_data + (size_t)y1 * (size_t)stride;
    uint8_t* out = dst + (size_t)y * (size_t)dw * 4u;
    int64_t xq = xq0, xr = xr0;
    for (int x = 0; x < dw; ++x) {
      int x0 = 0, x1 = 0; uint32_t fx = 0;
      map_coord_sample(xq, sw, &x0, &x1, &fx);
      uint8_t p00[4], p10[4], p01[4], p11[4];
      decode_source_pixel(row0, sw, x0, mode, fix_alpha, p00);
      if (x1 == x0) memcpy(p10, p00, 4);
      else decode_source_pixel(row0, sw, x1, mode, fix_alpha, p10);
      if (y1 == y0) {
        memcpy(p01, p00, 4);
        memcpy(p11, p10, 4);
      } else {
        decode_source_pixel(row1, sw, x0, mode, fix_alpha, p01);
        if (x1 == x0) memcpy(p11, p01, 4);
        else decode_source_pixel(row1, sw, x1, mode, fix_alpha, p11);
      }
      uint8_t* pixel = out + (size_t)x * 4u;
      for (int c = 0; c < 4; ++c) {
        pixel[c] = bilinear_channel(p00[c], p10[c], p01[c], p11[c], fx, fy);
      }
      map_coord_advance(&xq, &xr, xstep_q, xstep_r, dw);
    }
    map_coord_advance(&yq, &yr, ystep_q, ystep_r, dh);
  }
}

static void raw_output_size(int width, int height, int max_width, int* out_width, int* out_height) {
  int raw_width = width;
  int raw_height = height;
  if (max_width > 0 && width > max_width) {
    int dst_width = max_width & ~1;
    if (dst_width < 2) dst_width = 2;
    int dst_height = (int)((double)height * (double)dst_width / (double)width) & ~1;
    if (dst_height < 2) dst_height = 2;
    raw_width = dst_width;
    raw_height = dst_height;
  }
  *out_width = raw_width;
  *out_height = raw_height;
}

static void resize_rgba_bilinear(const uint8_t* src, int sw, int sh,
                                 uint8_t* dst, int dw, int dh) {
  for (int y = 0; y < dh; ++y) {
    float sy = ((float)y + 0.5f) * (float)sh / (float)dh - 0.5f;
    if (sy < 0) sy = 0;
    const int y0 = (int)sy;
    const int y1 = y0 + 1 < sh ? y0 + 1 : y0;
    const float fy = sy - (float)y0;
    const uint8_t* row0 = src + (size_t)y0 * (size_t)sw * 4;
    const uint8_t* row1 = src + (size_t)y1 * (size_t)sw * 4;
    uint8_t* out = dst + (size_t)y * (size_t)dw * 4;
    for (int x = 0; x < dw; ++x) {
      float sx = ((float)x + 0.5f) * (float)sw / (float)dw - 0.5f;
      if (sx < 0) sx = 0;
      const int x0 = (int)sx;
      const int x1 = x0 + 1 < sw ? x0 + 1 : x0;
      const float fx = sx - (float)x0;
      for (int c = 0; c < 4; ++c) {
        const float top = (float)row0[x0 * 4 + c] * (1.0f - fx) + (float)row0[x1 * 4 + c] * fx;
        const float bottom = (float)row1[x0 * 4 + c] * (1.0f - fx) + (float)row1[x1 * 4 + c] * fx;
        const int value = (int)(top * (1.0f - fy) + bottom * fy + 0.5f);
        out[x * 4 + c] = (uint8_t)(value < 0 ? 0 : (value > 255 ? 255 : value));
      }
    }
  }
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

  /*
   * NDI discovery reports sources progressively: the first source can arrive
   * long before the others.  Waiting only when the list is empty therefore
   * returned a single source while more were still being discovered.  Keep
   * the finder running for the full discovery window and read the accumulated
   * list, polling in short slices so new source announcements are collected.
   */
  const uint32_t discovery_ms = (uint32_t)(timeout_ms > 0 ? timeout_ms : 3000);
  const double deadline = now_ms() + (double)discovery_ms;
  uint32_t source_count = 0;
  const NDIlib_source_t* sources = NULL;
  for (;;) {
    sources = g_ndi->find_get_current_sources(finder, &source_count);
    const double now = now_ms();
    if (now >= deadline) break;
    const double remaining = deadline - now;
    const uint32_t slice = remaining < 100.0 ? (uint32_t)remaining : 100u;
    g_ndi->find_wait_for_sources(finder, slice > 0 ? slice : 1);
  }
  sources = g_ndi->find_get_current_sources(finder, &source_count);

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

static int cmd_serve(
  const char* wanted_source,
  int quality,
  int target_fps,
  int max_width,
  const char* bandwidth,
  const char* behavior,
  const char* timeout_mode,
  const char* av_sync,
  int hardware_acceleration,
  int framesync,
  int fix_alpha_blending,
  const char* latency_mode,
  int enable_audio
) {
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
    if (found == 2) {
      print_error("Could not create the NDI finder. Restart the NDI runtime and try again.");
    } else {
      snprintf(error, sizeof(error), "NDI source not found: %s", wanted_source);
      print_error(error);
    }
    ndi_unload();
    return 2;
  }

  NDIlib_recv_create_v3_t receive_settings;
  memset(&receive_settings, 0, sizeof(receive_settings));
  receive_settings.source_to_connect_to.p_ndi_name = source_name;
  receive_settings.source_to_connect_to.p_url_address = source_url[0] ? source_url : NULL;
  receive_settings.color_format = NDIlib_recv_color_format_BGRX_BGRA;
  if (strcmp(bandwidth, "highest") == 0) {
    receive_settings.bandwidth = NDIlib_recv_bandwidth_highest;
  } else if (strcmp(bandwidth, "audio_only") == 0) {
    receive_settings.bandwidth = NDIlib_recv_bandwidth_audio_only;
  } else {
    receive_settings.bandwidth = NDIlib_recv_bandwidth_lowest;
  }
  receive_settings.allow_video_fields = false;
  char receiver_name[600];
  snprintf(receiver_name, sizeof(receiver_name), "Live Psalms NDI Input - %s", source_name);
  receive_settings.p_ndi_recv_name = receiver_name;
  int keepalive = strcmp(behavior, "keepalive") == 0;
  (void)av_sync;
  uint32_t capture_timeout_ms =
    strcmp(latency_mode, "lowest") == 0 ? 50 : strcmp(latency_mode, "low") == 0 ? 100 : 200;

  NDIlib_recv_instance_t receiver = g_ndi->recv_create_v3(&receive_settings);
  if (!receiver) {
    print_error("Could not create the NDI receiver.");
    ndi_unload();
    return 2;
  }

  if (hardware_acceleration && g_ndi->recv_send_metadata) {
    NDIlib_metadata_frame_t metadata;
    memset(&metadata, 0, sizeof(metadata));
    metadata.p_data = (char*)"<ndi_video_codec type=\"hardware\"/>";
    g_ndi->recv_send_metadata(receiver, &metadata);
  }

  NDIlib_framesync_instance_t framesync_instance = NULL;
  if (framesync) {
    framesync_instance = g_ndi->framesync_create(receiver);
    if (!framesync_instance) {
      print_error("Could not create the NDI Frame Sync.");
      g_ndi->recv_destroy(receiver);
      ndi_unload();
      return 2;
    }
  }

  frame_hub_config_t hub_config;
  memset(&hub_config, 0, sizeof(hub_config));
  hub_config.boundary = "lpframe";
  frame_hub_t *hub = NULL;
  int port = 0;
  if (frame_hub_start(&hub, &port, &hub_config) != 0) {
    print_error("Could not start the local MJPEG server.");
    if (framesync_instance) g_ndi->framesync_destroy(framesync_instance);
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
  uint8_t* scaled = NULL;
  size_t scaled_capacity = 0;
  jpeg_buffer_t jpeg = { 0 };
  int last_width = 0;
  int last_height = 0;
  int last_jpeg_width = 0;
  int last_jpeg_height = 0;
  unsigned long long frames = 0;
  unsigned long long frames_since_stats = 0;
  unsigned long long frames_dropped = 0;
  double last_stats = now_ms();
  double last_publish = 0;
  double min_publish_interval_ms = 1000.0 / (double)(target_fps > 0 ? target_fps : 30);
  int had_clients = 0;
  double last_video_at_ms = now_ms();
  int idle_timeout_sent = 0;
  int64_t last_fs_video_timestamp = 0;
  int64_t last_fs_audio_timestamp = 0;

  while (!g_stop) {
    NDIlib_video_frame_v2_t video;
    memset(&video, 0, sizeof(video));
    NDIlib_frame_type_e frame_type = NDIlib_frame_type_none;
    int from_framesync = 0;
    if (framesync_instance) {
      if (enable_audio) {
        NDIlib_audio_frame_v3_t fs_audio;
        memset(&fs_audio, 0, sizeof(fs_audio));
        g_ndi->framesync_capture_audio_v2(framesync_instance, &fs_audio, 48000, 2, 1024);
        if (fs_audio.p_data &&
            (last_fs_audio_timestamp == 0 || fs_audio.timestamp > last_fs_audio_timestamp)) {
          last_fs_audio_timestamp = fs_audio.timestamp;
          publish_audio_event(&fs_audio);
        }
        g_ndi->framesync_free_audio_v2(framesync_instance, &fs_audio);
      }
      NDIlib_video_frame_v2_t fs_video;
      memset(&fs_video, 0, sizeof(fs_video));
      g_ndi->framesync_capture_video(
        framesync_instance,
        &fs_video,
        NDIlib_frame_format_type_progressive
      );
      if (fs_video.p_data &&
          (last_fs_video_timestamp == 0 || fs_video.timestamp > last_fs_video_timestamp)) {
        last_fs_video_timestamp = fs_video.timestamp;
        video = fs_video;
        frame_type = NDIlib_frame_type_video;
        from_framesync = 1;
      } else {
        g_ndi->framesync_free_video(framesync_instance, &fs_video);
      }
    } else {
      NDIlib_audio_frame_v3_t audio;
      memset(&audio, 0, sizeof(audio));
      frame_type = g_ndi->recv_capture_v3(
        receiver,
        &video,
        enable_audio ? &audio : NULL,
        NULL,
        capture_timeout_ms
      );
      if (frame_type == NDIlib_frame_type_audio) {
        if (enable_audio) publish_audio_event(&audio);
        g_ndi->recv_free_audio_v3(receiver, &audio);
        frame_type = NDIlib_frame_type_none;
      }
    }
    int clients_now = frame_hub_client_count(hub);
    if (clients_now > 0 && had_clients == 0) {
      /* A new viewer must not wait for the next fps interval. */
      last_publish = 0;
    }
    had_clients = clients_now;

    if (frame_type == NDIlib_frame_type_video) {
      last_video_at_ms = now_ms();
      if (idle_timeout_sent) {
        idle_timeout_sent = 0;
        printf("{\"ok\":true,\"event\":\"resumed\"}\n");
        fflush(stdout);
      }
      int width = video.xres;
      int height = video.yres;
      if (width > 0 && height > 0) {
        /* The receiver itself must keep polling so disconnects stay visible,
         * but a source with no MJPEG viewers needs no RGB conversion, resize,
         * JPEG encoding or fan-out work.  The latest frame is simply freed. */
        if (clients_now > 0 || keepalive) {
          double now = now_ms();
          const double source_fps =
            video.frame_rate_N > 0 && video.frame_rate_D > 0
              ? (double)video.frame_rate_N / (double)video.frame_rate_D
              : 0.0;
          /*
           * A fixed wall-clock gate drops frames accidentally when a source
           * runs at (or just below) the configured cap and its arrivals
           * jitter around the interval.  Never rate-limit when the source
           * already matches the cap; when decimating a faster source, allow
           * a small tolerance so the drop pattern stays regular.  Decide
           * before RGB conversion/resize/JPEG so capped frames cost almost
           * nothing.
           */
          double publish_interval = min_publish_interval_ms;
          if (source_fps > 0.0 && (double)target_fps >= source_fps - 0.5) {
            publish_interval = 0.0;
          } else if (publish_interval > 0.0) {
            publish_interval *= 0.9;
          }
          if (last_publish > 0 && publish_interval > 0.0 && now - last_publish < publish_interval) {
            frames_dropped += 1;
          } else {
            last_publish = now;
            const int raw_clients = frame_hub_raw_client_count(hub);
            const int jpeg_clients = frame_hub_jpeg_client_count(hub);
            int published_any = 0;

            /* OBS-like display path: hand the renderer raw RGBA frames (local
             * HTTP binary stream) instead of JPEG-encoding on the receive
             * thread and JPEG-decoding again in Chromium. */
            if (raw_clients > 0) {
              int raw_width = width;
              int raw_height = height;
              raw_output_size(width, height, max_width, &raw_width, &raw_height);
              frame_hub_raw_frame_t* raw_frame =
                frame_hub_raw_acquire(hub, (uint32_t)raw_width, (uint32_t)raw_height);
              if (raw_frame) {
                uint8_t* raw_dst = frame_hub_raw_pixels(raw_frame);
                if (raw_dst) {
                  if (raw_width == width && raw_height == height) {
                    frame_to_rgba(&video, raw_dst, fix_alpha_blending);
                  } else {
                    frame_to_rgba_scaled(&video, raw_dst, raw_width, raw_height,
                                         fix_alpha_blending);
                  }
                  if (frame_hub_raw_publish(hub, raw_frame) == 0) {
                    raw_frame = NULL;
                    published_any = 1;
                  }
                }
                if (raw_frame) frame_hub_raw_release(raw_frame);
              }
            }

            if (jpeg_clients > 0) {
              size_t needed = (size_t)width * (size_t)height * 3;
              if (needed > rgb_capacity) {
                uint8_t* next = (uint8_t*)realloc(rgb, needed);
                if (next) {
                  rgb = next;
                  rgb_capacity = needed;
                }
              }
              if (rgb && needed <= rgb_capacity) {
                frame_to_rgb(&video, rgb, fix_alpha_blending);
                /* Downscale before JPEG for legacy/browser MJPEG consumers. */
                const uint8_t* jpeg_source = rgb;
                int jpeg_width = width;
                int jpeg_height = height;
                if (max_width > 0 && width > max_width) {
                  int dst_width = max_width & ~1;
                  int dst_height = (int)((double)height * (double)dst_width / (double)width) & ~1;
                  if (dst_height < 2) dst_height = 2;
                  size_t dst_bytes = (size_t)dst_width * (size_t)dst_height * 3;
                  if (dst_bytes > scaled_capacity) {
                    uint8_t* next = (uint8_t*)realloc(scaled, dst_bytes);
                    if (next) {
                      scaled = next;
                      scaled_capacity = dst_bytes;
                    }
                  }
                  if (scaled && dst_bytes <= scaled_capacity) {
                    resize_rgb_bilinear(rgb, width, height, scaled, dst_width, dst_height);
                    jpeg_source = scaled;
                    jpeg_width = dst_width;
                    jpeg_height = dst_height;
                  }
                }
                if (encode_jpeg(jpeg_source, jpeg_width, jpeg_height, quality, &jpeg) && jpeg.length > 0) {
                  frame_hub_publish(hub, jpeg.data, jpeg.length);
                  last_jpeg_width = jpeg_width;
                  last_jpeg_height = jpeg_height;
                  published_any = 1;
                }
              }
            }
            if (published_any) {
              frames += 1;
              frames_since_stats += 1;
            }
          }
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
      if (from_framesync) g_ndi->framesync_free_video(framesync_instance, &video);
      else g_ndi->recv_free_video_v2(receiver, &video);
    } else if (frame_type == NDIlib_frame_type_error) {
      print_error("The NDI source disconnected.");
      break;
    }

    if (strcmp(timeout_mode, "clear3s") == 0 && !idle_timeout_sent) {
      double current_for_timeout = now_ms();
      if (current_for_timeout - last_video_at_ms >= 3000.0) {
        idle_timeout_sent = 1;
        printf("{\"ok\":true,\"event\":\"timeout\"}\n");
        fflush(stdout);
      }
    }
    if (framesync_instance) lp_sleep_ms(5);

    double current = now_ms();
    if (current - last_stats >= 2000.0) {
      double elapsed = (current - last_stats) / 1000.0;
      printf(
        "{\"event\":\"stats\",\"fps\":%.1f,\"frames\":%llu,\"width\":%d,\"height\":%d,"
        "\"jpegWidth\":%d,\"jpegHeight\":%d,\"clients\":%d,\"fpsCapped\":%llu,\"idle\":%s}\n",
        elapsed > 0 ? (double)frames_since_stats / elapsed : 0.0,
        frames,
        last_width,
        last_height,
        last_jpeg_width,
        last_jpeg_height,
        frame_hub_client_count(hub),
        frames_dropped,
        frame_hub_client_count(hub) == 0 ? "true" : "false"
      );
      fflush(stdout);
      last_stats = current;
      frames_since_stats = 0;
    }
  }

  free(rgb);
  free(scaled);
  free(jpeg.data);
  frame_hub_stop(hub);
  if (framesync_instance) g_ndi->framesync_destroy(framesync_instance);
  g_ndi->recv_destroy(receiver);
  ndi_unload();
  return 0;
}

/* Verifies SSE2/scalar and fused-scale/scalar-reference equivalence on odd
 * dimensions, padded strides and alpha modes before the timed stream test. */
static int selftest_conversions(void) {
  enum { SW = 13, SH = 9, DW = 8, DH = 6 };
  uint8_t source[(SW * 4 + 12) * SH];
  for (size_t i = 0; i < sizeof(source); ++i) {
    source[i] = (uint8_t)((i * 37u + (i >> 3) * 11u + 19u) & 0xffu);
  }
  uint8_t expected[SW * SH * 4];
  uint8_t actual[SW * SH * 4];
  uint8_t expected_scaled[DW * DH * 4];
  uint8_t actual_scaled[DW * DH * 4];
  const unsigned fourccs[] = {
    NDIlib_FourCC_type_BGRX, NDIlib_FourCC_type_BGRA,
    NDIlib_FourCC_type_RGBX, NDIlib_FourCC_type_RGBA
  };
  for (size_t f = 0; f < sizeof(fourccs) / sizeof(fourccs[0]); ++f) {
    NDIlib_video_frame_v2_t frame;
    memset(&frame, 0, sizeof(frame));
    frame.xres = SW;
    frame.yres = SH;
    frame.FourCC = (NDIlib_FourCC_type_e)fourccs[f];
    frame.p_data = source;
    frame.line_stride_in_bytes = SW * 4 + 12;
    for (int fix = 0; fix <= 1; ++fix) {
      memset(expected, 0, sizeof(expected));
      memset(actual, 0, sizeof(actual));
      frame_to_rgba_scalar(&frame, expected, fix);
      frame_to_rgba(&frame, actual, fix);
      if (memcmp(expected, actual, sizeof(expected)) != 0) return 0;
      resize_rgba_bilinear(expected, SW, SH, expected_scaled, DW, DH);
      memset(actual_scaled, 0, sizeof(actual_scaled));
      frame_to_rgba_scaled(&frame, actual_scaled, DW, DH, fix);
      for (size_t i = 0; i < sizeof(actual_scaled); ++i) {
        int diff = (int)actual_scaled[i] - (int)expected_scaled[i];
        if (diff < -1 || diff > 1) return 0;
      }
    }
  }

  uint8_t uyvy_source[(SW * 2 + 8) * SH];
  for (size_t i = 0; i < sizeof(uyvy_source); ++i) {
    uyvy_source[i] = (uint8_t)((i * 53u + (i >> 2) * 17u + 7u) & 0xffu);
  }
  NDIlib_video_frame_v2_t uyvy_frame;
  memset(&uyvy_frame, 0, sizeof(uyvy_frame));
  uyvy_frame.xres = SW;
  uyvy_frame.yres = SH;
  uyvy_frame.FourCC = NDIlib_FourCC_type_UYVY;
  uyvy_frame.p_data = uyvy_source;
  uyvy_frame.line_stride_in_bytes = SW * 2 + 8;
  for (int fix = 0; fix <= 1; ++fix) {
    memset(expected, 0, sizeof(expected));
    memset(actual, 0, sizeof(actual));
    frame_to_rgba_scalar(&uyvy_frame, expected, fix);
    frame_to_rgba(&uyvy_frame, actual, fix);
    if (memcmp(expected, actual, sizeof(expected)) != 0) return 0;
    resize_rgba_bilinear(expected, SW, SH, expected_scaled, DW, DH);
    memset(actual_scaled, 0, sizeof(actual_scaled));
    frame_to_rgba_scaled(&uyvy_frame, actual_scaled, DW, DH, fix);
    for (size_t i = 0; i < sizeof(actual_scaled); ++i) {
      int diff = (int)actual_scaled[i] - (int)expected_scaled[i];
      if (diff < -1 || diff > 1) return 0;
    }
  }
  return 1;
}

/* ── Self-test ─────────────────────────────────────────────────────────── */

/*
 * Exercises everything the NDI path uses except the NDI runtime itself: JPEG
 * encoding, the loopback MJPEG server, the per-client sender threads and the
 * frame fan-out.  Lets a build be verified on a machine with no NDI hardware
 * and no NDI runtime installed.
 *
 *   ndi_receiver --selftest [seconds] [width] [height]
 */
static int cmd_selftest(int seconds, int width, int height) {
  if (seconds <= 0) seconds = 5;
  if (width <= 0) width = 1280;
  if (height <= 0) height = 720;

  if (!selftest_conversions()) {
    print_error("Frame conversion self-test failed.");
    return 2;
  }

  frame_hub_config_t config;
  memset(&config, 0, sizeof(config));
  config.boundary = "lpframe";

  frame_hub_t* hub = NULL;
  int port = 0;
  if (frame_hub_start(&hub, &port, &config) != 0) {
    print_error("Could not start the local MJPEG server.");
    return 2;
  }

  uint8_t* rgb = (uint8_t*)malloc((size_t)width * (size_t)height * 3);
  uint8_t* selftest_rgba = (uint8_t*)malloc((size_t)width * (size_t)height * 4);
  if (!rgb || !selftest_rgba) {
    print_error("Out of memory.");
    free(rgb);
    free(selftest_rgba);
    frame_hub_stop(hub);
    return 2;
  }

  /* Colour bars mixed with a horizontal ramp: high contrast makes a truncated
   * or mis-strided JPEG obvious when the frame is inspected. */
  static const uint8_t bars[8][3] = {
    { 255, 255, 255 }, { 255, 255, 0 }, { 0, 255, 255 }, { 0, 255, 0 },
    { 255, 0, 255 }, { 255, 0, 0 }, { 0, 0, 255 }, { 0, 0, 0 }
  };
  for (int y = 0; y < height; ++y) {
    for (int x = 0; x < width; ++x) {
      const int bar = (x * 8) / width;
      const int ramp = (x * 255) / (width > 1 ? width - 1 : 1);
      uint8_t* pixel = rgb + ((size_t)y * (size_t)width + (size_t)x) * 3;
      for (int channel = 0; channel < 3; ++channel) {
        pixel[channel] = (uint8_t)(((int)bars[bar][channel] + ramp) / 2);
      }
      uint8_t* rgba_pixel = selftest_rgba + ((size_t)y * (size_t)width + (size_t)x) * 4;
      rgba_pixel[0] = pixel[0];
      rgba_pixel[1] = pixel[1];
      rgba_pixel[2] = pixel[2];
      rgba_pixel[3] = 255;
    }
  }

  jpeg_buffer_t jpeg = { 0 };
  if (!encode_jpeg(rgb, width, height, 80, &jpeg) || jpeg.length == 0) {
    print_error("JPEG encoding failed.");
    free(rgb);
    free(selftest_rgba);
    frame_hub_stop(hub);
    return 2;
  }

  printf("{\"ok\":true,\"event\":\"ready\",\"url\":\"http://127.0.0.1:%d/videofeed\","
         "\"jpegBytes\":%zu,\"width\":%d,\"height\":%d,\"seconds\":%d}\n",
         port, jpeg.length, width, height, seconds);
  fflush(stdout);

  const double deadline = now_ms() + (double)seconds * 1000.0;
  int published = 0;
  int zero_copy_published = 0;
  const size_t raw_bytes = (size_t)width * (size_t)height * 4u;
  while (!g_stop && now_ms() < deadline) {
    frame_hub_publish(hub, jpeg.data, jpeg.length);
    frame_hub_raw_frame_t* raw_frame =
      frame_hub_raw_acquire(hub, (uint32_t)width, (uint32_t)height);
    if (raw_frame) {
      uint8_t* raw_pixels = frame_hub_raw_pixels(raw_frame);
      if (raw_pixels) memcpy(raw_pixels, selftest_rgba, raw_bytes);
      if (raw_pixels && frame_hub_raw_publish(hub, raw_frame) == 0) {
        raw_frame = NULL;
        zero_copy_published += 1;
      }
      if (raw_frame) frame_hub_raw_release(raw_frame);
    }
    published += 1;
    lp_sleep_ms(100);
  }

  printf("{\"ok\":true,\"event\":\"done\",\"published\":%d,\"rawPublished\":%d,"
         "\"zeroCopy\":true,\"clients\":%d}\n",
         published, zero_copy_published, frame_hub_client_count(hub));
  fflush(stdout);

  free(rgb);
  free(selftest_rgba);
  free(jpeg.data);
  frame_hub_stop(hub);
  return 0;
}

int main(int argc, char** argv) {
  /* Winsock must be initialised before any socket call; a no-op on POSIX. */
  if (lp_net_init() != 0) {
    print_error("Could not initialise the network stack.");
    return 2;
  }

  signal(SIGTERM, handle_signal);
  signal(SIGINT, handle_signal);
#ifndef LP_WINDOWS
  /* Windows has no SIGPIPE; sends already fail with a socket error there. */
  signal(SIGPIPE, SIG_IGN);
#endif

  const char* mode = argc > 1 ? argv[1] : "";
  if (strcmp(mode, "--version") == 0) {
    printf("{\"version\":\"%s\"}\n", NDI_RECEIVER_VERSION);
    return 0;
  }

  if (strcmp(mode, "--selftest") == 0) {
    int seconds = argc > 2 ? atoi(argv[2]) : 5;
    int width = argc > 3 ? atoi(argv[3]) : 1280;
    int height = argc > 4 ? atoi(argv[4]) : 720;
    return cmd_selftest(seconds, width, height);
  }

  if (strcmp(mode, "--list") == 0) {
    int timeout_ms = argc > 2 ? atoi(argv[2]) : 2000;
    return cmd_list(timeout_ms);
  }

  if (strcmp(mode, "--serve") == 0) {
    if (argc < 3) {
      print_error("Usage: ndi_receiver --serve \"<source name>\" "
                  "[--quality 1-100] [--fps 1-60] [--max-width px] "
                  "[--bandwidth highest|lowest|audio_only] "
                  "[--behavior pause|keepalive|reset] [--timeout frame|clear3s] "
                  "[--av-sync source_timing|network] [--framesync] "
                  "[--hardware-acceleration] [--fix-alpha-blending] "
                  "[--latency-mode normal|low|lowest] [--enable-audio|--disable-audio]");
      return 2;
    }
    int quality = 80;
    int target_fps = 30;
    int max_width = 1280;
    const char* bandwidth = "highest";
    const char* behavior = "pause";
    const char* timeout_mode = "frame";
    const char* av_sync = "source_timing";
    int hardware_acceleration = 0;
    int framesync = 0;
    int fix_alpha_blending = 0;
    const char* latency_mode = "normal";
    int enable_audio = 1;
    for (int i = 3; i < argc; ++i) {
      if (strcmp(argv[i], "--quality") == 0 && i + 1 < argc) {
        quality = atoi(argv[++i]);
        if (quality < 1) quality = 1;
        if (quality > 100) quality = 100;
      } else if (strcmp(argv[i], "--fps") == 0 && i + 1 < argc) {
        target_fps = atoi(argv[++i]);
        if (target_fps < 1) target_fps = 1;
        if (target_fps > 60) target_fps = 60;
      } else if (strcmp(argv[i], "--max-width") == 0 && i + 1 < argc) {
        max_width = atoi(argv[++i]);
        /* 0 disables downscaling. */
        if (max_width < 0) max_width = 0;
        if (max_width > 3840) max_width = 3840;
      } else if (strcmp(argv[i], "--bandwidth") == 0 && i + 1 < argc) {
        bandwidth = argv[++i];
      } else if (strcmp(argv[i], "--behavior") == 0 && i + 1 < argc) {
        behavior = argv[++i];
      } else if (strcmp(argv[i], "--timeout") == 0 && i + 1 < argc) {
        timeout_mode = argv[++i];
      } else if (strcmp(argv[i], "--av-sync") == 0 && i + 1 < argc) {
        av_sync = argv[++i];
      } else if (strcmp(argv[i], "--hardware-acceleration") == 0) {
        hardware_acceleration = 1;
      } else if (strcmp(argv[i], "--framesync") == 0) {
        framesync = 1;
      } else if (strcmp(argv[i], "--fix-alpha-blending") == 0) {
        fix_alpha_blending = 1;
      } else if (strcmp(argv[i], "--latency-mode") == 0 && i + 1 < argc) {
        latency_mode = argv[++i];
      } else if (strcmp(argv[i], "--disable-audio") == 0) {
        enable_audio = 0;
      } else if (strcmp(argv[i], "--enable-audio") == 0) {
        enable_audio = 1;
      }
    }
    return cmd_serve(
      argv[2],
      quality,
      target_fps,
      max_width,
      bandwidth,
      behavior,
      timeout_mode,
      av_sync,
      hardware_acceleration,
      framesync,
      fix_alpha_blending,
      latency_mode,
      enable_audio
    );
  }

  fprintf(
    stderr,
    "ndi_receiver %s\n"
    "Usage:\n"
    "  ndi_receiver --list [timeout_ms]\n"
    "  ndi_receiver --serve \"<source name>\" [--quality 1-100] [--fps 1-60] [--max-width px]\n"
    "    [--bandwidth highest|lowest|audio_only] [--behavior pause|keepalive|reset]\n"
    "    [--timeout frame|clear3s] [--av-sync source_timing|network] [--framesync]\n"
    "    [--hardware-acceleration] [--fix-alpha-blending]\n"
    "    [--latency-mode normal|low|lowest]\n"
    "    [--enable-audio|--disable-audio]\n"
    "  ndi_receiver --selftest [seconds] [width] [height]\n",
    NDI_RECEIVER_VERSION
  );
  return 2;
}
