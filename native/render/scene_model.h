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

enum class LayerKind {
  SolidColor,
  Texture
};

struct Layer {
  LayerKind kind = LayerKind::SolidColor;
  RectF rect;
  Color color;
  // GPU texture registry key once native source decoders are attached.
  std::string textureKey;
};

struct Scene {
  std::string id;
  int width = 1920;
  int height = 1080;
  Color background;
  std::vector<Layer> layers;
};

}  // namespace lp
