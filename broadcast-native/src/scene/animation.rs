//! Pure scene animation evaluation (port of `src/scene/animation.ts`).

use super::model::{
    AnimationPreset, Easing, ElementAnimation, SceneDocument, SceneElement, SceneGroup,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationState {
    pub opacity: f32,
    pub translate_x: f32,
    pub translate_y: f32,
    pub scale: f32,
    pub rotate: f32,
}

impl AnimationState {
    pub const IDENTITY: Self = Self {
        opacity: 1.0,
        translate_x: 0.0,
        translate_y: 0.0,
        scale: 1.0,
        rotate: 0.0,
    };
}

fn ease(progress: f32, easing: Easing) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    match easing {
        Easing::Linear => t,
        Easing::EaseInOut => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
            }
        }
        Easing::EaseOut => 1.0 - (1.0 - t).powi(3),
    }
}

/// Evaluates an element animation at `time_ms` (scene clock). Durations are
/// milliseconds; delays hold the element at its start state; looping presets
/// repeat while the scene keeps painting.
pub fn evaluate_element_animation(
    animation: Option<&ElementAnimation>,
    time_ms: f32,
) -> AnimationState {
    let Some(animation) = animation else {
        return AnimationState::IDENTITY;
    };
    if animation.preset == AnimationPreset::None {
        return AnimationState::IDENTITY;
    }
    let duration = animation.duration_ms.max(1) as f32;
    let raw = (time_ms - animation.delay_ms.max(0) as f32) / duration;
    if raw < 0.0 {
        return AnimationState {
            opacity: 0.0,
            ..AnimationState::IDENTITY
        };
    }
    let cycle = if animation.loop_ {
        raw % 1.0
    } else {
        raw.min(1.0)
    };
    let progress = if animation.loop_ && raw >= 1.0 {
        (raw % 1.0 + 1.0) % 1.0
    } else {
        cycle
    };
    let eased = ease(progress, animation.easing.unwrap_or(Easing::EaseOut));
    match animation.preset {
        AnimationPreset::None => AnimationState::IDENTITY,
        AnimationPreset::FadeIn => AnimationState {
            opacity: eased,
            ..AnimationState::IDENTITY
        },
        AnimationPreset::SlideInLeft => AnimationState {
            opacity: eased,
            translate_x: -(1.0 - eased) * 120.0,
            ..AnimationState::IDENTITY
        },
        AnimationPreset::SlideInRight => AnimationState {
            opacity: eased,
            translate_x: (1.0 - eased) * 120.0,
            ..AnimationState::IDENTITY
        },
        AnimationPreset::SlideUp => AnimationState {
            opacity: eased,
            translate_y: (1.0 - eased) * 80.0,
            ..AnimationState::IDENTITY
        },
        AnimationPreset::SlideDown => AnimationState {
            opacity: eased,
            translate_y: -(1.0 - eased) * 80.0,
            ..AnimationState::IDENTITY
        },
        AnimationPreset::ZoomIn => AnimationState {
            opacity: eased,
            scale: 0.85 + 0.15 * eased,
            ..AnimationState::IDENTITY
        },
        AnimationPreset::Pulse => AnimationState {
            scale: 1.0 + 0.05 * (progress * std::f32::consts::TAU).sin(),
            ..AnimationState::IDENTITY
        },
        AnimationPreset::Float => AnimationState {
            translate_y: (progress * std::f32::consts::TAU).sin() * 12.0,
            ..AnimationState::IDENTITY
        },
        AnimationPreset::Spin => AnimationState {
            rotate: progress * 360.0,
            ..AnimationState::IDENTITY
        },
        AnimationPreset::Shake => AnimationState {
            translate_x: (progress * std::f32::consts::TAU * 2.0).sin() * 12.0,
            ..AnimationState::IDENTITY
        },
    }
}

/// Element animation wins; otherwise a member inherits its group's animation.
pub fn resolve_element_animation<'a>(
    element: &'a SceneElement,
    groups: &'a [SceneGroup],
) -> Option<&'a ElementAnimation> {
    if let Some(animation) = &element.base().animation {
        if animation.preset != AnimationPreset::None {
            return Some(animation);
        }
    }
    let group_id = element.base().group_id.as_deref()?;
    groups
        .iter()
        .find(|group| group.id == group_id)
        .and_then(|group| group.animation.as_ref())
}

/// Changes whenever an animation should restart (scene activation, animation
/// selection or scene update). Ordinary text edits keep the same signature so
/// typing does not replay entrance motion.
pub fn scene_animation_signature(scene: &SceneDocument) -> String {
    let element_part = scene
        .elements
        .iter()
        .map(|element| {
            let animation = element
                .base()
                .animation
                .as_ref()
                .map(|a| {
                    format!(
                        "{:?}:{}:{}:{}",
                        a.preset, a.duration_ms, a.delay_ms, a.loop_
                    )
                })
                .unwrap_or_else(|| "null".into());
            format!("{}:{}", element.id(), animation)
        })
        .collect::<Vec<_>>()
        .join(";");
    let group_part = scene
        .groups
        .iter()
        .map(|group| {
            let animation = group
                .animation
                .as_ref()
                .map(|a| {
                    format!(
                        "{:?}:{}:{}:{}",
                        a.preset, a.duration_ms, a.delay_ms, a.loop_
                    )
                })
                .unwrap_or_else(|| "null".into());
            format!("{}:{}", group.id, animation)
        })
        .collect::<Vec<_>>()
        .join(";");
    format!(
        "{}:{}:{}|{}",
        scene.id, scene.updated_at, element_part, group_part
    )
}
