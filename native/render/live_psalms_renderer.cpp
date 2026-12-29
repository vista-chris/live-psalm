// Live Psalms native broadcast renderer (Direct3D 11, Windows).
//
// The renderer composites the program scene once into a single GPU texture.
// Every projector window then draws that same texture into its own swap chain,
// matching OBS's shared main-texture projection model: no per-display scene
// rendering, no JPEG/WebRTC encode-decode round trip, no CPU frame copies.
//
// Phase 1 (this core): D3D11 camera-less renderer for solid scene layers,
// one program texture, multiple projector windows and a headless self-test.
// Source decoders (image, text, media, camera, browser, NDI) and the Electron
// control bridge attach to the texture registry in following phases.

#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <d3dcompiler.h>
#include <d2d1_1.h>
#include <d2d1effects.h>
#include <dwrite.h>
#include <dwrite_3.h>
#include <wincodec.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <mferror.h>

#include <algorithm>
#include <cfloat>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <iostream>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#if defined(_M_X64) || defined(__x86_64__) || (defined(_M_IX86_FP) && _M_IX86_FP >= 2)
#include <emmintrin.h>
#define LP_RENDERER_HAVE_SSE2 1
#else
#define LP_RENDERER_HAVE_SSE2 0
#endif

#include "scene_model.h"

using lp::Color;
using lp::FontFile;
using lp::Layer;
using lp::LayerKind;
using lp::RectF;
using lp::Scene;

namespace {

const wchar_t *kWindowClass = L"LivePsalmsNativeProjector";
bool gQuitOnDestroy = true;
std::vector<RECT> monitorRects();

template <typename T>
void release(T *&p) {
  if (p) {
    p->Release();
    p = nullptr;
  }
}

struct Gpu {
  ID3D11Device *device = nullptr;
  ID3D11DeviceContext *context = nullptr;
  ID3D11VertexShader *vertexShader = nullptr;
  ID3D11PixelShader *solidPixelShader = nullptr;
  ID3D11PixelShader *texturePixelShader = nullptr;
  ID3D11Buffer *colorBuffer = nullptr;
  ID3D11SamplerState *sampler = nullptr;
  ID2D1Factory1 *d2dFactory = nullptr;
  ID2D1Device *d2dDevice = nullptr;
  ID2D1DeviceContext *d2dContext = nullptr;
  IDWriteFactory *dwriteFactory = nullptr;
  IDWriteFontCollection1 *customFontCollection = nullptr;
  std::unordered_map<std::wstring, std::wstring> fontAliases;
  std::vector<std::wstring> registeredFontKey;
  IWICImagingFactory *wicFactory = nullptr;
  std::unordered_map<std::wstring, ID2D1Bitmap1 *> images;
  std::unordered_map<std::wstring, ID2D1Bitmap1 *> blurredImages;
  std::unordered_map<std::wstring, struct MediaState *> media;
  std::unordered_map<std::wstring, struct CaptureState *> captures;
  std::unordered_map<std::wstring, struct NdiState *> ndiStreams;
  unsigned long long mediaFramesDecoded = 0;
  unsigned long long captureFramesCaptured = 0;
  unsigned long long ndiFramesDecoded = 0;
  bool hardware = false;
};

struct MediaState {
  IMFSourceReader *reader = nullptr;
  ID2D1Bitmap *bitmap = nullptr;
  UINT width = 0;
  UINT height = 0;
  LONGLONG duration100ns = 0;
  LONGLONG nextDueMs = 0;
  float frameDurationMs = 33.333f;
  bool ended = false;
  bool failed = false;
  uint64_t nextAttemptAt = 0;
  bool hasFrame = false;
  LONG stride = 0;
};

struct CaptureState {
  HDC memoryDC = nullptr;
  HBITMAP bitmapHandle = nullptr;
  void *bits = nullptr;
  UINT width = 0;
  UINT height = 0;
  uint64_t nextCaptureAt = 0;
  ID2D1Bitmap *bitmap = nullptr;
  bool failed = false;
  uint64_t nextAttemptAt = 0;
  RECT sourceRect{};
  HWND hwnd = nullptr;
};

struct NdiState {
  SOCKET socket = INVALID_SOCKET;
  std::vector<uint8_t> buffer;
  size_t readOffset = 0;
  std::vector<uint8_t> bgra;
  UINT width = 0;
  UINT height = 0;
  ID2D1Bitmap *bitmap = nullptr;
  bool failed = false;
  uint64_t nextAttemptAt = 0;
  uint64_t lastPollMs = UINT64_MAX;
};

struct Target {
  ID3D11Texture2D *texture = nullptr;
  ID3D11RenderTargetView *rtv = nullptr;
  ID3D11ShaderResourceView *srv = nullptr;
  ID2D1Bitmap1 *d2dTarget = nullptr;
  UINT width = 0;
  UINT height = 0;
};

struct ProjectorWindow {
  HWND hwnd = nullptr;
  IDXGISwapChain1 *swapChain = nullptr;
  ID3D11RenderTargetView *rtv = nullptr;
  UINT width = 0;
  UINT height = 0;
};

const char *kShaderSource = R"HLSL(
struct VSOut {
  float4 pos : SV_Position;
  float2 uv : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
  // Clockwise full-screen triangle (D3D's default front-face winding).
  float2 p = float2((id == 2) ? 3.0 : -1.0, (id == 1) ? 3.0 : -1.0);
  VSOut o;
  o.pos = float4(p, 0.0, 1.0);
  o.uv = float2((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
  return o;
}

cbuffer SolidColor : register(b0) {
  float4 color;
};

float4 PS_Solid(VSOut input) : SV_Target {
  return color;
}

Texture2D programTexture : register(t0);
SamplerState programSampler : register(s0);

float4 PS_Texture(VSOut input) : SV_Target {
  return programTexture.Sample(programSampler, input.uv);
}
)HLSL";

void destroyTarget(Target &target) {
  release(target.d2dTarget);
  release(target.srv);
  release(target.rtv);
  release(target.texture);
  target.width = target.height = 0;
}

void destroyGpu(Gpu &gpu) {
  for (auto &entry : gpu.media) {
    if (entry.second) {
      release(entry.second->bitmap);
      release(entry.second->reader);
      delete entry.second;
    }
  }
  gpu.media.clear();
  for (auto &entry : gpu.captures) {
    if (entry.second) {
      release(entry.second->bitmap);
      if (entry.second->memoryDC) DeleteDC(entry.second->memoryDC);
      if (entry.second->bitmapHandle) DeleteObject(entry.second->bitmapHandle);
      delete entry.second;
    }
  }
  gpu.captures.clear();
  for (auto &entry : gpu.ndiStreams) {
    if (entry.second) {
      release(entry.second->bitmap);
      if (entry.second->socket != INVALID_SOCKET) closesocket(entry.second->socket);
      delete entry.second;
    }
  }
  gpu.ndiStreams.clear();
  for (auto &entry : gpu.blurredImages) release(entry.second);
  gpu.blurredImages.clear();
  for (auto &image : gpu.images) release(image.second);
  gpu.images.clear();
  release(gpu.wicFactory);
  release(gpu.d2dContext);
  release(gpu.d2dDevice);
  release(gpu.customFontCollection);
  release(gpu.dwriteFactory);
  release(gpu.d2dFactory);
  release(gpu.colorBuffer);
  release(gpu.sampler);
  release(gpu.texturePixelShader);
  release(gpu.solidPixelShader);
  release(gpu.vertexShader);
  release(gpu.context);
  release(gpu.device);
}

bool compileShader(const char *entry, const char *profile, ID3DBlob **outBlob) {
  ID3DBlob *errors = nullptr;
  HRESULT hr = D3DCompile(kShaderSource, std::strlen(kShaderSource), "live_psalms_renderer.hlsl", nullptr,
                          nullptr, entry, profile, D3DCOMPILE_ENABLE_STRICTNESS, 0, outBlob, &errors);
  if (FAILED(hr)) {
    if (errors) {
      std::fprintf(stderr, "native renderer shader error: %.*s\n",
                   static_cast<int>(errors->GetBufferSize()), static_cast<const char *>(errors->GetBufferPointer()));
      release(errors);
    }
    return false;
  }
  release(errors);
  return true;
}

bool createGpu(Gpu &gpu) {
  const D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_0};
  D3D_FEATURE_LEVEL level = D3D_FEATURE_LEVEL_11_0;
  const UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
  // The requested-level array and the chosen-level output must be distinct
  // pointers on Windows; reusing one variable returns E_INVALIDARG here.
  HRESULT hr = D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags, levels, 1,
                                 D3D11_SDK_VERSION, &gpu.device, &level, &gpu.context);
  gpu.hardware = SUCCEEDED(hr);
  if (FAILED(hr)) {
    hr = D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr, flags, levels, 1, D3D11_SDK_VERSION,
                           &gpu.device, &level, &gpu.context);
  }
  if (FAILED(hr) || !gpu.device || !gpu.context) {
    std::fprintf(stderr, "native renderer: D3D11 device creation failed (0x%08lx)\n",
                 static_cast<unsigned long>(hr));
    return false;
  }

  // Direct2D/DirectWrite share the D3D11 device, so text and shapes render
  // directly into the same program texture that projectors sample.
  IDXGIDevice *dxgiDevice = nullptr;
  hr = gpu.device->QueryInterface(__uuidof(IDXGIDevice), reinterpret_cast<void **>(&dxgiDevice));
  if (SUCCEEDED(hr) && dxgiDevice) {
    D2D1_FACTORY_OPTIONS options{};
    hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(ID2D1Factory1), &options,
                           reinterpret_cast<void **>(&gpu.d2dFactory));
    if (SUCCEEDED(hr)) hr = gpu.d2dFactory->CreateDevice(dxgiDevice, &gpu.d2dDevice);
    if (SUCCEEDED(hr)) {
      hr = gpu.d2dDevice->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, &gpu.d2dContext);
    }
  }
  release(dxgiDevice);
  if (FAILED(hr) || !gpu.d2dContext) {
    std::fprintf(stderr, "native renderer: Direct2D device setup failed (0x%08lx)\n",
                 static_cast<unsigned long>(hr));
    return false;
  }
  hr = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                           reinterpret_cast<IUnknown **>(&gpu.dwriteFactory));
  if (FAILED(hr) || !gpu.dwriteFactory) {
    std::fprintf(stderr, "native renderer: DirectWrite setup failed (0x%08lx)\n",
                 static_cast<unsigned long>(hr));
    return false;
  }
  hr = CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                        __uuidof(IWICImagingFactory), reinterpret_cast<void **>(&gpu.wicFactory));
  if (FAILED(hr) || !gpu.wicFactory) {
    std::fprintf(stderr, "native renderer: WIC imaging factory setup failed (0x%08lx)\n",
                 static_cast<unsigned long>(hr));
    return false;
  }

  ID3DBlob *vsBlob = nullptr;
  ID3DBlob *solidBlob = nullptr;
  ID3DBlob *textureBlob = nullptr;
  bool ok = compileShader("VSMain", "vs_5_0", &vsBlob) &&
            compileShader("PS_Solid", "ps_5_0", &solidBlob) &&
            compileShader("PS_Texture", "ps_5_0", &textureBlob);
  if (ok) {
    ok = SUCCEEDED(gpu.device->CreateVertexShader(vsBlob->GetBufferPointer(), vsBlob->GetBufferSize(), nullptr,
                                                  &gpu.vertexShader)) &&
         SUCCEEDED(gpu.device->CreatePixelShader(solidBlob->GetBufferPointer(), solidBlob->GetBufferSize(),
                                                 nullptr, &gpu.solidPixelShader)) &&
         SUCCEEDED(gpu.device->CreatePixelShader(textureBlob->GetBufferPointer(), textureBlob->GetBufferSize(),
                                                 nullptr, &gpu.texturePixelShader));
  }
  release(vsBlob);
  release(solidBlob);
  release(textureBlob);
  if (!ok) return false;

  D3D11_BUFFER_DESC cb{};
  cb.ByteWidth = 16;
  cb.Usage = D3D11_USAGE_DYNAMIC;
  cb.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
  cb.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;
  if (FAILED(gpu.device->CreateBuffer(&cb, nullptr, &gpu.colorBuffer))) return false;

  D3D11_SAMPLER_DESC sd{};
  sd.Filter = D3D11_FILTER_MIN_MAG_MIP_LINEAR;
  sd.AddressU = sd.AddressV = sd.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
  sd.ComparisonFunc = D3D11_COMPARISON_ALWAYS;
  sd.MaxLOD = FLT_MAX;
  if (FAILED(gpu.device->CreateSamplerState(&sd, &gpu.sampler))) return false;
  return true;
}

bool createTarget(Gpu &gpu, UINT width, UINT height, Target &target, bool shared = false) {
  destroyTarget(target);
  if (width == 0 || height == 0) return false;
  target.width = width;
  target.height = height;
  D3D11_TEXTURE2D_DESC desc{};
  desc.Width = width;
  desc.Height = height;
  desc.MipLevels = 1;
  desc.ArraySize = 1;
  desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
  desc.SampleDesc.Count = 1;
  desc.Usage = D3D11_USAGE_DEFAULT;
  desc.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
  if (shared) desc.MiscFlags = D3D11_RESOURCE_MISC_SHARED;
  if (FAILED(gpu.device->CreateTexture2D(&desc, nullptr, &target.texture)) ||
      FAILED(gpu.device->CreateRenderTargetView(target.texture, nullptr, &target.rtv)) ||
      FAILED(gpu.device->CreateShaderResourceView(target.texture, nullptr, &target.srv))) {
    destroyTarget(target);
    return false;
  }
  IDXGISurface *surface = nullptr;
  if (SUCCEEDED(target.texture->QueryInterface(__uuidof(IDXGISurface), reinterpret_cast<void **>(&surface))) &&
      surface) {
    D2D1_BITMAP_PROPERTIES1 properties{};
    properties.bitmapOptions = D2D1_BITMAP_OPTIONS_TARGET;
    properties.pixelFormat = D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED);
    properties.dpiX = 96.0f;
    properties.dpiY = 96.0f;
    HRESULT hr = gpu.d2dContext->CreateBitmapFromDxgiSurface(surface, &properties, &target.d2dTarget);
    release(surface);
    if (FAILED(hr)) {
      destroyTarget(target);
      return false;
    }
  } else {
    release(surface);
    destroyTarget(target);
    return false;
  }
  return true;
}

void setViewport(ID3D11DeviceContext *context, float x, float y, float width, float height) {
  D3D11_VIEWPORT vp{};
  vp.TopLeftX = x;
  vp.TopLeftY = y;
  vp.Width = width;
  vp.Height = height;
  vp.MinDepth = 0.0f;
  vp.MaxDepth = 1.0f;
  context->RSSetViewports(1, &vp);
}

void clearTarget(ID3D11DeviceContext *context, ID3D11RenderTargetView *rtv, Color color) {
  const float values[4] = {color.r, color.g, color.b, color.a};
  context->ClearRenderTargetView(rtv, values);
}

[[maybe_unused]] void drawSolid(Gpu &gpu, Target &target, const RectF &rect, const Color &color) {
  const float x = rect.x * target.width;
  const float y = rect.y * target.height;
  const float w = rect.w * target.width;
  const float h = rect.h * target.height;
  if (w <= 0.0f || h <= 0.0f) return;
  setViewport(gpu.context, x, y, w, h);
  D3D11_MAPPED_SUBRESOURCE mapped{};
  if (SUCCEEDED(gpu.context->Map(gpu.colorBuffer, 0, D3D11_MAP_WRITE_DISCARD, 0, &mapped))) {
    const float rgba[4] = {color.r, color.g, color.b, color.a};
    std::memcpy(mapped.pData, rgba, sizeof(rgba));
    gpu.context->Unmap(gpu.colorBuffer, 0);
  }
  gpu.context->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
  gpu.context->IASetInputLayout(nullptr);
  gpu.context->VSSetShader(gpu.vertexShader, nullptr, 0);
  gpu.context->PSSetShader(gpu.solidPixelShader, nullptr, 0);
  gpu.context->PSSetConstantBuffers(0, 1, &gpu.colorBuffer);
  gpu.context->Draw(3, 0);
}

