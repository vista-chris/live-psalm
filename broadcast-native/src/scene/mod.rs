//! Scene models, presets and animation evaluation (Electron scene v2 compatible).

pub mod animation;
pub mod model;
pub mod presets;

pub use animation::{
    AnimationState, evaluate_element_animation, resolve_element_animation,
    scene_animation_signature,
};
pub use model::*;
pub use presets::default_scenes;
