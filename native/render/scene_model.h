#pragma once

#include <string>
#include <vector>

// Native scene graph primitives for the OBS-style broadcast renderer.
// Source decoders (media, camera, browser, NDI) publish GPU textures; the
// program renderer composites those textures into one shared program texture.
namespace lp {

struct Color {
  float r = 0.0f;
  float g = 0.0f;
  float b = 0.0f;
  float a = 1.0f;
};

// Normalised destination rectangle (0..1 relative to the program target).
struct RectF {
  float x = 0.0f;
  float y = 0.0f;
  float w = 1.0f;
  float h = 1.0f;
};

struct FontFile {
  std::wstring alias;
  std::wstring path;
};

enum class LayerKind {
  SolidColor,
  Text,
  Image,
  Media,
  Camera,
  Capture,
  Ndi,
  Texture
};

struct Layer {
  LayerKind kind = LayerKind::SolidColor;
  RectF rect;
  Color color;
  // Text layers are rendered with DirectWrite/Direct2D. Font sizes follow
  // the 1920x1080 scene coordinate space and scale to the program target.
  std::wstring text;
  std::wstring fontFamily = L"Segoe UI";
  float fontSize = 48.0f;
  int fontWeight = 600;
  int textAlign = 0;  // 0 left, 1 center, 2 right
  int verticalAlign = 1;  // 0 top, 1 middle, 2 bottom
  float lineHeight = 1.25f;
  bool italic = false;
  bool shadow = false;
  Color textBackground{0.0f, 0.0f, 0.0f, 0.0f};
  float textBackgroundOpacity = 0.0f;
  float textRadius = 0.0f;
  float padding = 0.0f;
  float radius = 0.0f;
  // Shape fill: 0 solid, 1 linear gradient, 2 radial gradient.
  int fillGradient = 0;
  bool circle = false;
  Color gradientTo;
  float gradientAngle = 90.0f;
  // Native motion timeline (evaluated from scene-commit time).
  // 0 none, 1 fade-in, 2 slide-in-left, 3 slide-in-right, 4 slide-up,
  // 5 slide-down, 6 zoom-in, 7 pulse, 8 float, 9 spin, 10 shake.
  int animationPreset = 0;
  float animationDurationMs = 400.0f;
  float animationDelayMs = 0.0f;
  bool animationLoop = false;
  int animationEasing = 1;  // 0 linear, 1 ease-out (default), 2 ease-in-out
  float cropLeft = 0.0f;
  float cropTop = 0.0f;
  float cropRight = 0.0f;
  float cropBottom = 0.0f;
  float clipRadius = 0.0f;
  float blur = 0.0f;
  // Image layer (WIC decoded to a Direct2D bitmap).
  std::wstring imagePath;
  int fit = 0;  // 0 contain, 1 cover
  bool mediaLoop = true;
  bool mirror = false;
  bool flipVertical = false;
  int deviceIndex = 0;
  // GPU texture registry key once native source decoders are attached.
  std::string textureKey;
};

struct Scene {
  std::string id;
  int width = 1920;
  int height = 1080;
  Color background;
  bool gradientBackground = false;
  Color backgroundTo;
  float backgroundAngle = 135.0f;
  std::wstring backgroundImage;
  int transitionType = 0;  // 0 cut, 1 crossfade, 2 slide-left, 3 zoom
  float transitionDurationMs = 0.0f;
  std::vector<Layer> layers;
  std::vector<FontFile> fonts;
};

}  // namespace lp