void drawTexture(Gpu &gpu, Target &target, const RectF &rect, ID3D11ShaderResourceView *srv) {
  if (!srv) return;
  setViewport(gpu.context, rect.x * target.width, rect.y * target.height, rect.w * target.width,
              rect.h * target.height);
  gpu.context->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
  gpu.context->IASetInputLayout(nullptr);
  gpu.context->VSSetShader(gpu.vertexShader, nullptr, 0);
  gpu.context->PSSetShader(gpu.texturePixelShader, nullptr, 0);
  gpu.context->PSSetShaderResources(0, 1, &srv);
  gpu.context->PSSetSamplers(0, 1, &gpu.sampler);
  gpu.context->Draw(3, 0);
  ID3D11ShaderResourceView *nullSrv = nullptr;
  gpu.context->PSSetShaderResources(0, 1, &nullSrv);
}

D2D1_COLOR_F toD2D(const Color &color) {
  return D2D1::ColorF(color.r, color.g, color.b, color.a);
}

ID2D1Bitmap1 *imageBitmap(Gpu &gpu, const std::wstring &path) {
  auto existing = gpu.images.find(path);
  if (existing != gpu.images.end()) return existing->second;
  if (!gpu.wicFactory || path.empty()) return nullptr;
  IWICBitmapDecoder *decoder = nullptr;
  IWICBitmapFrameDecode *frame = nullptr;
  IWICFormatConverter *converter = nullptr;
  ID2D1Bitmap1 *bitmap = nullptr;
  HRESULT hr = gpu.wicFactory->CreateDecoderFromFilename(
      path.c_str(), nullptr, GENERIC_READ, WICDecodeMetadataCacheOnLoad, &decoder);
  if (SUCCEEDED(hr) && decoder) hr = decoder->GetFrame(0, &frame);
  if (SUCCEEDED(hr) && frame) hr = gpu.wicFactory->CreateFormatConverter(&converter);
  if (SUCCEEDED(hr) && converter) {
    hr = converter->Initialize(frame, GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, nullptr, 0.0f,
                               WICBitmapPaletteTypeCustom);
  }
  if (SUCCEEDED(hr) && converter) hr = gpu.d2dContext->CreateBitmapFromWicBitmap(converter, nullptr, &bitmap);
  release(converter);
  release(frame);
  release(decoder);
  if (FAILED(hr) || !bitmap) return nullptr;
  gpu.images.emplace(path, bitmap);
  return bitmap;
}

ID2D1Bitmap1 *blurredImageBitmap(Gpu &gpu, const std::wstring &path, float sigma) {
  if (path.empty() || sigma <= 0.01f) return imageBitmap(gpu, path);
  const std::wstring key = path + L"|blur|" + std::to_wstring(static_cast<int>(sigma * 10.0f + 0.5f));
  auto found = gpu.blurredImages.find(key);
  if (found != gpu.blurredImages.end()) return found->second;
  ID2D1Bitmap1 *base = imageBitmap(gpu, path);
  if (!base) return nullptr;
  ID2D1Effect *effect = nullptr;
  HRESULT hr = gpu.d2dContext->CreateEffect(CLSID_D2D1GaussianBlur, &effect);
  if (FAILED(hr) || !effect) return base;
  effect->SetInput(0, base);
  effect->SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, std::max(0.1f, sigma));
  effect->SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_BORDER_MODE_SOFT);
  const D2D1_SIZE_F size = base->GetSize();
  const D2D1_BITMAP_PROPERTIES1 properties = D2D1::BitmapProperties1(
      D2D1_BITMAP_OPTIONS_TARGET,
      D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED), 96.0f, 96.0f);
  ID2D1Bitmap1 *target = nullptr;
  hr = gpu.d2dContext->CreateBitmap(D2D1::SizeU(static_cast<UINT32>(size.width), static_cast<UINT32>(size.height)),
                                    nullptr, 0, &properties, &target);
  ID2D1Image *output = nullptr;
  if (SUCCEEDED(hr) && target) {
    effect->GetOutput(&output);
    gpu.d2dContext->SetTarget(target);
    gpu.d2dContext->BeginDraw();
    gpu.d2dContext->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
    gpu.d2dContext->DrawImage(output);
    const HRESULT end = gpu.d2dContext->EndDraw();
    gpu.d2dContext->SetTarget(nullptr);
    if (FAILED(end)) {
      release(target);
      target = nullptr;
    }
  }
  release(output);
  release(effect);
  if (!target) return base;
  gpu.blurredImages.emplace(key, target);
  return target;
}

MediaState *openMediaSource(Gpu &gpu, const std::wstring &path) {
  MediaState *state = new MediaState();
  IMFAttributes *attributes = nullptr;
  MFCreateAttributes(&attributes, 1);
  if (attributes) attributes->SetUINT32(MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, TRUE);
  HRESULT hr = MFCreateSourceReaderFromURL(path.c_str(), attributes, &state->reader);
  release(attributes);
  if (FAILED(hr) || !state->reader) {
    std::fprintf(stderr, "native media: source reader open failed (0x%08lx)\n", static_cast<unsigned long>(hr));
    state->failed = true;
    return state;
  }
  state->reader->SetStreamSelection(static_cast<DWORD>(MF_SOURCE_READER_ALL_STREAMS), FALSE);
  state->reader->SetStreamSelection(static_cast<DWORD>(MF_SOURCE_READER_FIRST_VIDEO_STREAM), TRUE);
  IMFMediaType *outputType = nullptr;
  if (SUCCEEDED(MFCreateMediaType(&outputType)) && outputType) {
    outputType->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
    outputType->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_RGB32);
    hr = state->reader->SetCurrentMediaType(
        static_cast<DWORD>(MF_SOURCE_READER_FIRST_VIDEO_STREAM), nullptr, outputType);
  } else {
    hr = E_FAIL;
  }
  release(outputType);
  if (FAILED(hr)) {
    std::fprintf(stderr, "native media: RGB32 type setup failed (0x%08lx)\n", static_cast<unsigned long>(hr));
    state->failed = true;
    return state;
  }
  IMFMediaType *currentType = nullptr;
  if (FAILED(state->reader->GetCurrentMediaType(
          static_cast<DWORD>(MF_SOURCE_READER_FIRST_VIDEO_STREAM), &currentType)) ||
      !currentType) {
    state->failed = true;
    return state;
  }
  UINT32 width = 0;
  UINT32 height = 0;
  MFGetAttributeSize(currentType, MF_MT_FRAME_SIZE, &width, &height);
  UINT32 strideAttribute = 0;
  if (FAILED(currentType->GetUINT32(MF_MT_DEFAULT_STRIDE, &strideAttribute))) {
    strideAttribute = width * 4;
  }
  release(currentType);
  state->width = width;
  state->height = height;
  state->stride = static_cast<LONG>(strideAttribute);
  if (state->width == 0 || state->height == 0) {
    state->failed = true;
    return state;
  }
  const D2D1_BITMAP_PROPERTIES properties = D2D1::BitmapProperties(
      D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE), 96.0f, 96.0f);
  hr = gpu.d2dContext->CreateBitmap(D2D1::SizeU(state->width, state->height), nullptr, 0,
                                    properties, &state->bitmap);
  if (FAILED(hr) || !state->bitmap) state->failed = true;
  if (state->failed) {
    std::fprintf(stderr, "native media: bitmap setup failed (0x%08lx, %ux%u)\n",
                 static_cast<unsigned long>(hr), state->width, state->height);
  }
  return state;
}

MediaState *openCameraSource(Gpu &gpu, int deviceIndex) {
  MediaState *state = new MediaState();
  IMFAttributes *enumAttributes = nullptr;
  MFCreateAttributes(&enumAttributes, 1);
  if (enumAttributes) {
    enumAttributes->SetGUID(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                            MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID);
  }
  IMFActivate **devices = nullptr;
  UINT32 count = 0;
  HRESULT hr = MFEnumDeviceSources(enumAttributes, &devices, &count);
  release(enumAttributes);
  if (FAILED(hr) || !devices || count == 0) {
    if (devices) {
      for (UINT32 i = 0; i < count; ++i) release(devices[i]);
      CoTaskMemFree(devices);
    }
    std::fprintf(stderr, "native camera: no video capture devices found (0x%08lx)\n",
                 static_cast<unsigned long>(hr));
    state->failed = true;
    return state;
  }
  const UINT32 selected = static_cast<UINT32>(std::max(0, std::min(deviceIndex, static_cast<int>(count) - 1)));
  IMFMediaSource *source = nullptr;
  hr = devices[selected]->ActivateObject(__uuidof(IMFMediaSource), reinterpret_cast<void **>(&source));
  for (UINT32 i = 0; i < count; ++i) release(devices[i]);
  CoTaskMemFree(devices);
  if (FAILED(hr) || !source) {
    std::fprintf(stderr, "native camera: device activation failed (0x%08lx)\n", static_cast<unsigned long>(hr));
    state->failed = true;
    return state;
  }
  IMFAttributes *readerAttributes = nullptr;
  MFCreateAttributes(&readerAttributes, 1);
  if (readerAttributes) readerAttributes->SetUINT32(MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, TRUE);
  hr = MFCreateSourceReaderFromMediaSource(source, readerAttributes, &state->reader);
  release(readerAttributes);
  release(source);
  if (FAILED(hr) || !state->reader) {
    state->failed = true;
    return state;
  }
  state->reader->SetStreamSelection(static_cast<DWORD>(MF_SOURCE_READER_ALL_STREAMS), FALSE);
  state->reader->SetStreamSelection(static_cast<DWORD>(MF_SOURCE_READER_FIRST_VIDEO_STREAM), TRUE);
  IMFMediaType *outputType = nullptr;
  MFCreateMediaType(&outputType);
  if (outputType) {
    outputType->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
    outputType->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_RGB32);
    hr = state->reader->SetCurrentMediaType(
        static_cast<DWORD>(MF_SOURCE_READER_FIRST_VIDEO_STREAM), nullptr, outputType);
    release(outputType);
  } else {
    hr = E_FAIL;
  }
  if (FAILED(hr)) {
    state->failed = true;
    return state;
  }
  IMFMediaType *currentType = nullptr;
  if (FAILED(state->reader->GetCurrentMediaType(
          static_cast<DWORD>(MF_SOURCE_READER_FIRST_VIDEO_STREAM), &currentType)) ||
      !currentType) {
    state->failed = true;
    return state;
  }
  UINT32 width = 0;
  UINT32 height = 0;
  MFGetAttributeSize(currentType, MF_MT_FRAME_SIZE, &width, &height);
  UINT32 strideAttribute = 0;
  if (FAILED(currentType->GetUINT32(MF_MT_DEFAULT_STRIDE, &strideAttribute))) {
    strideAttribute = width * 4;
  }
  release(currentType);
  state->width = width;
  state->height = height;
  state->stride = static_cast<LONG>(strideAttribute);
  if (width == 0 || height == 0) {
    state->failed = true;
    return state;
  }
  const D2D1_BITMAP_PROPERTIES properties = D2D1::BitmapProperties(
      D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE), 96.0f, 96.0f);
  hr = gpu.d2dContext->CreateBitmap(D2D1::SizeU(width, height), nullptr, 0, properties, &state->bitmap);
  if (FAILED(hr) || !state->bitmap) state->failed = true;
  return state;
}

void seekMediaStart(MediaState *state) {
  if (!state->reader) return;
  PROPVARIANT position{};
  position.vt = VT_EMPTY;
  state->reader->SetCurrentPosition(GUID_NULL, position);
  state->ended = false;
}

bool decodeMediaFrame(Gpu &gpu, MediaState *state) {
  if (!state || !state->reader || state->failed) return false;
  for (int attempt = 0; attempt < 8; ++attempt) {
    DWORD flags = 0;
    LONGLONG timestamp = 0;
    IMFSample *sample = nullptr;
    const HRESULT readResult = state->reader->ReadSample(
        static_cast<DWORD>(MF_SOURCE_READER_FIRST_VIDEO_STREAM), 0, nullptr, &flags, &timestamp, &sample);
    if (FAILED(readResult)) {
      std::fprintf(stderr, "native media: ReadSample failed (0x%08lx)\n", static_cast<unsigned long>(readResult));
      state->failed = true;
      release(sample);
      return false;
    }
    if (flags & MF_SOURCE_READERF_ENDOFSTREAM) {
      state->ended = true;
      release(sample);
      return false;
    }
    if (!sample) continue;
    LONGLONG duration = 0;
    if (SUCCEEDED(sample->GetSampleDuration(&duration)) && duration > 0) {
      state->frameDurationMs = static_cast<float>(duration / 10000.0);
    }
    IMFMediaBuffer *buffer = nullptr;
    HRESULT hr = sample->ConvertToContiguousBuffer(&buffer);
    BYTE *data = nullptr;
    DWORD maxLength = 0;
    DWORD currentLength = 0;
    if (SUCCEEDED(hr) && buffer) hr = buffer->Lock(&data, &maxLength, &currentLength);
    if (SUCCEEDED(hr) && data && state->bitmap) {
      const LONG stride = state->stride != 0 ? state->stride : static_cast<LONG>(state->width * 4);
      if (stride < 0) {
        const LONG absoluteStride = -stride;
        std::vector<uint8_t> flipped(static_cast<size_t>(state->width) * state->height * 4);
        for (UINT y = 0; y < state->height; ++y) {
          const uint8_t *source = data + static_cast<size_t>(state->height - 1 - y) *
                                           static_cast<size_t>(absoluteStride);
          std::memcpy(flipped.data() + static_cast<size_t>(y) * state->width * 4, source,
                      static_cast<size_t>(state->width) * 4);
        }
        state->bitmap->CopyFromMemory(nullptr, flipped.data(), state->width * 4);
      } else {
        state->bitmap->CopyFromMemory(nullptr, data, static_cast<UINT32>(stride));
      }
      state->hasFrame = true;
      gpu.mediaFramesDecoded += 1;
    }
    if (buffer) buffer->Unlock();
    release(buffer);
    release(sample);
    return state->hasFrame;
  }
  return false;
}

ID2D1Bitmap *mediaBitmap(Gpu &gpu, const Layer &layer, float timeMs) {
  const bool camera = layer.kind == LayerKind::Camera;
  if (!camera && layer.imagePath.empty()) return nullptr;
  const std::wstring key =
      camera ? L"camera:" + std::to_wstring(layer.deviceIndex)
             : layer.imagePath + (layer.mediaLoop ? L"|loop" : L"|once");
  auto existing = gpu.media.find(key);
  MediaState *state = nullptr;
  if (existing == gpu.media.end()) {
    state = camera ? openCameraSource(gpu, layer.deviceIndex) : openMediaSource(gpu, layer.imagePath);
    gpu.media.emplace(key, state);
  } else {
    state = existing->second;
  }
  const uint64_t now = static_cast<uint64_t>(std::max(0.0f, timeMs));
  if (camera && state && state->failed) {
    if (state->nextAttemptAt == 0) state->nextAttemptAt = now + 2000;
    if (now < state->nextAttemptAt) return state->bitmap;
    release(state->bitmap);
    release(state->reader);
    delete state;
    state = openCameraSource(gpu, layer.deviceIndex);
    gpu.media[key] = state;
    if (state && state->failed) state->nextAttemptAt = now + 2000;
  }
  if (!state || state->failed || !state->bitmap) return nullptr;
  if (!state->hasFrame) {
    if (!decodeMediaFrame(gpu, state)) return nullptr;
    state->nextDueMs = static_cast<LONGLONG>(timeMs + state->frameDurationMs);
    return state->bitmap;
  }
  if (timeMs > static_cast<float>(state->nextDueMs) + 500.0f) {
    state->nextDueMs = static_cast<LONGLONG>(timeMs);
  }
  int decoded = 0;
  while (timeMs >= static_cast<float>(state->nextDueMs) && decoded < 4) {
    bool ok = decodeMediaFrame(gpu, state);
    if (!ok && state->ended && layer.mediaLoop) {
      seekMediaStart(state);
      ok = decodeMediaFrame(gpu, state);
    }
    if (!ok) break;
    state->nextDueMs += static_cast<LONGLONG>(std::max(1.0f, state->frameDurationMs));
    ++decoded;
  }
  return state->bitmap;
}

bool parseCaptureSource(const std::wstring &sourceId, CaptureState &state) {
  if (sourceId.rfind(L"screen:", 0) == 0) {
    const std::wstring rest = sourceId.substr(7);
    const size_t colon = rest.find(L':');
    const int index = std::max(0, static_cast<int>(std::wcstol(rest.substr(0, colon).c_str(), nullptr, 10)));
    const std::vector<RECT> monitors = monitorRects();
    if (index >= static_cast<int>(monitors.size())) return false;
    state.sourceRect = monitors[static_cast<size_t>(index)];
    state.width = static_cast<UINT>(state.sourceRect.right - state.sourceRect.left);
    state.height = static_cast<UINT>(state.sourceRect.bottom - state.sourceRect.top);
    return state.width > 0 && state.height > 0;
  }
  if (sourceId.rfind(L"window:", 0) == 0) {
    const std::wstring rest = sourceId.substr(7);
    const size_t colon = rest.find(L':');
    const unsigned long long handle = std::wcstoull(rest.substr(0, colon).c_str(), nullptr, 10);
    state.hwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(handle));
    RECT bounds{};
    if (!state.hwnd || !IsWindow(state.hwnd) || !GetClientRect(state.hwnd, &bounds)) return false;
    state.width = static_cast<UINT>(bounds.right - bounds.left);
    state.height = static_cast<UINT>(bounds.bottom - bounds.top);
    return state.width > 0 && state.height > 0;
  }
  return false;
}

CaptureState *openCaptureSource(Gpu &gpu, const std::wstring &sourceId) {
  CaptureState *state = new CaptureState();
  if (!parseCaptureSource(sourceId, *state)) {
    state->failed = true;
    return state;
  }
  state->memoryDC = CreateCompatibleDC(nullptr);
  BITMAPINFO info{};
  info.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
  info.bmiHeader.biWidth = static_cast<LONG>(state->width);
  info.bmiHeader.biHeight = -static_cast<LONG>(state->height);
  info.bmiHeader.biPlanes = 1;
  info.bmiHeader.biBitCount = 32;
  info.bmiHeader.biCompression = BI_RGB;
  state->bitmapHandle = CreateDIBSection(state->memoryDC, &info, DIB_RGB_COLORS, &state->bits, nullptr, 0);
  if (!state->memoryDC || !state->bitmapHandle || !state->bits) {
    state->failed = true;
    return state;
  }
  SelectObject(state->memoryDC, state->bitmapHandle);
  const D2D1_BITMAP_PROPERTIES properties = D2D1::BitmapProperties(
      D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE), 96.0f, 96.0f);
  HRESULT hr = gpu.d2dContext->CreateBitmap(D2D1::SizeU(state->width, state->height), state->bits,
                                            state->width * 4, properties, &state->bitmap);
  if (FAILED(hr) || !state->bitmap) state->failed = true;
  return state;
}

bool captureScreenFrame(Gpu &gpu, CaptureState &state) {
  if (state.failed || !state.memoryDC || !state.bits) return false;
  if (state.hwnd) {
    HDC windowDC = GetWindowDC(state.hwnd);
    if (!windowDC) return false;
    const BOOL copied = BitBlt(state.memoryDC, 0, 0, static_cast<int>(state.width),
                               static_cast<int>(state.height), windowDC, 0, 0, SRCCOPY | CAPTUREBLT);
    ReleaseDC(state.hwnd, windowDC);
    if (!copied) return false;
  } else {
    HDC screenDC = GetDC(nullptr);
    if (!screenDC) return false;
    const BOOL copied = BitBlt(state.memoryDC, 0, 0, static_cast<int>(state.width),
                               static_cast<int>(state.height), screenDC, state.sourceRect.left,
                               state.sourceRect.top, SRCCOPY | CAPTUREBLT);
    ReleaseDC(nullptr, screenDC);
    if (!copied) return false;
  }
  state.bitmap->CopyFromMemory(nullptr, state.bits, state.width * 4);
  gpu.captureFramesCaptured += 1;
  return true;
}

ID2D1Bitmap *captureBitmap(Gpu &gpu, const Layer &layer, float timeMs) {
  const std::wstring &sourceId = layer.imagePath;
  auto existing = gpu.captures.find(sourceId);
  CaptureState *state = nullptr;
  if (existing == gpu.captures.end()) {
    state = openCaptureSource(gpu, sourceId);
    gpu.captures.emplace(sourceId, state);
    if (!state->failed) captureScreenFrame(gpu, *state);
    state->nextCaptureAt = static_cast<uint64_t>(std::max(0.0f, timeMs)) + 33;
  } else {
    state = existing->second;
  }
  const uint64_t attemptNow = static_cast<uint64_t>(std::max(0.0f, timeMs));
  if (state && state->failed) {
    if (state->nextAttemptAt == 0) state->nextAttemptAt = attemptNow + 2000;
    if (attemptNow < state->nextAttemptAt) return state->bitmap;
    release(state->bitmap);
    if (state->memoryDC) DeleteDC(state->memoryDC);
    if (state->bitmapHandle) DeleteObject(state->bitmapHandle);
    delete state;
    state = openCaptureSource(gpu, sourceId);
    gpu.captures[sourceId] = state;
    if (state->failed) state->nextAttemptAt = attemptNow + 2000;
    if (!state->failed) captureScreenFrame(gpu, *state);
    state->nextCaptureAt = attemptNow + 33;
  }
  if (!state) return nullptr;
  if (static_cast<uint64_t>(std::max(0.0f, timeMs)) >= state->nextCaptureAt) {
    captureScreenFrame(gpu, *state);
    state->nextCaptureAt = static_cast<uint64_t>(std::max(0.0f, timeMs)) + 33;
  }
  return state->bitmap;
}

uint32_t readLe32(const uint8_t *data) {
  return static_cast<uint32_t>(data[0]) | (static_cast<uint32_t>(data[1]) << 8) |
         (static_cast<uint32_t>(data[2]) << 16) | (static_cast<uint32_t>(data[3]) << 24);
}

bool connectNdiRaw(NdiState &state, const std::wstring &url) {
  const int length = WideCharToMultiByte(CP_UTF8, 0, url.c_str(), -1, nullptr, 0, nullptr, nullptr);
  if (length <= 1) return false;
  std::string text(static_cast<size_t>(length), '\0');
  WideCharToMultiByte(CP_UTF8, 0, url.c_str(), -1, text.data(), length, nullptr, nullptr);
  while (!text.empty() && text.back() == '\0') text.pop_back();
  const size_t schemeEnd = text.find("://");
  if (schemeEnd == std::string::npos) return false;
  std::string rest = text.substr(schemeEnd + 3);
  std::string hostPort;
  std::string path = "/";
  const size_t slash = rest.find('/');
  if (slash != std::string::npos) {
    hostPort = rest.substr(0, slash);
    path = rest.substr(slash);
  } else {
    hostPort = rest;
  }
  std::string host = hostPort;
  std::string port = "80";
  const size_t colon = hostPort.rfind(':');
  if (colon != std::string::npos) {
    host = hostPort.substr(0, colon);
    port = hostPort.substr(colon + 1);
  }
  addrinfo hints{};
  hints.ai_family = AF_UNSPEC;
  hints.ai_socktype = SOCK_STREAM;
  hints.ai_protocol = IPPROTO_TCP;
  addrinfo *result = nullptr;
  if (getaddrinfo(host.c_str(), port.c_str(), &hints, &result) != 0 || !result) {
    std::fprintf(stderr, "native ndi: getaddrinfo failed for %s:%s\n", host.c_str(), port.c_str());
    return false;
  }
  SOCKET socketHandle = INVALID_SOCKET;
  for (addrinfo *candidate = result; candidate; candidate = candidate->ai_next) {
    socketHandle = socket(candidate->ai_family, candidate->ai_socktype, candidate->ai_protocol);
    if (socketHandle == INVALID_SOCKET) continue;
    if (connect(socketHandle, candidate->ai_addr, static_cast<int>(candidate->ai_addrlen)) == 0) break;
    closesocket(socketHandle);
    socketHandle = INVALID_SOCKET;
  }
  freeaddrinfo(result);
  if (socketHandle == INVALID_SOCKET) {
    std::fprintf(stderr, "native ndi: socket connect failed for %s:%s\n", host.c_str(), port.c_str());
    return false;
  }
  const int noDelay = 1;
  setsockopt(socketHandle, IPPROTO_TCP, TCP_NODELAY,
             reinterpret_cast<const char *>(&noDelay), sizeof(noDelay));
  const std::string request = "GET " + path + " HTTP/1.1\r\nHost: " + hostPort +
                              "\r\nConnection: keep-alive\r\n\r\n";
  send(socketHandle, request.c_str(), static_cast<int>(request.size()), 0);
  u_long nonBlocking = 1;
  ioctlsocket(socketHandle, FIONBIO, &nonBlocking);
  state.socket = socketHandle;
  state.buffer.clear();
  state.failed = false;
  return true;
}

void closeNdiSocket(NdiState &state) {
  if (state.socket != INVALID_SOCKET) {
    closesocket(state.socket);
    state.socket = INVALID_SOCKET;
  }
  state.buffer.clear();
  state.readOffset = 0;
}

/* RGBA8 -> BGRA8 with opaque alpha for the Direct2D bitmap.  Unaligned SSE2
 * handles the common widths in 4-pixel chunks; scalar tail keeps odd widths. */
void convertRgbaToBgra(uint8_t *dst, const uint8_t *src, size_t pixelCount) {
#if LP_RENDERER_HAVE_SSE2
  const __m128i rbMask = _mm_set1_epi32(0x00FF00FF);
  const __m128i gMask = _mm_set1_epi32(0x0000FF00);
  const __m128i alphaMask = _mm_set1_epi32(static_cast<int>(0xFF000000u));
  size_t i = 0;
  for (; i + 4 <= pixelCount; i += 4) {
    const __m128i v = _mm_loadu_si128(reinterpret_cast<const __m128i *>(src + i * 4));
    __m128i rb = _mm_and_si128(v, rbMask);
    rb = _mm_or_si128(_mm_slli_epi32(rb, 16), _mm_srli_epi32(rb, 16));
    const __m128i out = _mm_or_si128(_mm_or_si128(rb, _mm_and_si128(v, gMask)), alphaMask);
    _mm_storeu_si128(reinterpret_cast<__m128i *>(dst + i * 4), out);
  }
  for (; i < pixelCount; ++i) {
    dst[i * 4 + 0] = src[i * 4 + 2];
    dst[i * 4 + 1] = src[i * 4 + 1];
    dst[i * 4 + 2] = src[i * 4 + 0];
    dst[i * 4 + 3] = 255;
  }
#else
  for (size_t i = 0; i < pixelCount; ++i) {
    dst[i * 4 + 0] = src[i * 4 + 2];
    dst[i * 4 + 1] = src[i * 4 + 1];
    dst[i * 4 + 2] = src[i * 4 + 0];
    dst[i * 4 + 3] = 255;
  }
#endif
}

ID2D1Bitmap *ndiBitmap(Gpu &gpu, const Layer &layer, float timeMs) {
  const std::wstring &url = layer.imagePath;
  auto existing = gpu.ndiStreams.find(url);
  NdiState *state = nullptr;
  if (existing == gpu.ndiStreams.end()) {
    state = new NdiState();
    gpu.ndiStreams.emplace(url, state);
  } else {
    state = existing->second;
  }
  if (!state || state->failed) return nullptr;
  const uint64_t now = static_cast<uint64_t>(std::max(0.0f, timeMs));
  /* Multiple NDI layers can share one URL; only drain/upload the stream once
   * per render tick. */
  if (state->lastPollMs == now) return state->bitmap;
  state->lastPollMs = now;
  if (state->socket == INVALID_SOCKET && now >= state->nextAttemptAt) {
    if (!connectNdiRaw(*state, url)) {
      state->nextAttemptAt = now + 1000;
      return state->bitmap;
    }
  }
  if (state->socket == INVALID_SOCKET) return state->bitmap;

  uint8_t chunk[65536];
  for (;;) {
    const int received = recv(state->socket, reinterpret_cast<char *>(chunk), sizeof(chunk), 0);
    if (received > 0) {
      state->buffer.insert(state->buffer.end(), chunk, chunk + received);
      if (state->buffer.size() > 64 * 1024 * 1024) {
        closeNdiSocket(*state);
        state->nextAttemptAt = now + 1000;
        return state->bitmap;
      }
      continue;
    }
    if (received == 0) {
      closeNdiSocket(*state);
      state->nextAttemptAt = now + 1000;
      break;
    }
    const int error = WSAGetLastError();
    if (error != WSAEWOULDBLOCK) {
      closeNdiSocket(*state);
      state->nextAttemptAt = now + 1000;
    }
    break;
  }

  if (state->buffer.empty()) return state->bitmap;
  size_t offset = state->readOffset;
  if (offset > state->buffer.size()) {
    state->buffer.clear();
    state->readOffset = 0;
    offset = 0;
  }
  auto failConnection = [&]() {
    closeNdiSocket(*state);
    state->nextAttemptAt = now + 1000;
  };
  auto compactBuffer = [&]() {
    if (offset == 0) {
      state->readOffset = 0;
      return;
    }
    if (offset >= state->buffer.size()) {
      state->buffer.clear();
      offset = 0;
      state->readOffset = 0;
      return;
    }
    if (offset > 1024 * 1024 || offset * 2 >= state->buffer.size()) {
      state->buffer.erase(state->buffer.begin(),
                          state->buffer.begin() + static_cast<std::ptrdiff_t>(offset));
      offset = 0;
    }
    state->readOffset = offset;
  };

  if (state->buffer.size() - offset >= 5 &&
      std::memcmp(state->buffer.data() + offset, "HTTP/", 5) == 0) {
    const char delimiter[] = "\r\n\r\n";
    auto begin = state->buffer.begin() + static_cast<std::ptrdiff_t>(offset);
    auto headerEnd = std::search(begin, state->buffer.end(), delimiter, delimiter + 4);
    if (headerEnd == state->buffer.end()) {
      compactBuffer();
      return state->bitmap;
    }
    const std::string headers(begin, headerEnd);
    if (headers.find(" 200 ") == std::string::npos) {
      std::fprintf(stderr, "native ndi: raw endpoint rejected request\n");
      failConnection();
      return state->bitmap;
    }
    offset = static_cast<size_t>((headerEnd - state->buffer.begin()) + 4);
  }

  bool haveFrame = false;
  size_t frameOffset = 0;
  uint32_t frameWidth = 0;
  uint32_t frameHeight = 0;
  while (state->buffer.size() - offset >= 24) {
    const uint8_t *header = state->buffer.data() + offset;
    if (std::memcmp(header, "LPR1", 4) != 0) {
      std::fprintf(stderr, "native ndi: raw frame magic mismatch\n");
      failConnection();
      return state->bitmap;
    }
    const uint32_t width = readLe32(header + 4);
    const uint32_t height = readLe32(header + 8);
    const uint32_t format = readLe32(header + 12);
    const uint32_t payload = readLe32(header + 16);
    if (format != 1 || width == 0 || height == 0 || width > 16384 || height > 16384 ||
        payload != width * height * 4 || payload > 512u * 1024u * 1024u) {
      std::fprintf(stderr, "native ndi: invalid raw frame header\n");
      failConnection();
      return state->bitmap;
    }
    const size_t total = 24u + static_cast<size_t>(payload);
    if (state->buffer.size() - offset < total) break;
    frameOffset = offset;
    frameWidth = width;
    frameHeight = height;
    haveFrame = true;
    offset += total;
  }

  /* Drain the socket above may have queued several complete frames.  Only the
   * newest one is converted and uploaded; older buffered frames are skipped. */
  if (haveFrame) {
    if (!state->bitmap || state->width != frameWidth || state->height != frameHeight) {
      release(state->bitmap);
      state->width = frameWidth;
      state->height = frameHeight;
      const D2D1_BITMAP_PROPERTIES properties = D2D1::BitmapProperties(
          D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE), 96.0f, 96.0f);
      if (FAILED(gpu.d2dContext->CreateBitmap(D2D1::SizeU(frameWidth, frameHeight), nullptr, 0,
                                              properties, &state->bitmap))) {
        failConnection();
        return state->bitmap;
      }
    }
    const size_t bytes = static_cast<size_t>(frameWidth) * frameHeight * 4;
    if (state->bgra.size() < bytes) state->bgra.resize(bytes);
    const uint8_t *rgba = state->buffer.data() + frameOffset + 24;
    convertRgbaToBgra(state->bgra.data(), rgba,
                      static_cast<size_t>(frameWidth) * frameHeight);
    state->bitmap->CopyFromMemory(nullptr, state->bgra.data(), frameWidth * 4);
    gpu.ndiFramesDecoded += 1;
  }
  compactBuffer();
  return state->bitmap;
}

struct FrameClient {
  SOCKET socket = INVALID_SOCKET;
  std::string request;
  bool ready = false;
};

SOCKET openProgramFrameServer(uint16_t &port) {
  port = 0;
  SOCKET listener = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
  if (listener == INVALID_SOCKET) return INVALID_SOCKET;
  sockaddr_in address{};
  address.sin_family = AF_INET;
  address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  address.sin_port = 0;
  if (bind(listener, reinterpret_cast<sockaddr *>(&address), sizeof(address)) != 0 ||
      listen(listener, 4) != 0) {
    closesocket(listener);
    return INVALID_SOCKET;
  }
  int length = sizeof(address);
  getsockname(listener, reinterpret_cast<sockaddr *>(&address), &length);
  port = ntohs(address.sin_port);
  u_long nonBlocking = 1;
  ioctlsocket(listener, FIONBIO, &nonBlocking);
  return listener;
}

void pollProgramFrameClients(SOCKET listener, std::vector<FrameClient> &clients) {
  if (listener == INVALID_SOCKET) return;
  for (;;) {
    SOCKET accepted = accept(listener, nullptr, nullptr);
    if (accepted == INVALID_SOCKET) break;
    const int noDelay = 1;
    setsockopt(accepted, IPPROTO_TCP, TCP_NODELAY,
               reinterpret_cast<const char *>(&noDelay), sizeof(noDelay));
    u_long nonBlocking = 1;
    ioctlsocket(accepted, FIONBIO, &nonBlocking);
    clients.push_back({accepted, {}, false});
  }
  for (FrameClient &client : clients) {
    if (client.ready) continue;
    char bytes[4096];
    const int received = recv(client.socket, bytes, sizeof(bytes), 0);
    if (received > 0) {
      client.request.append(bytes, static_cast<size_t>(received));
      if (client.request.find("\r\n\r\n") != std::string::npos) {
        const std::string headers =
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n"
            "Cache-Control: no-store\r\nConnection: keep-alive\r\n\r\n";
        send(client.socket, headers.c_str(), static_cast<int>(headers.size()), 0);
        client.ready = true;
      }
    } else if (received == 0 || WSAGetLastError() != WSAEWOULDBLOCK) {
      closesocket(client.socket);
      client.socket = INVALID_SOCKET;
    }
  }
  clients.erase(std::remove_if(clients.begin(), clients.end(),
                               [](const FrameClient &client) { return client.socket == INVALID_SOCKET; }),
                clients.end());
}

void serveProgramFrame(Gpu &gpu, Target &program, std::vector<FrameClient> &clients,
                       ID3D11Texture2D *&staging, UINT &stagingWidth, UINT &stagingHeight) {
  bool hasReady = false;
  for (const FrameClient &client : clients) hasReady = hasReady || client.ready;
  if (!hasReady) return;
  if (!staging || stagingWidth != program.width || stagingHeight != program.height) {
    release(staging);
    D3D11_TEXTURE2D_DESC desc{};
    program.texture->GetDesc(&desc);
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    desc.MiscFlags = 0;
    if (FAILED(gpu.device->CreateTexture2D(&desc, nullptr, &staging))) {
      staging = nullptr;
      return;
    }
    stagingWidth = program.width;
    stagingHeight = program.height;
  }
  gpu.context->CopyResource(staging, program.texture);
  gpu.context->Flush();
  D3D11_MAPPED_SUBRESOURCE mapped{};
  if (FAILED(gpu.context->Map(staging, 0, D3D11_MAP_READ, 0, &mapped))) return;
  const uint32_t width = program.width;
  const uint32_t height = program.height;
  const uint32_t payloadLength = width * height * 4;
  std::vector<uint8_t> frame(24 + payloadLength);
  std::memcpy(frame.data(), "LPR1", 4);
  const uint32_t values[5] = {width, height, 1, payloadLength, 0};
  std::memcpy(frame.data() + 4, values, 20);
  for (uint32_t y = 0; y < height; ++y) {
    const uint8_t *source = static_cast<const uint8_t *>(mapped.pData) + y * mapped.RowPitch;
    uint8_t *target = frame.data() + 24 + static_cast<size_t>(y) * width * 4;
    for (uint32_t x = 0; x < width; ++x) {
      target[x * 4 + 0] = source[x * 4 + 2];
      target[x * 4 + 1] = source[x * 4 + 1];
      target[x * 4 + 2] = source[x * 4 + 0];
      target[x * 4 + 3] = 255;
    }
  }
  gpu.context->Unmap(staging, 0);
  for (FrameClient &client : clients) {
    if (!client.ready) continue;
    size_t offset = 0;
    const uint64_t deadline = GetTickCount64() + 250;
    bool complete = true;
    while (offset < frame.size()) {
      const int sent = send(client.socket, reinterpret_cast<const char *>(frame.data() + offset),
                            static_cast<int>(frame.size() - offset), 0);
      if (sent > 0) {
        offset += static_cast<size_t>(sent);
        continue;
      }
      if (sent == SOCKET_ERROR && WSAGetLastError() == WSAEWOULDBLOCK &&
          GetTickCount64() < deadline) {
        Sleep(0);
        continue;
      }
      complete = false;
      break;
    }
    if (!complete) {
      closesocket(client.socket);
      client.socket = INVALID_SOCKET;
    }
  }
  clients.erase(std::remove_if(clients.begin(), clients.end(),
                               [](const FrameClient &client) { return client.socket == INVALID_SOCKET; }),
                clients.end());
}

void drawFittedBitmap(ID2D1DeviceContext *context, ID2D1Factory *factory, ID2D1Bitmap *bitmap,
                      const D2D1_RECT_F &rect, int fit,
                      float opacity, float cropLeft = 0.0f, float cropTop = 0.0f,
                      float cropRight = 0.0f, float cropBottom = 0.0f, float clipRadius = 0.0f) {
  const D2D1_SIZE_F imageSize = bitmap->GetSize();
  const float frameWidth = rect.right - rect.left;
  const float frameHeight = rect.bottom - rect.top;
  if (imageSize.width <= 0.0f || imageSize.height <= 0.0f || frameWidth <= 0.0f || frameHeight <= 0.0f) return;
  const float left = std::max(0.0f, std::min(0.9f, cropLeft));
  const float top = std::max(0.0f, std::min(0.9f, cropTop));
  const float right = std::max(0.0f, std::min(0.9f - left, cropRight));
  const float bottom = std::max(0.0f, std::min(0.9f - top, cropBottom));
  D2D1_RECT_F source = D2D1::RectF(
      imageSize.width * left, imageSize.height * top,
      imageSize.width * (1.0f - right), imageSize.height * (1.0f - bottom));
  const float sourceWidth = source.right - source.left;
  const float sourceHeight = source.bottom - source.top;
  if (sourceWidth <= 0.0f || sourceHeight <= 0.0f) return;
  ID2D1RoundedRectangleGeometry *clip = nullptr;
  if (clipRadius > 0.0f && factory) {
    factory->CreateRoundedRectangleGeometry(
        D2D1::RoundedRect(rect, clipRadius, clipRadius), &clip);
    if (clip) context->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), clip), nullptr);
  }
  if (fit == 1) {
    const float frameAspect = frameWidth / frameHeight;
    const float imageAspect = sourceWidth / sourceHeight;
    if (imageAspect > frameAspect) {
      const float cropWidth = sourceHeight * frameAspect;
      const float inset = (sourceWidth - cropWidth) * 0.5f;
      source.left += inset;
      source.right = source.left + cropWidth;
    } else {
      const float cropHeight = sourceWidth / frameAspect;
      const float inset = (sourceHeight - cropHeight) * 0.5f;
      source.top += inset;
      source.bottom = source.top + cropHeight;
    }
    context->DrawBitmap(bitmap, rect, opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        &source);
  } else {
    const float scale = std::min(frameWidth / sourceWidth, frameHeight / sourceHeight);
    const float width = sourceWidth * scale;
    const float height = sourceHeight * scale;
    const D2D1_RECT_F destination = D2D1::RectF(
        rect.left + (frameWidth - width) * 0.5f, rect.top + (frameHeight - height) * 0.5f,
        rect.left + (frameWidth + width) * 0.5f, rect.top + (frameHeight + height) * 0.5f);
    context->DrawBitmap(bitmap, destination, opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        &source);
  }
  if (clip) {
    context->PopLayer();
    release(clip);
  }
}

struct Motion {
  float opacity = 1.0f;
  float translateX = 0.0f;
  float translateY = 0.0f;
  float scale = 1.0f;
  float rotate = 0.0f;
};

float animationEase(float progress, int easing) {
  const float t = std::max(0.0f, std::min(1.0f, progress));
  if (easing == 0) return t;
  if (easing == 2) return t < 0.5f ? 2.0f * t * t : 1.0f - std::pow(-2.0f * t + 2.0f, 2.0f) / 2.0f;
  return 1.0f - std::pow(1.0f - t, 3.0f);
}

Motion layerMotion(const Layer &layer, float timeMs) {
  Motion motion;
  if (layer.animationPreset <= 0) return motion;
  const float duration = std::max(1.0f, layer.animationDurationMs);
  const float raw = (timeMs - std::max(0.0f, layer.animationDelayMs)) / duration;
  if (raw < 0.0f) {
    motion.opacity = 0.0f;
    return motion;
  }
  float progress = layer.animationLoop ? raw - std::floor(raw) : std::min(1.0f, raw);
  if (progress < 0.0f) progress += 1.0f;
  const float eased = animationEase(progress, layer.animationEasing);
  const float tau = 6.28318530717958647692f;
  switch (layer.animationPreset) {
    case 1:  // fade-in
      motion.opacity = eased;
      break;
    case 2:  // slide-in-left
      motion.opacity = eased;
      motion.translateX = -(1.0f - eased) * 120.0f;
      break;
    case 3:  // slide-in-right
      motion.opacity = eased;
      motion.translateX = (1.0f - eased) * 120.0f;
      break;
    case 4:  // slide-up
      motion.opacity = eased;
      motion.translateY = (1.0f - eased) * 80.0f;
      break;
    case 5:  // slide-down
      motion.opacity = eased;
      motion.translateY = -(1.0f - eased) * 80.0f;
      break;
    case 6:  // zoom-in
      motion.opacity = eased;
      motion.scale = 0.85f + 0.15f * eased;
      break;
    case 7:  // pulse
      motion.scale = 1.0f + 0.05f * std::sin(progress * tau);
      break;
    case 8:  // float
      motion.translateY = std::sin(progress * tau) * 12.0f;
      break;
    case 9:  // spin
      motion.rotate = progress * 360.0f;
      break;
    case 10:  // shake
      motion.translateX = std::sin(progress * tau * 2.0f) * 12.0f;
      break;
    default:
      break;
  }
  return motion;
}

bool sceneHasAnimation(const Scene &scene) {
  for (const Layer &layer : scene.layers) {
    if (layer.animationPreset > 0 || layer.kind == LayerKind::Media || layer.kind == LayerKind::Camera ||
        layer.kind == LayerKind::Capture || layer.kind == LayerKind::Ndi) {
      return true;
    }
  }
  return false;
}

void pruneSceneSources(Gpu &gpu, const Scene &scene) {
  for (auto &entry : gpu.blurredImages) release(entry.second);
  gpu.blurredImages.clear();
  std::unordered_set<std::wstring> usedMedia;
  std::unordered_set<std::wstring> usedCapture;
  std::unordered_set<std::wstring> usedNdi;
  std::unordered_set<std::wstring> usedImages;
  for (const Layer &layer : scene.layers) {
    if (layer.kind == LayerKind::Camera) {
      usedMedia.insert(L"camera:" + std::to_wstring(layer.deviceIndex));
    } else if (layer.kind == LayerKind::Media) {
      usedMedia.insert(layer.imagePath + (layer.mediaLoop ? L"|loop" : L"|once"));
    } else if (layer.kind == LayerKind::Capture) {
      usedCapture.insert(layer.imagePath);
    } else if (layer.kind == LayerKind::Ndi) {
      usedNdi.insert(layer.imagePath);
    } else if (layer.kind == LayerKind::Image) {
      usedImages.insert(layer.imagePath);
    }
  }
  if (!scene.backgroundImage.empty()) usedImages.insert(scene.backgroundImage);
  for (auto iterator = gpu.media.begin(); iterator != gpu.media.end();) {
    if (usedMedia.count(iterator->first)) {
      ++iterator;
      continue;
    }
    MediaState *state = iterator->second;
    if (state) {
      release(state->bitmap);
      release(state->reader);
      delete state;
    }
    iterator = gpu.media.erase(iterator);
  }
  for (auto iterator = gpu.captures.begin(); iterator != gpu.captures.end();) {
    if (usedCapture.count(iterator->first)) {
      ++iterator;
      continue;
    }
    CaptureState *state = iterator->second;
    if (state) {
      release(state->bitmap);
      if (state->memoryDC) DeleteDC(state->memoryDC);
      if (state->bitmapHandle) DeleteObject(state->bitmapHandle);
      delete state;
    }
    iterator = gpu.captures.erase(iterator);
  }
  for (auto iterator = gpu.ndiStreams.begin(); iterator != gpu.ndiStreams.end();) {
    if (usedNdi.count(iterator->first)) {
      ++iterator;
      continue;
    }
    NdiState *state = iterator->second;
    if (state) {
      release(state->bitmap);
      if (state->socket != INVALID_SOCKET) closesocket(state->socket);
      delete state;
    }
    iterator = gpu.ndiStreams.erase(iterator);
  }
  for (auto iterator = gpu.images.begin(); iterator != gpu.images.end();) {
    if (usedImages.count(iterator->first)) {
      ++iterator;
      continue;
    }
    release(iterator->second);
    iterator = gpu.images.erase(iterator);
  }
}

void rebuildFontCollection(Gpu &gpu, const std::vector<FontFile> &fonts) {
  std::vector<std::wstring> key;
  key.reserve(fonts.size());
  for (const FontFile &font : fonts) key.push_back(font.alias + L"|" + font.path);
  if (key == gpu.registeredFontKey) return;
  gpu.registeredFontKey = key;
  gpu.fontAliases.clear();
  release(gpu.customFontCollection);
  gpu.customFontCollection = nullptr;
  if (fonts.empty() || !gpu.dwriteFactory) return;
  IDWriteFactory3 *factory3 = nullptr;
  if (FAILED(gpu.dwriteFactory->QueryInterface(__uuidof(IDWriteFactory3),
                                               reinterpret_cast<void **>(&factory3))) ||
      !factory3) {
    return;
  }
  IDWriteFontSet *systemSet = nullptr;
  if (FAILED(factory3->GetSystemFontSet(&systemSet)) || !systemSet) {
    release(factory3);
    return;
  }
  for (const FontFile &font : fonts) {
    IDWriteFontSetBuilder *singleBuilder = nullptr;
    if (FAILED(factory3->CreateFontSetBuilder(&singleBuilder)) || !singleBuilder) continue;
    IDWriteFontSetBuilder2 *singleBuilder2 = nullptr;
    IDWriteFontSet *singleSet = nullptr;
    IDWriteFontCollection1 *singleCollection = nullptr;
    if (SUCCEEDED(singleBuilder->QueryInterface(__uuidof(IDWriteFontSetBuilder2),
                                                reinterpret_cast<void **>(&singleBuilder2))) &&
        singleBuilder2 && SUCCEEDED(singleBuilder2->AddFontFile(font.path.c_str()))) {
      if (SUCCEEDED(singleBuilder2->CreateFontSet(&singleSet)) && singleSet) {
        if (SUCCEEDED(factory3->CreateFontCollectionFromFontSet(singleSet, &singleCollection)) &&
            singleCollection) {
          IDWriteFontFamily1 *family = nullptr;
          if (SUCCEEDED(singleCollection->GetFontFamily(0, &family)) && family) {
            IDWriteLocalizedStrings *names = nullptr;
            if (SUCCEEDED(family->GetFamilyNames(&names)) && names) {
              UINT32 index = 0;
              BOOL exists = FALSE;
              if (FAILED(names->FindLocaleName(L"en-us", &index, &exists)) || !exists) index = 0;
              wchar_t familyName[256]{};
              if (SUCCEEDED(names->GetString(index, familyName, 256))) {
                gpu.fontAliases[font.alias] = familyName;
              }
            }
            release(names);
          }
          release(family);
        }
        release(singleCollection);
      }
      release(singleSet);
    }
    release(singleBuilder2);
    release(singleBuilder);
  }
  IDWriteFontSetBuilder *builder = nullptr;
  IDWriteFontSet *combinedSet = nullptr;
  if (SUCCEEDED(factory3->CreateFontSetBuilder(&builder)) && builder) {
    IDWriteFontSetBuilder2 *builder2 = nullptr;
    if (SUCCEEDED(builder->QueryInterface(__uuidof(IDWriteFontSetBuilder2),
                                           reinterpret_cast<void **>(&builder2))) &&
        builder2) {
      builder2->AddFontSet(systemSet);
      for (const FontFile &font : fonts) builder2->AddFontFile(font.path.c_str());
      if (SUCCEEDED(builder2->CreateFontSet(&combinedSet)) && combinedSet) {
        factory3->CreateFontCollectionFromFontSet(combinedSet, &gpu.customFontCollection);
      }
      release(combinedSet);
    }
    release(builder2);
  }
  release(builder);
  release(systemSet);
  release(factory3);
}

void renderScene(Gpu &gpu, Target &target, const Scene &scene, float timeMs = 0.0f) {
  if (!gpu.d2dContext || !gpu.dwriteFactory || !target.d2dTarget) return;
  ID2D1DeviceContext *context = gpu.d2dContext;
  const float scale = static_cast<float>(target.width) / static_cast<float>(scene.width > 0 ? scene.width : 1920);
  for (const Layer &layer : scene.layers) {
    if (layer.kind == LayerKind::Image && layer.blur > 0.0f && !layer.imagePath.empty()) {
      blurredImageBitmap(gpu, layer.imagePath, layer.blur * scale);
    }
  }
  context->SetTarget(target.d2dTarget);
  context->BeginDraw();
  context->SetTransform(D2D1::Matrix3x2F::Identity());
  if (scene.gradientBackground) {
    const float radians = scene.backgroundAngle * 3.14159265358979323846f / 180.0f;
    // Match the Chromium scene renderer: createLinearGradient(0, 0,
    // cos(angle) * width, sin(angle) * height).
    const D2D1_POINT_2F start = D2D1::Point2F(0.0f, 0.0f);
    const D2D1_POINT_2F end = D2D1::Point2F(
        std::cos(radians) * static_cast<float>(target.width),
        std::sin(radians) * static_cast<float>(target.height));
    const D2D1_GRADIENT_STOP stops[2] = {
        {0.0f, toD2D(scene.background)},
        {1.0f, toD2D(scene.backgroundTo)}
    };
    ID2D1GradientStopCollection *collection = nullptr;
    ID2D1LinearGradientBrush *brush = nullptr;
    if (SUCCEEDED(context->CreateGradientStopCollection(stops, 2, &collection)) && collection &&
        SUCCEEDED(context->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(start, end), collection, &brush)) &&
        brush) {
      context->FillRectangle(
          D2D1::RectF(0.0f, 0.0f, static_cast<float>(target.width), static_cast<float>(target.height)), brush);
    }
    release(brush);
    release(collection);
  } else {
    context->Clear(toD2D(scene.background));
  }
  if (!scene.backgroundImage.empty()) {
    ID2D1Bitmap1 *backgroundBitmap = imageBitmap(gpu, scene.backgroundImage);
    if (backgroundBitmap) {
      drawFittedBitmap(context, gpu.d2dFactory, backgroundBitmap,
                       D2D1::RectF(0.0f, 0.0f, static_cast<float>(target.width),
                                   static_cast<float>(target.height)),
                       1, 1.0f);
    }
  }

  for (const Layer &layer : scene.layers) {
    context->SetTransform(D2D1::Matrix3x2F::Identity());
    const D2D1_RECT_F rect = D2D1::RectF(
        layer.rect.x * target.width, layer.rect.y * target.height,
        (layer.rect.x + layer.rect.w) * target.width, (layer.rect.y + layer.rect.h) * target.height);
    const Motion motion = layerMotion(layer, timeMs);
    if (motion.opacity <= 0.001f) continue;
    if (motion.translateX != 0.0f || motion.translateY != 0.0f || motion.scale != 1.0f ||
        motion.rotate != 0.0f) {
      const float centerX = (rect.left + rect.right) * 0.5f;
      const float centerY = (rect.top + rect.bottom) * 0.5f;
      const D2D1::Matrix3x2F transform =
          D2D1::Matrix3x2F::Translation(centerX + motion.translateX * scale,
                                        centerY + motion.translateY * scale) *
          D2D1::Matrix3x2F::Rotation(motion.rotate) *
          D2D1::Matrix3x2F::Scale(motion.scale, motion.scale) *
          D2D1::Matrix3x2F::Translation(-centerX, -centerY);
      context->SetTransform(transform);
    }
    if ((layer.kind == LayerKind::Camera || layer.kind == LayerKind::Ndi ||
         layer.kind == LayerKind::Capture || layer.kind == LayerKind::Media) &&
        (layer.mirror || layer.flipVertical)) {
      D2D1::Matrix3x2F current = D2D1::Matrix3x2F::Identity();
      context->GetTransform(&current);
      const float mirrorCenterX = (rect.left + rect.right) * 0.5f;
      const float mirrorCenterY = (rect.top + rect.bottom) * 0.5f;
      const D2D1::Matrix3x2F flip =
          D2D1::Matrix3x2F::Translation(mirrorCenterX, mirrorCenterY) *
          D2D1::Matrix3x2F::Scale(layer.mirror ? -1.0f : 1.0f,
                                   layer.flipVertical ? -1.0f : 1.0f) *
          D2D1::Matrix3x2F::Translation(-mirrorCenterX, -mirrorCenterY);
      context->SetTransform(current * flip);
    }
    if (layer.kind == LayerKind::SolidColor) {
      ID2D1Brush *brush = nullptr;
      ID2D1GradientStopCollection *stops = nullptr;
      if (layer.fillGradient == 0) {
        ID2D1SolidColorBrush *solid = nullptr;
        if (SUCCEEDED(context->CreateSolidColorBrush(toD2D(layer.color), &solid))) {
          brush = solid;
        }
      } else {
        const D2D1_GRADIENT_STOP gradientStops[2] = {
            {0.0f, toD2D(layer.color)},
            {1.0f, toD2D(layer.gradientTo)}
        };
        if (SUCCEEDED(context->CreateGradientStopCollection(gradientStops, 2, &stops)) && stops) {
          const float width = rect.right - rect.left;
          const float height = rect.bottom - rect.top;
          if (layer.fillGradient == 2) {
            ID2D1RadialGradientBrush *radial = nullptr;
            const float radius = std::max(width, height) * 0.5f;
            if (SUCCEEDED(context->CreateRadialGradientBrush(
                    D2D1::RadialGradientBrushProperties(
                        D2D1::Point2F((rect.left + rect.right) * 0.5f, (rect.top + rect.bottom) * 0.5f),
                        D2D1::Point2F(0.0f, 0.0f), radius, radius),
                    stops, &radial))) {
              brush = radial;
            }
          } else {
            ID2D1LinearGradientBrush *linear = nullptr;
            const float radians = layer.gradientAngle * 3.14159265358979323846f / 180.0f;
            const float half = std::max(width, height) * 0.5f;
            const float dx = std::cos(radians) * half;
            const float dy = std::sin(radians) * half;
            const D2D1_POINT_2F start =
                D2D1::Point2F((rect.left + rect.right) * 0.5f - dx, (rect.top + rect.bottom) * 0.5f - dy);
            const D2D1_POINT_2F end =
                D2D1::Point2F((rect.left + rect.right) * 0.5f + dx, (rect.top + rect.bottom) * 0.5f + dy);
            if (SUCCEEDED(context->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(start, end), stops, &linear))) {
              brush = linear;
            }
          }
        }
      }
      if (brush) {
        brush->SetOpacity(motion.opacity);
        if (layer.circle) {
          const float radiusX = (rect.right - rect.left) * 0.5f;
          const float radiusY = (rect.bottom - rect.top) * 0.5f;
          context->FillEllipse(D2D1::Ellipse(
              D2D1::Point2F((rect.left + rect.right) * 0.5f, (rect.top + rect.bottom) * 0.5f),
              radiusX, radiusY), brush);
        } else {
          const float radius = std::max(0.0f, layer.radius * scale);
          if (radius > 0.5f) {
          const float limited = std::min(radius, std::min((rect.right - rect.left) * 0.5f,
                                                         (rect.bottom - rect.top) * 0.5f));
          context->FillRoundedRectangle(D2D1::RoundedRect(rect, limited, limited), brush);
          } else {
            context->FillRectangle(rect, brush);
          }
        }
      }
      release(brush);
      release(stops);
    } else if (layer.kind == LayerKind::Text && !layer.text.empty()) {
      IDWriteTextFormat *format = nullptr;
      const float fontSize = layer.fontSize * scale;
      if (fontSize <= 0.0f) continue;
      if (layer.textBackgroundOpacity > 0.0f && layer.textBackground.a > 0.0f) {
        ID2D1SolidColorBrush *backgroundBrush = nullptr;
        if (SUCCEEDED(context->CreateSolidColorBrush(toD2D(layer.textBackground), &backgroundBrush)) &&
            backgroundBrush) {
          backgroundBrush->SetOpacity(std::max(0.0f, std::min(1.0f, layer.textBackgroundOpacity)) *
                                      motion.opacity);
          const float backgroundRadius = std::max(0.0f, layer.textRadius * scale);
          context->FillRoundedRectangle(D2D1::RoundedRect(rect, backgroundRadius, backgroundRadius),
                                        backgroundBrush);
          release(backgroundBrush);
        }
      }
      std::wstring resolvedFontFamily = layer.fontFamily;
      const auto fontAlias = gpu.fontAliases.find(layer.fontFamily);
      if (fontAlias != gpu.fontAliases.end()) resolvedFontFamily = fontAlias->second;
      HRESULT hr = gpu.dwriteFactory->CreateTextFormat(
          resolvedFontFamily.c_str(), gpu.customFontCollection,
          static_cast<DWRITE_FONT_WEIGHT>(layer.fontWeight),
          layer.italic ? DWRITE_FONT_STYLE_ITALIC : DWRITE_FONT_STYLE_NORMAL,
          DWRITE_FONT_STRETCH_NORMAL, fontSize, L"en-us", &format);
      if (FAILED(hr) || !format) continue;
      const DWRITE_TEXT_ALIGNMENT align =
          layer.textAlign == 1 ? DWRITE_TEXT_ALIGNMENT_CENTER
          : layer.textAlign == 2 ? DWRITE_TEXT_ALIGNMENT_TRAILING
                                 : DWRITE_TEXT_ALIGNMENT_LEADING;
      format->SetTextAlignment(align);
      format->SetParagraphAlignment(
          layer.verticalAlign == 0 ? DWRITE_PARAGRAPH_ALIGNMENT_NEAR
          : layer.verticalAlign == 2 ? DWRITE_PARAGRAPH_ALIGNMENT_FAR
                                     : DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
      format->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,
                             fontSize * std::max(0.5f, layer.lineHeight), fontSize * 0.8f);
      format->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
      const float padding = std::max(0.0f, layer.padding * scale);
      const D2D1_RECT_F textRect = D2D1::RectF(rect.left + padding, rect.top + padding,
                                              rect.right - padding, rect.bottom - padding);
      IDWriteTextLayout *layout = nullptr;
      hr = gpu.dwriteFactory->CreateTextLayout(
          layer.text.c_str(), static_cast<UINT32>(layer.text.size()), format,
          std::max(0.0f, textRect.right - textRect.left),
          std::max(0.0f, textRect.bottom - textRect.top), &layout);
      if (FAILED(hr) || !layout) {
        release(format);
        continue;
      }
      ID2D1SolidColorBrush *brush = nullptr;
      if (SUCCEEDED(context->CreateSolidColorBrush(toD2D(layer.color), &brush)) && brush) {
        brush->SetOpacity(motion.opacity);
        if (layer.shadow) {
          ID2D1SolidColorBrush *shadow = nullptr;
          if (SUCCEEDED(context->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.65f), &shadow)) &&
              shadow) {
            const float offset = 4.0f * scale;
            const D2D1_RECT_F shadowRect =
                D2D1::RectF(textRect.left, textRect.top + offset, textRect.right,
                            textRect.bottom + offset);
            shadow->SetOpacity(0.55f * motion.opacity);
            context->DrawTextLayout(D2D1::Point2F(shadowRect.left, shadowRect.top), layout, shadow,
                                    D2D1_DRAW_TEXT_OPTIONS_CLIP);
            release(shadow);
          }
        }
        context->DrawTextLayout(D2D1::Point2F(textRect.left, textRect.top), layout, brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP);
        release(brush);
      }
      release(layout);
      release(format);
    } else if ((layer.kind == LayerKind::Media && !layer.imagePath.empty()) ||
               layer.kind == LayerKind::Camera) {
      ID2D1Bitmap *bitmap = mediaBitmap(gpu, layer, timeMs);
      if (bitmap) drawFittedBitmap(context, gpu.d2dFactory, bitmap, rect, layer.fit, motion.opacity,
                                   layer.cropLeft, layer.cropTop, layer.cropRight, layer.cropBottom,
                                   layer.clipRadius * scale);
    } else if (layer.kind == LayerKind::Capture && !layer.imagePath.empty()) {
      ID2D1Bitmap *bitmap = captureBitmap(gpu, layer, timeMs);
      if (bitmap) drawFittedBitmap(context, gpu.d2dFactory, bitmap, rect, layer.fit, motion.opacity,
                                   layer.cropLeft, layer.cropTop, layer.cropRight, layer.cropBottom,
                                   layer.clipRadius * scale);
    } else if (layer.kind == LayerKind::Ndi && !layer.imagePath.empty()) {
      ID2D1Bitmap *bitmap = ndiBitmap(gpu, layer, timeMs);
      if (bitmap) drawFittedBitmap(context, gpu.d2dFactory, bitmap, rect, layer.fit, motion.opacity,
                                   layer.cropLeft, layer.cropTop, layer.cropRight, layer.cropBottom,
                                   layer.clipRadius * scale);
    } else if (layer.kind == LayerKind::Image && !layer.imagePath.empty()) {
      ID2D1Bitmap1 *bitmap = layer.blur > 0.0f
          ? blurredImageBitmap(gpu, layer.imagePath, layer.blur * scale)
          : imageBitmap(gpu, layer.imagePath);
      if (!bitmap) continue;
      drawFittedBitmap(context, gpu.d2dFactory, bitmap, rect, layer.fit, motion.opacity,
                       layer.cropLeft, layer.cropTop, layer.cropRight, layer.cropBottom,
                                   layer.clipRadius * scale);
    }
    // LayerKind::Texture resolves through the GPU source-texture registry in
    // the next phase (camera, media, image, browser and NDI decoders).
  }
  context->SetTransform(D2D1::Matrix3x2F::Identity());
  context->EndDraw();
  context->SetTarget(nullptr);
  gpu.context->Flush();
}

void renderProjector(Gpu &gpu, Target &program, Target &destination) {
  gpu.context->OMSetRenderTargets(1, &destination.rtv, nullptr);
  clearTarget(gpu.context, destination.rtv, {0.0f, 0.0f, 0.0f, 1.0f});
  const float srcAspect = static_cast<float>(program.width) / static_cast<float>(program.height);
  const float dstAspect = static_cast<float>(destination.width) / static_cast<float>(destination.height);
  RectF fit{0.0f, 0.0f, 1.0f, 1.0f};
  if (dstAspect > srcAspect) {
    fit.w = srcAspect / dstAspect;
    fit.x = (1.0f - fit.w) * 0.5f;
  } else {
    fit.h = dstAspect / srcAspect;
    fit.y = (1.0f - fit.h) * 0.5f;
  }
  drawTexture(gpu, destination, fit, program.srv);
  ID3D11RenderTargetView *nullRtv = nullptr;
  gpu.context->OMSetRenderTargets(1, &nullRtv, nullptr);
}

bool readPixel(Gpu &gpu, ID3D11Texture2D *texture, UINT x, UINT y, uint8_t out[4]) {
  D3D11_TEXTURE2D_DESC desc{};
  texture->GetDesc(&desc);
  desc.Usage = D3D11_USAGE_STAGING;
  desc.BindFlags = 0;
  desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
  desc.MiscFlags = 0;
  ID3D11Texture2D *staging = nullptr;
  if (FAILED(gpu.device->CreateTexture2D(&desc, nullptr, &staging))) return false;
  gpu.context->CopyResource(staging, texture);
  D3D11_MAPPED_SUBRESOURCE mapped{};
  bool ok = false;
  if (SUCCEEDED(gpu.context->Map(staging, 0, D3D11_MAP_READ, 0, &mapped))) {
    std::memcpy(out, static_cast<uint8_t *>(mapped.pData) + y * mapped.RowPitch + x * 4, 4);
    gpu.context->Unmap(staging, 0);
    ok = true;
  }
  release(staging);
  return ok;
}

bool samePixel(const uint8_t a[4], const uint8_t b[4], int tolerance = 2) {
  for (int i = 0; i < 4; ++i) {
    if (std::abs(static_cast<int>(a[i]) - static_cast<int>(b[i])) > tolerance) return false;
  }
  return true;
}

int countBrightPixels(Gpu &gpu, ID3D11Texture2D *texture, UINT x0, UINT y0, UINT x1, UINT y1) {
  D3D11_TEXTURE2D_DESC desc{};
  texture->GetDesc(&desc);
  desc.Usage = D3D11_USAGE_STAGING;
  desc.BindFlags = 0;
  desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
  desc.MiscFlags = 0;
  ID3D11Texture2D *staging = nullptr;
  if (FAILED(gpu.device->CreateTexture2D(&desc, nullptr, &staging))) return 0;
  gpu.context->CopyResource(staging, texture);
  int count = 0;
  D3D11_MAPPED_SUBRESOURCE mapped{};
  if (SUCCEEDED(gpu.context->Map(staging, 0, D3D11_MAP_READ, 0, &mapped))) {
    for (UINT y = y0; y < y1; ++y) {
      const uint8_t *row = static_cast<uint8_t *>(mapped.pData) + y * mapped.RowPitch;
      for (UINT x = x0; x < x1; ++x) {
        const uint8_t *pixel = row + x * 4;
        if (pixel[0] > 150 && pixel[1] > 150 && pixel[2] > 150) ++count;
      }
    }
    gpu.context->Unmap(staging, 0);
  }
  release(staging);
  return count;
}

Scene selftestScene() {
  Scene scene;
  scene.id = "native-selftest";
  scene.width = 320;
  scene.height = 180;
  scene.background = {0.05f, 0.10f, 0.16f, 1.0f};
  Layer card;
  card.kind = LayerKind::SolidColor;
  card.rect = {0.25f, 0.25f, 0.5f, 0.5f};
  card.color = {0.80f, 0.30f, 0.10f, 1.0f};
  scene.layers.push_back(card);
  Layer title;
  title.kind = LayerKind::Text;
  title.rect = {0.25f, 0.34f, 0.50f, 0.28f};
  title.color = {0.98f, 0.98f, 0.98f, 1.0f};
  title.text = L"LIVE";
  title.fontFamily = L"Segoe UI";
  title.fontSize = 42.0f;
  title.fontWeight = 700;
  title.textAlign = 1;
  scene.layers.push_back(title);
  return scene;
}

int runSelftest() {
  Gpu gpu;
  if (!createGpu(gpu)) {
    destroyGpu(gpu);
    std::printf("{\"ok\":false,\"error\":\"d3d11-device-unavailable\"}\n");
    return 1;
  }
  bool ok = false;
  uint8_t programCenter[4]{};
  uint8_t firstCenter[4]{};
  uint8_t secondCenter[4]{};
  uint8_t programCorner[4]{};
  uint8_t firstCorner[4]{};
  uint8_t secondCorner[4]{};
  int textPixels = 0;
  {
    Target program;
    Target first;
    Target second;
    if (createTarget(gpu, 320, 180, program, true) && createTarget(gpu, 320, 180, first) &&
        createTarget(gpu, 320, 180, second)) {
      const Scene scene = selftestScene();
      renderScene(gpu, program, scene);  // render the scene once
      renderProjector(gpu, program, first);
      renderProjector(gpu, program, second);
      gpu.context->Flush();
      ok = readPixel(gpu, program.texture, 160, 90, programCenter) &&
           readPixel(gpu, first.texture, 160, 90, firstCenter) &&
           readPixel(gpu, second.texture, 160, 90, secondCenter) &&
           readPixel(gpu, program.texture, 8, 8, programCorner) &&
           readPixel(gpu, first.texture, 8, 8, firstCorner) &&
           readPixel(gpu, second.texture, 8, 8, secondCorner) &&
           samePixel(programCenter, firstCenter) && samePixel(programCenter, secondCenter) &&
           samePixel(firstCenter, secondCenter) && samePixel(programCorner, firstCorner) &&
           samePixel(programCorner, secondCorner) && !samePixel(programCenter, programCorner);
      textPixels = countBrightPixels(gpu, program.texture, 96, 66, 224, 114);
      ok = ok && textPixels > 20;
    }
    destroyTarget(second);
    destroyTarget(first);
    destroyTarget(program);
  }
  std::printf(
      "{\"ok\":%s,\"backend\":\"Direct3D 11\",\"hardware\":%s,\"program\":\"320x180\","
      "\"projectors\":2,\"renderedProgramOnce\":true,\"projectedPixelsMatch\":%s,"
      "\"center\":[%u,%u,%u,%u],\"projectedCenter\":[%u,%u,%u,%u,%u,%u,%u,%u],"
      "\"corner\":[%u,%u,%u,%u],\"projectedCorner\":[%u,%u,%u,%u,%u,%u,%u,%u],"
      "\"textPixels\":%d}\n",
      ok ? "true" : "false", gpu.hardware ? "true" : "false", ok ? "true" : "false",
      programCenter[0], programCenter[1], programCenter[2], programCenter[3],
      firstCenter[0], firstCenter[1], firstCenter[2], firstCenter[3],
      secondCenter[0], secondCenter[1], secondCenter[2], secondCenter[3],
      programCorner[0], programCorner[1], programCorner[2], programCorner[3],
      firstCorner[0], firstCorner[1], firstCorner[2], firstCorner[3],
      secondCorner[0], secondCorner[1], secondCorner[2], secondCorner[3], textPixels);
  destroyGpu(gpu);
  return ok ? 0 : 1;
}

std::vector<RECT> monitorRects() {
  std::vector<RECT> monitors;
  EnumDisplayMonitors(
      nullptr, nullptr,
      [](HMONITOR monitor, HDC, LPRECT, LPARAM param) -> BOOL {
        auto *list = reinterpret_cast<std::vector<RECT> *>(param);
        MONITORINFO info{};
        info.cbSize = sizeof(info);
        if (GetMonitorInfoW(monitor, &info)) list->push_back(info.rcMonitor);
        return TRUE;
      },
      reinterpret_cast<LPARAM>(&monitors));
  return monitors;
}

LRESULT CALLBACK projectorProc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
  switch (message) {
    case WM_CLOSE:
      DestroyWindow(hwnd);
      return 0;
    case WM_DESTROY:
      if (gQuitOnDestroy) PostQuitMessage(0);
      return 0;
    case WM_KEYDOWN:
      if (wparam == VK_ESCAPE) PostQuitMessage(0);
      return 0;
    default:
      return DefWindowProcW(hwnd, message, wparam, lparam);
  }
}

bool registerProjectorClass(HINSTANCE instance) {
  WNDCLASSEXW wc{};
  wc.cbSize = sizeof(wc);
  wc.style = CS_HREDRAW | CS_VREDRAW;
  wc.lpfnWndProc = projectorProc;
  wc.hInstance = instance;
  wc.hCursor = LoadCursor(nullptr, IDC_ARROW);
  wc.hbrBackground = static_cast<HBRUSH>(GetStockObject(BLACK_BRUSH));
  wc.lpszClassName = kWindowClass;
  return RegisterClassExW(&wc) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
}

bool createSwapChain(Gpu &gpu, ProjectorWindow &projector) {
  RECT rect{};
  GetClientRect(projector.hwnd, &rect);
  projector.width = static_cast<UINT>(rect.right - rect.left);
  projector.height = static_cast<UINT>(rect.bottom - rect.top);
  if (projector.width == 0 || projector.height == 0) return false;
  IDXGIFactory2 *factory = nullptr;
  if (FAILED(CreateDXGIFactory1(__uuidof(IDXGIFactory2), reinterpret_cast<void **>(&factory)))) return false;
  DXGI_SWAP_CHAIN_DESC1 desc{};
  desc.Width = projector.width;
  desc.Height = projector.height;
  desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
  desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
  desc.BufferCount = 2;
  desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
  desc.SampleDesc.Count = 1;
  HRESULT hr = factory->CreateSwapChainForHwnd(gpu.device, projector.hwnd, &desc, nullptr, nullptr,
                                               &projector.swapChain);
  if (SUCCEEDED(hr)) factory->MakeWindowAssociation(projector.hwnd, DXGI_MWA_NO_ALT_ENTER);
  release(factory);
  if (FAILED(hr) || !projector.swapChain) return false;
  ID3D11Texture2D *backBuffer = nullptr;
  if (FAILED(projector.swapChain->GetBuffer(0, __uuidof(ID3D11Texture2D), reinterpret_cast<void **>(&backBuffer)))) {
    return false;
  }
  hr = gpu.device->CreateRenderTargetView(backBuffer, nullptr, &projector.rtv);
  release(backBuffer);
  return SUCCEEDED(hr) && projector.rtv;
}

ProjectorWindow createProjectorBounds(HINSTANCE instance, size_t index, RECT bounds, bool borderless) {
  ProjectorWindow projector;
  DWORD style = borderless ? (WS_POPUP | WS_VISIBLE) : (WS_OVERLAPPEDWINDOW | WS_VISIBLE);
  if (!borderless) AdjustWindowRectEx(&bounds, style, FALSE, 0);
  std::wstring title = L"Live Psalms — Native Program Projector " + std::to_wstring(index);
  projector.hwnd = CreateWindowExW(0, kWindowClass, title.c_str(), style, bounds.left, bounds.top,
                                   bounds.right - bounds.left, bounds.bottom - bounds.top, nullptr, nullptr,
                                   instance, nullptr);
  if (projector.hwnd) {
    ShowWindow(projector.hwnd, borderless ? SW_SHOW : SW_SHOWNORMAL);
    UpdateWindow(projector.hwnd);
  }
  return projector;
}

ProjectorWindow createProjector(HINSTANCE instance, size_t index, const std::vector<RECT> &monitors, bool fullscreen) {
  RECT bounds = fullscreen && index < monitors.size() ? monitors[index] : RECT{80, 80, 1040, 620};
  return createProjectorBounds(instance, index, bounds, fullscreen);
}

Scene demoScene(uint64_t tick) {
  Scene scene;
  scene.id = "native-demo";
  scene.width = 1280;
  scene.height = 720;
  const float phase = static_cast<float>((tick / 600) % 360) / 60.0f;
  scene.background = {0.025f + 0.02f * std::sin(phase), 0.045f, 0.075f + 0.04f * std::cos(phase), 1.0f};
  Layer header;
  header.kind = LayerKind::SolidColor;
  header.rect = {0.04f, 0.06f, 0.92f, 0.10f};
  header.color = {0.10f, 0.16f, 0.24f, 1.0f};
  scene.layers.push_back(header);
  Layer title;
  title.kind = LayerKind::Text;
  title.rect = {0.06f, 0.065f, 0.88f, 0.09f};
  title.color = {0.92f, 0.96f, 1.0f, 1.0f};
  title.text = L"LIVE PSALMS — NATIVE PROGRAM TEXTURE";
  title.fontFamily = L"Segoe UI";
  title.fontSize = 38.0f;
  title.fontWeight = 600;
  title.textAlign = 0;
  scene.layers.push_back(title);
  Layer moving;
  moving.kind = LayerKind::SolidColor;
  const float x = 0.08f + 0.60f * (0.5f + 0.5f * std::sin(phase));
  moving.rect = {x, 0.32f, 0.24f, 0.32f};
  moving.color = {0.15f, 0.62f, 0.86f, 1.0f};
  scene.layers.push_back(moving);
  return scene;
}

int runPresentation(const std::vector<int> &monitorIndices, bool windowed, unsigned frameLimit) {
  gQuitOnDestroy = true;
  HINSTANCE instance = GetModuleHandleW(nullptr);
  if (!registerProjectorClass(instance)) return 1;
  Gpu gpu;
  if (!createGpu(gpu)) {
    destroyGpu(gpu);
    return 1;
  }
  Target program;
  if (!createTarget(gpu, 1280, 720, program, true)) {
    destroyGpu(gpu);
    return 1;
  }
  const std::vector<RECT> monitors = monitorRects();
  std::vector<ProjectorWindow> projectors;
  for (int index : monitorIndices) {
    projectors.push_back(createProjector(instance, static_cast<size_t>(index), monitors, true));
  }
  if (windowed || monitorIndices.empty()) {
    projectors.push_back(createProjector(instance, 0, monitors, false));
  }
  bool ok = true;
  for (ProjectorWindow &projector : projectors) {
    if (!projector.hwnd || !createSwapChain(gpu, projector)) {
      ok = false;
      break;
    }
  }
  if (!ok) {
    for (ProjectorWindow &projector : projectors) {
      release(projector.rtv);
      release(projector.swapChain);
      if (projector.hwnd) DestroyWindow(projector.hwnd);
    }
    destroyTarget(program);
    destroyGpu(gpu);
    return 1;
  }

  std::printf(
      "{\"ok\":true,\"backend\":\"Direct3D 11\",\"hardware\":%s,\"projectors\":%zu,"
      "\"program\":\"1280x720\",\"mode\":\"native-shared-texture\"}\n",
      gpu.hardware ? "true" : "false", projectors.size());
  std::fflush(stdout);

  unsigned frames = 0;
  bool running = true;
  while (running) {
    MSG message{};
    while (PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE)) {
      if (message.message == WM_QUIT) {
        running = false;
        break;
      }
      TranslateMessage(&message);
      DispatchMessageW(&message);
    }
    if (!running) break;

    const Scene scene = demoScene(GetTickCount64());
    renderScene(gpu, program, scene);  // ONE program render per frame
    for (ProjectorWindow &projector : projectors) {
      Target backbuffer;
      backbuffer.texture = nullptr;
      backbuffer.rtv = projector.rtv;
      backbuffer.width = projector.width;
      backbuffer.height = projector.height;
      renderProjector(gpu, program, backbuffer);  // every projector samples the same texture
      projector.swapChain->Present(1, 0);
    }
    ++frames;
    if (frameLimit > 0 && frames >= frameLimit) running = false;
  }

  for (ProjectorWindow &projector : projectors) {
    release(projector.rtv);
    release(projector.swapChain);
    if (projector.hwnd) DestroyWindow(projector.hwnd);
  }
  destroyTarget(program);
  destroyGpu(gpu);
  return 0;
}

std::string decodeBase64(const std::string &input) {
  static const int table[256] = {
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, 62, -1, -1, -1, 63,
      52, 53, 54, 55, 56, 57, 58, 59, 60, 61, -1, -1, -1, -1, -1, -1,
      -1,  0,  1,  2,  3,  4,  5,  6,  7,  8,  9, 10, 11, 12, 13, 14,
      15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, -1, -1, -1, -1, -1,
      -1, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40,
      41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, -1, -1, -1, -1, -1,
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
      -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1};
  std::string output;
  int value = 0;
  int bits = -8;
  for (unsigned char character : input) {
    if (character == '=') break;
    const int digit = table[character];
    if (digit < 0) continue;
    value = (value << 6) | digit;
    bits += 6;
    if (bits >= 0) {
      output.push_back(static_cast<char>((value >> bits) & 0xff));
      bits -= 8;
    }
  }
  return output;
}

std::wstring utf8ToWide(const std::string &text) {
  if (text.empty()) return {};
  const int length = MultiByteToWideChar(CP_UTF8, 0, text.data(), static_cast<int>(text.size()), nullptr, 0);
  if (length <= 0) return {};
  std::wstring output(static_cast<size_t>(length), L'\0');
  MultiByteToWideChar(CP_UTF8, 0, text.data(), static_cast<int>(text.size()), output.data(), length);
  return output;
}

float numeric(const std::string &token, float fallback = 0.0f) {
  char *end = nullptr;
  const float value = std::strtof(token.c_str(), &end);
  return end != token.c_str() ? value : fallback;
}

Color colorFromTokens(const std::vector<std::string> &tokens, size_t offset) {
  auto channel = [&](size_t index) {
    if (index >= tokens.size()) return 255.0f;
    return std::max(0.0f, std::min(255.0f, numeric(tokens[index], 255.0f))) / 255.0f;
  };
  return {channel(offset), channel(offset + 1), channel(offset + 2), channel(offset + 3)};
}

std::vector<std::string> splitTokens(const std::string &line) {
  std::vector<std::string> tokens;
  std::istringstream input(line);
  std::string token;
  while (input >> token) tokens.push_back(token);
  return tokens;
}

/**
 * Line-oriented control protocol for the Electron host.
 *
 * Numeric rectangles are normalised (0..1), colours are 0..255 and text/font
 * fields are base64-encoded UTF-8 so scene text can contain any characters.
 * Every state change is acknowledged as a JSON line on stdout.
 */
int runControl(const std::string &sizeArgument) {
  gQuitOnDestroy = false;
  unsigned programWidth = 1280;
  unsigned programHeight = 720;
  if (!sizeArgument.empty()) {
    const size_t separator = sizeArgument.find('x');
    if (separator != std::string::npos) {
      programWidth = static_cast<unsigned>(std::strtoul(sizeArgument.substr(0, separator).c_str(), nullptr, 10));
      programHeight = static_cast<unsigned>(std::strtoul(sizeArgument.substr(separator + 1).c_str(), nullptr, 10));
    }
  }
  if (programWidth < 1 || programWidth > 7680 || programHeight < 1 || programHeight > 4320) {
    programWidth = 1280;
    programHeight = 720;
  }
  HINSTANCE instance = GetModuleHandleW(nullptr);
  if (!registerProjectorClass(instance)) return 1;
  Gpu gpu;
  if (!createGpu(gpu)) {
    destroyGpu(gpu);
    return 1;
  }
  Target program;
  if (!createTarget(gpu, programWidth, programHeight, program, true)) {
    destroyGpu(gpu);
    return 1;
  }

  Scene pendingScene;
  pendingScene.width = 1920;
  pendingScene.height = 1080;
  Scene activeScene = pendingScene;
  uint64_t sceneStartedAt = GetTickCount64();
  uint64_t lastRenderAt = 0;
  bool sceneReady = false;
  bool dirty = true;
  bool running = true;
  unsigned framesPresented = 0;
  std::vector<ProjectorWindow> projectors;
  const std::vector<RECT> monitors = monitorRects();
  uint16_t framePort = 0;
  SOCKET frameListener = openProgramFrameServer(framePort);
  std::vector<FrameClient> frameClients;
  ID3D11Texture2D *frameStaging = nullptr;
  UINT frameStagingWidth = 0;
  UINT frameStagingHeight = 0;
  uint64_t lastFrameServedAt = 0;
  Target transitionSnapshot;
  uint64_t transitionStartedAt = 0;
  float transitionDurationMs = 0.0f;
  bool transitionActive = false;

  std::printf(
      "{\"event\":\"ready\",\"renderer\":\"0.30.0\",\"backend\":\"Direct3D 11\","
      "\"hardware\":%s,\"program\":\"%ux%u\",\"protocol\":1,\"framePort\":%u}\n",
      gpu.hardware ? "true" : "false", programWidth, programHeight, framePort);
  std::fflush(stdout);

  std::mutex queueMutex;
  std::deque<std::string> queue;
  std::thread reader([&]() {
    std::string line;
    while (std::getline(std::cin, line)) {
      std::lock_guard<std::mutex> lock(queueMutex);
      queue.push_back(line);
    }
  });
  if (reader.joinable()) reader.detach();

  auto destroyProjector = [&](ProjectorWindow &projector) {
    release(projector.rtv);
    release(projector.swapChain);
    if (projector.hwnd) {
      DestroyWindow(projector.hwnd);
      projector.hwnd = nullptr;
    }
  };
  auto processLine = [&](const std::string &line) {
    const std::vector<std::string> tokens = splitTokens(line);
    if (tokens.empty()) return;
    const std::string &command = tokens[0];
    if (command == "scene-begin") {
      pendingScene = Scene{};
      if (tokens.size() >= 2) pendingScene.width = std::max(1, static_cast<int>(numeric(tokens[1], 1920)));
      if (tokens.size() >= 3) pendingScene.height = std::max(1, static_cast<int>(numeric(tokens[2], 1080)));
    } else if (command == "background") {
      pendingScene.background = colorFromTokens(tokens, 1);
      pendingScene.gradientBackground = false;
    } else if (command == "background-gradient" && tokens.size() >= 10) {
      pendingScene.background = colorFromTokens(tokens, 1);
      pendingScene.backgroundTo = colorFromTokens(tokens, 5);
      pendingScene.backgroundAngle = numeric(tokens[9], 135.0f);
      pendingScene.gradientBackground = true;
    } else if (command == "background-image" && tokens.size() >= 2) {
      pendingScene.backgroundImage = utf8ToWide(decodeBase64(tokens[1]));
    } else if (command == "register-font" && tokens.size() >= 3) {
      FontFile font;
      font.alias = utf8ToWide(decodeBase64(tokens[1]));
      font.path = utf8ToWide(decodeBase64(tokens[2]));
      if (!font.alias.empty() && !font.path.empty()) pendingScene.fonts.push_back(font);
    } else if (command == "layer-solid" && tokens.size() >= 9) {
      Layer layer;
      layer.kind = LayerKind::SolidColor;
      layer.rect = {numeric(tokens[1]), numeric(tokens[2]), numeric(tokens[3]), numeric(tokens[4])};
      layer.color = colorFromTokens(tokens, 5);
      if (tokens.size() >= 10) layer.radius = std::max(0.0f, numeric(tokens[9], 0.0f));
      if (tokens.size() >= 11) layer.circle = numeric(tokens[10], 0.0f) != 0.0f;
      pendingScene.layers.push_back(layer);
    } else if (command == "layer-gradient" && tokens.size() >= 16) {
      Layer layer;
      layer.kind = LayerKind::SolidColor;
      layer.rect = {numeric(tokens[1]), numeric(tokens[2]), numeric(tokens[3]), numeric(tokens[4])};
      layer.color = colorFromTokens(tokens, 5);
      layer.gradientTo = colorFromTokens(tokens, 9);
      layer.gradientAngle = numeric(tokens[13], 90.0f);
      layer.radius = std::max(0.0f, numeric(tokens[14], 0.0f));
      layer.fillGradient = numeric(tokens[15], 1.0f) >= 1.5f ? 2 : 1;
      if (tokens.size() >= 17) layer.circle = numeric(tokens[16], 0.0f) != 0.0f;
      pendingScene.layers.push_back(layer);
    } else if (command == "layer-animation" && tokens.size() >= 7) {
      const int index = static_cast<int>(numeric(tokens[1], -1.0f));
      if (index >= 0 && static_cast<size_t>(index) < pendingScene.layers.size()) {
        Layer &layer = pendingScene.layers[static_cast<size_t>(index)];
        layer.animationPreset = std::max(0, std::min(10, static_cast<int>(numeric(tokens[2], 0.0f))));
        layer.animationDurationMs = std::max(1.0f, numeric(tokens[3], 400.0f));
        layer.animationDelayMs = std::max(0.0f, numeric(tokens[4], 0.0f));
        layer.animationLoop = numeric(tokens[5], 0.0f) != 0.0f;
        layer.animationEasing = std::max(0, std::min(2, static_cast<int>(numeric(tokens[6], 1.0f))));
      }
    } else if (command == "layer-crop" && tokens.size() >= 6) {
      const int index = static_cast<int>(numeric(tokens[1], -1.0f));
      if (index >= 0 && static_cast<size_t>(index) < pendingScene.layers.size()) {
        Layer &layer = pendingScene.layers[static_cast<size_t>(index)];
        layer.cropLeft = std::max(0.0f, std::min(0.9f, numeric(tokens[2], 0.0f)));
        layer.cropTop = std::max(0.0f, std::min(0.9f, numeric(tokens[3], 0.0f)));
        layer.cropRight = std::max(0.0f, std::min(0.9f - layer.cropLeft, numeric(tokens[4], 0.0f)));
        layer.cropBottom = std::max(0.0f, std::min(0.9f - layer.cropTop, numeric(tokens[5], 0.0f)));
      }
    } else if (command == "layer-clip" && tokens.size() >= 3) {
      const int index = static_cast<int>(numeric(tokens[1], -1.0f));
      if (index >= 0 && static_cast<size_t>(index) < pendingScene.layers.size()) {
        pendingScene.layers[static_cast<size_t>(index)].clipRadius =
            std::max(0.0f, numeric(tokens[2], 0.0f));
      }
    } else if (command == "layer-blur" && tokens.size() >= 3) {
      const int index = static_cast<int>(numeric(tokens[1], -1.0f));
      if (index >= 0 && static_cast<size_t>(index) < pendingScene.layers.size()) {
        pendingScene.layers[static_cast<size_t>(index)].blur =
            std::max(0.0f, std::min(80.0f, numeric(tokens[2], 0.0f)));
      }
    } else if (command == "layer-mirror" && tokens.size() >= 3) {
      const int index = static_cast<int>(numeric(tokens[1], -1.0f));
      if (index >= 0 && static_cast<size_t>(index) < pendingScene.layers.size()) {
        pendingScene.layers[static_cast<size_t>(index)].mirror =
            numeric(tokens[2], 0.0f) != 0.0f;
      }
    } else if (command == "layer-flip-vertical" && tokens.size() >= 3) {
      const int index = static_cast<int>(numeric(tokens[1], -1.0f));
      if (index >= 0 && static_cast<size_t>(index) < pendingScene.layers.size()) {
        pendingScene.layers[static_cast<size_t>(index)].flipVertical =
            numeric(tokens[2], 0.0f) != 0.0f;
      }
    } else if (command == "layer-text-style" && tokens.size() >= 3) {
      const int index = static_cast<int>(numeric(tokens[1], -1.0f));
      if (index >= 0 && static_cast<size_t>(index) < pendingScene.layers.size()) {
        Layer &layer = pendingScene.layers[static_cast<size_t>(index)];
        layer.italic = numeric(tokens[2], 0.0f) != 0.0f;
      }
    } else if (command == "layer-text" && tokens.size() >= 15) {
      Layer layer;
      layer.kind = LayerKind::Text;
      layer.rect = {numeric(tokens[1]), numeric(tokens[2]), numeric(tokens[3]), numeric(tokens[4])};
      layer.fontSize = numeric(tokens[5], 48.0f);
      layer.fontWeight = std::max(100, std::min(900, static_cast<int>(numeric(tokens[6], 600.0f))));
      layer.textAlign = std::max(0, std::min(2, static_cast<int>(numeric(tokens[7], 0.0f))));
      layer.shadow = numeric(tokens[8], 0.0f) != 0.0f;
      layer.color = colorFromTokens(tokens, 9);
      if (tokens.size() >= 16) layer.padding = std::max(0.0f, numeric(tokens[15], 0.0f));
      if (tokens.size() >= 17) layer.lineHeight = std::max(0.5f, numeric(tokens[16], 1.25f));
      if (tokens.size() >= 18) {
        layer.verticalAlign = std::max(0, std::min(2, static_cast<int>(numeric(tokens[17], 1.0f))));
      }
      if (tokens.size() >= 23) {
        layer.textBackgroundOpacity = std::max(0.0f, numeric(tokens[18], 0.0f));
        layer.textBackground = colorFromTokens(tokens, 19);
      }
      if (tokens.size() >= 24) {
        layer.textRadius = std::max(0.0f, numeric(tokens[23], 0.0f));
      }
      layer.fontFamily = utf8ToWide(decodeBase64(tokens[13]));
      if (layer.fontFamily.empty()) layer.fontFamily = L"Segoe UI";
      layer.text = utf8ToWide(decodeBase64(tokens[14]));
      pendingScene.layers.push_back(layer);
    } else if (command == "layer-image" && tokens.size() >= 7) {
      Layer layer;
      layer.kind = LayerKind::Image;
      layer.rect = {numeric(tokens[1]), numeric(tokens[2]), numeric(tokens[3]), numeric(tokens[4])};
      layer.fit = numeric(tokens[5], 0.0f) != 0.0f ? 1 : 0;
      layer.imagePath = utf8ToWide(decodeBase64(tokens[6]));
      pendingScene.layers.push_back(layer);
    } else if (command == "layer-media" && tokens.size() >= 8) {
      Layer layer;
      layer.kind = LayerKind::Media;
      layer.rect = {numeric(tokens[1]), numeric(tokens[2]), numeric(tokens[3]), numeric(tokens[4])};
      layer.fit = numeric(tokens[5], 0.0f) != 0.0f ? 1 : 0;
      layer.mediaLoop = numeric(tokens[6], 1.0f) != 0.0f;
      layer.imagePath = utf8ToWide(decodeBase64(tokens[7]));
      pendingScene.layers.push_back(layer);
    } else if (command == "layer-camera" && tokens.size() >= 8) {
      Layer layer;
      layer.kind = LayerKind::Camera;
      layer.rect = {numeric(tokens[1]), numeric(tokens[2]), numeric(tokens[3]), numeric(tokens[4])};
      layer.fit = numeric(tokens[5], 0.0f) != 0.0f ? 1 : 0;
      layer.mirror = numeric(tokens[6], 0.0f) != 0.0f;
      layer.deviceIndex = std::max(0, static_cast<int>(numeric(tokens[7], 0.0f)));
      pendingScene.layers.push_back(layer);
    } else if (command == "layer-capture" && tokens.size() >= 7) {
      Layer layer;
      layer.kind = LayerKind::Capture;
      layer.rect = {numeric(tokens[1]), numeric(tokens[2]), numeric(tokens[3]), numeric(tokens[4])};
      layer.fit = numeric(tokens[5], 0.0f) != 0.0f ? 1 : 0;
      layer.imagePath = utf8ToWide(decodeBase64(tokens[6]));
      pendingScene.layers.push_back(layer);
    } else if (command == "layer-ndi" && tokens.size() >= 7) {
      Layer layer;
      layer.kind = LayerKind::Ndi;
      layer.rect = {numeric(tokens[1]), numeric(tokens[2]), numeric(tokens[3]), numeric(tokens[4])};
      layer.fit = numeric(tokens[5], 0.0f) != 0.0f ? 1 : 0;
      layer.imagePath = utf8ToWide(decodeBase64(tokens[6]));
      pendingScene.layers.push_back(layer);
    } else if (command == "transition" && tokens.size() >= 3) {
      pendingScene.transitionType = std::max(0, std::min(3, static_cast<int>(numeric(tokens[1], 0.0f))));
      pendingScene.transitionDurationMs = std::max(0.0f, numeric(tokens[2], 0.0f));
    } else if (command == "scene-commit") {
      const uint64_t commitNow = GetTickCount64();
      const bool hasTransition = sceneReady && pendingScene.transitionType > 0 &&
                                 pendingScene.transitionDurationMs > 0.0f;
      if (hasTransition) {
        if (!transitionSnapshot.texture) {
          createTarget(gpu, programWidth, programHeight, transitionSnapshot);
        }
        if (transitionSnapshot.texture) {
          renderScene(gpu, transitionSnapshot, activeScene,
                      static_cast<float>(commitNow - sceneStartedAt));
          transitionStartedAt = commitNow;
          transitionDurationMs = pendingScene.transitionDurationMs;
          transitionActive = true;
        }
      } else {
        transitionActive = false;
      }
      activeScene = pendingScene;
      pruneSceneSources(gpu, activeScene);
      rebuildFontCollection(gpu, activeScene.fonts);
      sceneStartedAt = commitNow;
      sceneReady = true;
      dirty = true;
      std::printf("{\"event\":\"scene\",\"width\":%d,\"height\":%d,\"layers\":%zu}\n",
                  activeScene.width, activeScene.height, activeScene.layers.size());
      std::fflush(stdout);
    } else if (command == "projector-add" && tokens.size() >= 2) {
      const bool boundsMode = tokens[1] == "bounds" && tokens.size() >= 6;
      const bool fullscreen = !boundsMode && tokens[1] == "fullscreen";
      int monitorIndex = 0;
      if (fullscreen && tokens.size() >= 3) monitorIndex = static_cast<int>(numeric(tokens[2], 0.0f));
      ProjectorWindow projector;
      if (boundsMode) {
        RECT bounds{static_cast<LONG>(numeric(tokens[2], 0.0f)),
                    static_cast<LONG>(numeric(tokens[3], 0.0f)),
                    static_cast<LONG>(numeric(tokens[2], 0.0f) + numeric(tokens[4], 1280.0f)),
                    static_cast<LONG>(numeric(tokens[3], 0.0f) + numeric(tokens[5], 720.0f))};
        projector = createProjectorBounds(instance, projectors.size(), bounds, true);
      } else {
        projector = createProjector(instance, static_cast<size_t>(monitorIndex), monitors, fullscreen);
      }
      if (!projector.hwnd || !createSwapChain(gpu, projector)) {
        std::printf("{\"event\":\"error\",\"message\":\"projector-create-failed\"}\n");
      } else {
        projectors.push_back(projector);
        dirty = true;
        std::printf("{\"event\":\"projector\",\"index\":%zu,\"mode\":\"%s\",\"count\":%zu}\n",
                    projectors.size() - 1, boundsMode ? "bounds" : fullscreen ? "fullscreen" : "window",
                    projectors.size());
      }
      std::fflush(stdout);
    } else if (command == "projector-clear") {
      for (ProjectorWindow &projector : projectors) destroyProjector(projector);
      projectors.clear();
      std::printf("{\"event\":\"projector\",\"count\":0}\n");
      std::fflush(stdout);
    } else if (command == "projector-remove" && tokens.size() >= 2) {
      const int index = static_cast<int>(numeric(tokens[1], -1.0f));
      if (index >= 0 && static_cast<size_t>(index) < projectors.size()) {
        destroyProjector(projectors[static_cast<size_t>(index)]);
        projectors.erase(projectors.begin() + index);
        dirty = true;
        std::printf("{\"event\":\"projector\",\"count\":%zu,\"removed\":%d}\n", projectors.size(), index);
      } else {
        std::printf("{\"event\":\"error\",\"message\":\"invalid-projector-index\"}\n");
      }
      std::fflush(stdout);
    } else if (command == "present") {
      dirty = true;
    } else if (command == "quit") {
      running = false;
    } else if (!command.empty()) {
      std::printf("{\"event\":\"error\",\"message\":\"unknown-command\",\"command\":\"%s\"}\n",
                  command.c_str());
      std::fflush(stdout);
    }
  };

  while (running) {
    bool hadWork = false;
    for (;;) {
      std::string line;
      {
        std::lock_guard<std::mutex> lock(queueMutex);
        if (queue.empty()) break;
        line = queue.front();
        queue.pop_front();
      }
      hadWork = true;
      processLine(line);
      if (!running) break;
    }
    MSG message{};
    while (PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE)) {
      if (message.message == WM_QUIT) {
        running = false;
        break;
      }
      TranslateMessage(&message);
      DispatchMessageW(&message);
    }
    if (!running) break;

    pollProgramFrameClients(frameListener, frameClients);
    const bool animated = sceneReady && sceneHasAnimation(activeScene);
    const bool frameStreaming = sceneReady && !frameClients.empty();
    const uint64_t nowTick = GetTickCount64();
    if (transitionActive && transitionDurationMs > 0.0f &&
        static_cast<float>(nowTick - transitionStartedAt) >= transitionDurationMs) {
      transitionActive = false;
    }
    const bool transitioning = transitionActive;
    if (!dirty && (animated || frameStreaming || transitioning) && nowTick - lastRenderAt < 15) {
      Sleep(4);
      continue;
    }
    if ((dirty && sceneReady) || animated || frameStreaming || transitioning) {
      renderScene(gpu, program, activeScene, static_cast<float>(nowTick - sceneStartedAt));
      if (transitioning && transitionSnapshot.texture) {
        const float progress = std::max(0.0f, std::min(1.0f, static_cast<float>(nowTick - transitionStartedAt) /
                                                                   transitionDurationMs));
        ID2D1DeviceContext *context = gpu.d2dContext;
        context->SetTarget(program.d2dTarget);
        context->BeginDraw();
        context->SetTransform(D2D1::Matrix3x2F::Identity());
        const D2D1_RECT_F fullRect = D2D1::RectF(0.0f, 0.0f, static_cast<float>(programWidth),
                                                  static_cast<float>(programHeight));
        if (activeScene.transitionType == 2) {  // previous scene slides out to the left
          context->SetTransform(D2D1::Matrix3x2F::Translation(-progress * programWidth, 0.0f));
          context->DrawBitmap(transitionSnapshot.d2dTarget, fullRect, 1.0f,
                              D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, nullptr);
        } else if (activeScene.transitionType == 3) {  // previous scene zooms/fades out
          const float centerX = programWidth * 0.5f;
          const float centerY = programHeight * 0.5f;
          const float zoom = 1.0f + 0.18f * progress;
          context->SetTransform(D2D1::Matrix3x2F::Translation(centerX, centerY) *
                                D2D1::Matrix3x2F::Scale(zoom, zoom) *
                                D2D1::Matrix3x2F::Translation(-centerX, -centerY));
          context->DrawBitmap(transitionSnapshot.d2dTarget, fullRect, 1.0f - progress,
                              D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, nullptr);
        } else {  // crossfade
          context->DrawBitmap(transitionSnapshot.d2dTarget, fullRect, 1.0f - progress,
                              D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, nullptr);
        }
        context->SetTransform(D2D1::Matrix3x2F::Identity());
        context->EndDraw();
      }
      bool presented = true;
      for (ProjectorWindow &projector : projectors) {
        Target backbuffer{};
        backbuffer.rtv = projector.rtv;
        backbuffer.width = projector.width;
        backbuffer.height = projector.height;
        renderProjector(gpu, program, backbuffer);
        if (FAILED(projector.swapChain->Present(1, 0))) presented = false;
      }
      ++framesPresented;
      if (dirty) {
        std::printf(
            "{\"event\":\"presented\",\"frame\":%u,\"projectors\":%zu,\"ok\":%s,"
            "\"program\":\"%ux%u\",\"animated\":%s,\"mediaFrames\":%llu,\"captureFrames\":%llu,"
            "\"ndiFrames\":%llu,\"registeredFonts\":%zu}\n",
            framesPresented, projectors.size(), presented ? "true" : "false", programWidth, programHeight,
            animated ? "true" : "false", gpu.mediaFramesDecoded, gpu.captureFramesCaptured,
            gpu.ndiFramesDecoded, gpu.fontAliases.size());
        std::fflush(stdout);
      }
      dirty = false;
      lastRenderAt = nowTick;
      if (frameStreaming && nowTick - lastFrameServedAt >= 31) {
        serveProgramFrame(gpu, program, frameClients, frameStaging, frameStagingWidth, frameStagingHeight);
        lastFrameServedAt = nowTick;
      }
    } else if (!hadWork) {
      Sleep(1);
    }
  }
  for (ProjectorWindow &projector : projectors) destroyProjector(projector);
  projectors.clear();
  for (FrameClient &client : frameClients) {
    if (client.socket != INVALID_SOCKET) closesocket(client.socket);
  }
  frameClients.clear();
  if (frameListener != INVALID_SOCKET) closesocket(frameListener);
  release(frameStaging);
  destroyTarget(transitionSnapshot);
  destroyTarget(program);
  destroyGpu(gpu);
  std::printf("{\"event\":\"stopped\"}\n");
  std::fflush(stdout);
  return 0;
}

int printStatus() {
  const std::vector<RECT> monitors = monitorRects();
  std::printf(
      "{\"ok\":true,\"name\":\"live_psalms_renderer\",\"version\":\"0.30.0\","
      "\"backend\":\"Direct3D 11\",\"capabilities\":[\"shared-program-texture\","
      "\"multi-projector\",\"offscreen-selftest\",\"solid-layers\",\"direct2d-text\","
      "\"gradient-background\",\"shape-gradients\",\"rounded-shapes\",\"text-padding\","
      "\"text-line-height\",\"text-vertical-align\","
      "\"animation-timeline\","
      "\"media-foundation-video\","
      "\"media-foundation-camera\","
      "\"gdi-screen-window-capture\","
      "\"ndi-raw-texture\","
      "\"program-frame-server\","
      "\"scene-transitions\","
      "\"per-projector-remove\","
      "\"element-crop\","
      "\"text-background\","
      "\"rounded-source-clip\","
      "\"ellipse-shapes\","
      "\"text-style-italic\","
      "\"source-lifetime-prune\","
      "\"image-scene-backgrounds\","
      "\"ndi-reconnect\","
      "\"camera-hotplug-retry\","
      "\"capture-window-retry\","
      "\"gradient-geometry-parity\","
      "\"text-shadow-parity\","
      "\"image-gaussian-blur\","
      "\"text-shadow-vertical\","
      "\"custom-font-files\","
      "\"vertical-flip\","
      "\"wic-image\",\"line-control-protocol\"],"
      "\"monitors\":[");
  for (size_t i = 0; i < monitors.size(); ++i) {
    if (i) std::printf(",");
    std::printf("{\"x\":%ld,\"y\":%ld,\"width\":%ld,\"height\":%ld}", monitors[i].left,
                monitors[i].top, monitors[i].right - monitors[i].left,
                monitors[i].bottom - monitors[i].top);
  }
  std::printf("]}\n");
  return 0;
}

}  // namespace

int main(int argc, char **argv) {
  SetProcessDPIAware();
  CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
  MFStartup(MF_VERSION, MFSTARTUP_LITE);
  WSADATA winsockData{};
  WSAStartup(MAKEWORD(2, 2), &winsockData);
  if (argc >= 2 && std::strcmp(argv[1], "--status") == 0) return printStatus();
  if (argc >= 2 && std::strcmp(argv[1], "--selftest") == 0) return runSelftest();
  if (argc >= 2 && std::strcmp(argv[1], "--control") == 0) {
    std::string size;
    for (int i = 2; i < argc; ++i) {
      if (std::strcmp(argv[i], "--size") == 0 && i + 1 < argc) size = argv[++i];
    }
    return runControl(size);
  }
  if (argc >= 2 && std::strcmp(argv[1], "--present") == 0) {
    std::vector<int> monitors;
    bool windowed = false;
    unsigned frameLimit = 0;
    for (int i = 2; i < argc; ++i) {
      if (std::strcmp(argv[i], "--windowed") == 0) {
        windowed = true;
      } else if (std::strcmp(argv[i], "--monitor") == 0 && i + 1 < argc) {
        monitors.push_back(std::atoi(argv[++i]));
      } else if (std::strcmp(argv[i], "--frames") == 0 && i + 1 < argc) {
        frameLimit = static_cast<unsigned>(std::atoi(argv[++i]));
      }
    }
    return runPresentation(monitors, windowed, frameLimit);
  }
  std::printf(
      "{\"ok\":false,\"error\":\"usage\",\"commands\":[\"--status\",\"--selftest\","
      "\"--control [--size WxH]\",\"--present [--monitor N|--windowed] [--frames N]\"]}\n");
  return 2;
}
