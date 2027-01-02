//! Scene editor: scene toolbar, layer list with visibility/lock and ordering,
//! real rendered canvas with pointer selection/drag/resize and scene
//! dimension controls, plus the layer inspector for all element types.

use broadcast_core::library::SceneLibrary;
use broadcast_core::media::VideoFormat;
use broadcast_core::scene::model::{
    AnimationPreset, Easing, ElementKind, Fit, SceneElement, SceneFrame, ShapeKind, TextAlign,
    TextBinding, VerticalAlign,
};
use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, SharedString, div,
    img, prelude::*, px, rgb, rgba,
};

use crate::app::{
    BroadcastApp, EDITOR_CANVAS_MAX_W, fit_editor_canvas, parse_f32, parse_i64, parse_u32,
};
use crate::ui::components::{self, BtnKind};
use crate::ui::forms;
use crate::ui::theme as t;
use crate::ui::widgets;

pub fn render(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let scene_id = app.editor_scene_id.clone();
    let scene = scene_id
        .as_deref()
        .and_then(|id| app.core.scene(id))
        .cloned();
    let Some(scene) = scene else {
        return div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .child(components::hint(
                "No scene selected. Create a scene in the library.",
            ))
            .into_any_element();
    };
    let scene_id = scene.id.clone();

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(editor_toolbar(app, cx, &scene_id))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(layers_panel(app, cx, &scene_id))
                .child(canvas_column(app, cx, &scene_id))
                .child(inspector_panel(app, cx, &scene_id)),
        )
        .into_any_element()
}

/// Modal scene editor matching the original Electron "Edit scene" dialog:
/// header + add-layer toolbar + Layers / canvas / Inspector columns + footer.
pub fn render_modal(app: &mut BroadcastApp, cx: &mut Context<BroadcastApp>) -> AnyElement {
    let Some(scene_id) = app.editor_scene_id.clone() else {
        app.ensure_editor_state();
        return div().into_any_element();
    };
    let Some(scene) = app.core.scene(&scene_id).cloned() else {
        return div().into_any_element();
    };
    let name = scene.name.clone();
    let layer_count = scene.elements.len();
    let is_preview = app.core.library().preview_scene_id == scene_id;
    let is_active = app.core.library().active_scene_id == scene_id;
    let mut badges = div().flex().items_center().gap(px(4.));
    if is_active {
        badges = badges.child(components::badge("Programme", components::Tone::Live));
    }
    if is_preview {
        badges = badges.child(components::badge("Preview", components::Tone::Preview));
    }
    badges = badges.child(components::meta(format!(
        "{layer_count} layer{}",
        if layer_count == 1 { "" } else { "s" }
    )));

    let add_kinds = [
        ("Text", ElementKind::Text),
        ("Shape", ElementKind::Shape),
        ("Image", ElementKind::Image),
        ("Camera", ElementKind::Camera),
        ("Display", ElementKind::Display),
        ("Window", ElementKind::Window),
        ("Video device", ElementKind::VideoDevice),
        ("Audio in", ElementKind::AudioInput),
        ("Media", ElementKind::Media),
        ("Scene", ElementKind::Scene),
        ("Browser", ElementKind::Browser),
        ("Presentation", ElementKind::Presentation),
    ];
    let mut toolbar = div()
        .flex()
        .flex_none()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.))
        .px(px(t::GAP_3))
        .py(px(t::GAP_2))
        .border_b_1()
        .border_color(rgb(t::border()))
        .bg(rgb(t::bg()));
    for (label, kind) in add_kinds {
        toolbar = toolbar.child(compact_tool_btn(
            format!("scene-add-{label}"),
            label,
            true,
            cx.listener(move |this, _, _, cx| {
                this.add_layer(kind);
                cx.notify();
            }),
        ));
    }
    toolbar = toolbar
        .child(compact_tool_btn(
            "scene-add-NDI",
            "NDI",
            true,
            cx.listener(move |this, _, _, cx| {
                this.add_ndi_layer();
                cx.notify();
            }),
        ))
        .child(
            div()
                .flex_none()
                .w(px(1.))
                .h(px(18.))
                .mx(px(3.))
                .bg(rgb(t::border())),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(components::meta("Snap"))
                .child(components::switch(
                    "editor-snap-toggle",
                    app.editor_snap_enabled,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.editor_snap_enabled = !this.editor_snap_enabled;
                        cx.notify();
                    }),
                )),
        )
        .child(div().flex_1())
        .child(compact_tool_btn(
            "scene-modal-preview",
            if is_preview { "In Preview" } else { "Queue in Preview" },
            false,
            {
                let sid = scene_id.clone();
                cx.listener(move |this, _, _, cx| {
                    this.preview_scene(&sid);
                    cx.notify();
                })
            },
        ));

    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_3))
        .h(px(52.))
        .px(px(t::GAP_4))
        .border_b_1()
        .border_color(rgb(t::border()))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(t::WEIGHT_SEMIBOLD)
                        .text_color(rgb(t::fg()))
                        .child("Edit scene"),
                )
                .child(components::meta(name)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(badges)
                .child(components::btn(
                    "scene-modal-close",
                    "Close",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.scene_editor_open = false;
                        this.submit_render_state();
                        cx.notify();
                    }),
                )),
        );

    let footer = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(t::GAP_3))
        .px(px(t::GAP_4))
        .py(px(t::GAP_2))
        .border_t_1()
        .border_color(rgb(t::border()))
        .child(components::meta(
            "Drag to move · use the lower-right handle to resize · edits apply live to the scene",
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(compact_tool_btn(
                    "scene-modal-cancel",
                    "Close",
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.scene_editor_open = false;
                        this.submit_render_state();
                        cx.notify();
                    }),
                ))
                .child(compact_tool_btn(
                    "scene-modal-done",
                    "Done",
                    true,
                    cx.listener(|this, _, _, cx| {
                        this.scene_editor_open = false;
                        this.submit_render_state();
                        cx.notify();
                    }),
                )),
        );

    let card = div()
        .id("scene-editor-modal")
        .flex()
        .flex_col()
        .w(px(1160.))
        .max_h(px(760.))
        .rounded(px(6.))
        .bg(rgb(t::card()))
        .border_1()
        .border_color(rgb(t::border_strong()))
        .overflow_hidden()
        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
        .child(header)
        .child(toolbar)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(layers_panel(app, cx, &scene_id))
                .child(canvas_column(app, cx, &scene_id))
                .child(inspector_panel(app, cx, &scene_id)),
        )
        .child(footer);

    div()
        .id("scene-editor-overlay")
        .absolute()
        .left(px(0.))
        .top(px(0.))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x000000a6))
        .occlude()
        .on_click(cx.listener(|this, _, _, cx| {
            this.scene_editor_open = false;
            this.submit_render_state();
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}

fn compact_tool_btn(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    primary: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(26.))
        .px(px(8.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(if primary {
            t::border_strong()
        } else {
            t::border()
        }))
        .bg(if primary {
            rgb(t::card_raised())
        } else {
            rgba(0x00000000)
        })
        .text_size(px(t::TEXT_2XS))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(if primary { t::fg() } else { t::muted_fg() }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(t::accent())).text_color(rgb(t::fg())))
        .on_click(on_click)
        .child(label)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Toolbar
// ---------------------------------------------------------------------------

fn editor_toolbar(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    scene_id: &str,
) -> AnyElement {
    let scenes = app.core.library().scenes.clone();
    let scene = app.core.scene(scene_id).cloned();
    let name = scene
        .as_ref()
        .map(|scene| scene.name.clone())
        .unwrap_or_default();
    let layer_count = scene
        .as_ref()
        .map(|scene| scene.elements.len())
        .unwrap_or(0);
    let is_preview = app.core.library().preview_scene_id == scene_id;
    let is_active = app.core.library().active_scene_id == scene_id;
    let mut badges = div().flex().items_center().gap(px(4.));
    if is_active {
        badges = badges.child(components::badge("Programme", components::Tone::Live));
    }
    if is_preview {
        badges = badges.child(components::badge("Preview", components::Tone::Preview));
    }
    let scene_options = scenes
        .iter()
        .map(|scene| (scene.name.clone(), scene.id.clone()))
        .collect::<Vec<_>>();
    let scene_select = forms::select_field(
        app,
        cx,
        "editor-scene-select",
        "Scene",
        name.clone(),
        scene_options,
        scene_id.to_string(),
        |this, value| this.select_editor_scene(&value),
    );
    let rename_sid = scene_id.to_string();
    let scene_name_input = forms::text_field(
        app,
        cx,
        "scene-name",
        "Scene name",
        &name,
        "Scene name",
        |_this, _input| {},
        move |this, input, now| {
            let name = input.trim();
            if name.is_empty() {
                return Err("Enter a scene name.".into());
            }
            if this.core.rename_scene(&rename_sid, name, now) {
                Ok(())
            } else {
                Err("That scene no longer exists.".into())
            }
        },
    );
    let queue_id = scene_id.to_string();
    div()
        .flex()
        .flex_none()
        .items_end()
        .justify_between()
        .gap(px(t::GAP_3))
        .px(px(t::GAP_3))
        .py(px(t::GAP_2))
        .bg(rgb(t::card()))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(t::GAP_3))
                .min_w_0()
                .flex_1()
                .child(div().w(px(220.)).child(scene_select))
                .child(div().w(px(240.)).child(scene_name_input))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .pb(px(7.))
                        .child(badges)
                        .child(components::meta(format!(
                            "{layer_count} layer{}",
                            if layer_count == 1 { "" } else { "s" }
                        ))),
                ),
        )
        .child(div().pb(px(1.)).child(components::btn(
            "editor-queue-preview",
            if is_preview {
                "In Preview"
            } else {
                "Queue in Preview"
            },
            BtnKind::Secondary,
            cx.listener(move |this, _, _, cx| {
                this.preview_scene(&queue_id);
                cx.notify();
            }),
        )))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Layers panel
// ---------------------------------------------------------------------------

fn layer_summary(element: &SceneElement) -> String {
    let detail = match element {
        SceneElement::Text(text) => match text.binding {
            Some(binding) => format!("Text · binding {}", binding.as_str()),
            None => "Text".into(),
        },
        SceneElement::AudioInput(input) => {
            if input.muted {
                "Audio input · muted".into()
            } else {
                "Audio input · active".into()
            }
        }
        SceneElement::Media(media) => {
            if media.audio_enabled {
                format!("Media · audio on · loop {}", on_off(media.loop_playback))
            } else {
                format!("Media · video only · loop {}", on_off(media.loop_playback))
            }
        }
        SceneElement::Scene(source) => format!("Nested scene · {}", source.scene_id),
        SceneElement::Browser(browser) => {
            if browser.url.to_ascii_lowercase().starts_with("ndi://") {
                "NDI source".into()
            } else {
                "Browser".into()
            }
        }
        SceneElement::Camera(_) => "Camera".into(),
        SceneElement::Display(_) => "Display capture".into(),
        SceneElement::Window(_) => "Window capture".into(),
        SceneElement::VideoDevice(_) => "Video capture device".into(),
        SceneElement::Image(_) => "Image".into(),
        SceneElement::Shape(shape) => format!("Shape · {}", shape.kind.label()),
        SceneElement::Presentation(_) => "Presentation".into(),
    };
    format!("{detail} · z-index {}", element.z_index())
}

fn layers_panel(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    scene_id: &str,
) -> AnyElement {
    let Some(scene) = app.core.scene(scene_id).cloned() else {
        return div().into_any_element();
    };
    let selected_id = app.selected_element_id.clone();
    let selected_scene = scene_id.to_string();

    let mut rows: Vec<AnyElement> = Vec::new();
    let layers = SceneLibrary::layers_top_first(&scene);
    if layers.is_empty() {
        rows.push(
            div()
                .p(px(t::GAP_3))
                .child(components::hint(
                    "This scene has no layers. Add one above; it lands on top of the stack.",
                ))
                .into_any_element(),
        );
    }
    for element in layers {
        let element_id = element.id().to_string();
        let name = element.name().to_string();
        let is_selected = selected_id.as_deref() == Some(element_id.as_str());
        let visible = element.visible();
        let locked = element.locked();
        let summary = layer_summary(element);
        let sid = selected_scene.clone();

        let eid_select = element_id.clone();
        let sid_vis = selected_scene.clone();
        let eid_vis = element_id.clone();
        let sid_lock = selected_scene.clone();
        let eid_lock = element_id.clone();
        let sid_up = selected_scene.clone();
        let eid_up = element_id.clone();
        let sid_down = selected_scene.clone();
        let eid_down = element_id.clone();
        let sid_remove = selected_scene.clone();
        let eid_remove = element_id.clone();
        let _ = sid;

        rows.push(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .w_full()
                .px(px(t::GAP_2))
                .py(px(t::GAP_2))
                .rounded(px(4.))
                .when(is_selected, |el| el.bg(rgb(t::accent())))
                .child(
                    div()
                        .id(format!("layer-select-{element_id}"))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_editor_element(&eid_select);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_size(px(t::TEXT_SM))
                                        .font_weight(t::WEIGHT_SEMIBOLD)
                                        .text_color(rgb(t::fg()))
                                        .child(name),
                                )
                                .when(!visible, |el| {
                                    el.child(components::badge("Hidden", components::Tone::Neutral))
                                })
                                .when(locked, |el| {
                                    el.child(components::badge("Locked", components::Tone::Neutral))
                                }),
                        )
                        .child(components::meta(summary)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(components::meta("Visible"))
                                .child(components::switch(
                                    format!("layer-visible-{element_id}"),
                                    visible,
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        this.set_layer_visible(&sid_vis, &eid_vis, !visible);
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(components::meta("Locked"))
                                .child(components::switch(
                                    format!("layer-lock-{element_id}"),
                                    locked,
                                    false,
                                    cx.listener(move |this, _, _, cx| {
                                        this.set_layer_locked(&sid_lock, &eid_lock, !locked);
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(components::btn(
                            format!("layer-up-{element_id}"),
                            "Up",
                            BtnKind::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                this.move_layer(&sid_up, &eid_up, true);
                                cx.notify();
                            }),
                        ))
                        .child(components::btn(
                            format!("layer-down-{element_id}"),
                            "Down",
                            BtnKind::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                this.move_layer(&sid_down, &eid_down, false);
                                cx.notify();
                            }),
                        ))
                        .child(components::btn(
                            format!("layer-remove-{element_id}"),
                            "Remove",
                            BtnKind::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                this.remove_layer(&sid_remove, &eid_remove);
                                cx.notify();
                            }),
                        )),
                )
                .into_any_element(),
        );
    }

    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(210.))
        .h_full()
        .bg(rgb(t::card()))
        .border_r_1()
        .border_color(rgb(t::border()))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .h(px(t::PANEL_HEADER_H))
                .px(px(t::GAP_3))
                .child(components::title("Layers"))
                .child(components::meta("top first")),
        )
        .child(
            div()
                .id("editor-layer-list")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(rows),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Canvas column
// ---------------------------------------------------------------------------

fn canvas_column(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    scene_id: &str,
) -> AnyElement {
    let Some(scene) = app.core.scene(scene_id).cloned() else {
        return div().into_any_element();
    };
    let selected_element = app.selected_element_id.clone();
    let (display_w, display_h) = fit_editor_canvas(scene.canvas.width, scene.canvas.height);
    let frame = app.editor_frame(scene_id);

    let mut column = div()
        .id("editor-canvas")
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(t::GAP_3))
                .p(px(t::GAP_4)),
        );

    let mut inner = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(t::GAP_3))
        .w_full()
        .max_w(px(EDITOR_CANVAS_MAX_W + 2.0));

    // --- Canvas metadata and dimension/aspect controls ----------------------
    let bg_summary = match scene.canvas.background.kind {
        broadcast_core::scene::model::BackgroundKind::Solid => format!(
            "Solid {}",
            scene
                .canvas
                .background
                .color
                .clone()
                .unwrap_or_else(|| "#0e0e10".into())
        ),
        broadcast_core::scene::model::BackgroundKind::Gradient => format!(
            "Gradient {} → {}",
            scene
                .canvas
                .background
                .from
                .clone()
                .unwrap_or_else(|| "#111827".into()),
            scene
                .canvas
                .background
                .to
                .clone()
                .unwrap_or_else(|| "#020617".into())
        ),
        broadcast_core::scene::model::BackgroundKind::Image => format!(
            "Image {}",
            scene
                .canvas
                .background
                .src
                .clone()
                .unwrap_or_else(|| "(missing source)".into())
        ),
    };

    let mut aspect_items = Vec::new();
    let ratio = scene.canvas.width / scene.canvas.height.max(1.0);
    for (label, preset_w, preset_h) in [
        ("16:9", 1920.0_f32, 1080.0_f32),
        ("9:16", 1080.0, 1920.0),
        ("4:3", 1440.0, 1080.0),
        ("1:1", 1080.0, 1080.0),
    ] {
        let selected = (ratio - preset_w / preset_h).abs() < 0.01;
        let sid = scene_id.to_string();
        aspect_items.push(components::choice(
            format!("canvas-aspect-{label}"),
            label,
            selected,
            cx.listener(move |this, _, _, cx| {
                this.set_scene_dimensions(&sid, preset_w, preset_h);
                cx.notify();
            }),
        ));
    }
    let aspect_buttons = components::toggle_group(aspect_items);
    let width_field = canvas_dimension_field(
        app,
        cx,
        scene_id,
        true,
        scene.canvas.width,
        scene.canvas.height,
    );
    let height_field = canvas_dimension_field(
        app,
        cx,
        scene_id,
        false,
        scene.canvas.height,
        scene.canvas.width,
    );
    let dimension_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_end()
        .justify_center()
        .gap(px(t::GAP_3))
        .w_full()
        .child(div().w(px(112.)).child(width_field))
        .child(div().w(px(112.)).child(height_field))
        .child(div().pb(px(5.)).child(aspect_buttons))
        .child(
            div()
                .pb(px(8.))
                .min_w_0()
                .child(components::meta(bg_summary)),
        );

    inner = inner.child(dimension_row);

    // --- Real rendered canvas with selection/drag/resize overlays -----------
    let mut surface = div()
        .id("editor-canvas-surface")
        .relative()
        .flex_none()
        .w(px(display_w))
        .h(px(display_h))
        .bg(rgb(t::surface_monitor()))
        .rounded(px(4.))
        .overflow_hidden()
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
            if this.canvas_drag.is_none() {
                return;
            }
            if event.pressed_button == Some(MouseButton::Left) {
                this.update_canvas_drag((f32::from(event.position.x), f32::from(event.position.y)));
            } else {
                this.end_canvas_drag();
            }
            cx.notify();
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _event, _window, cx| {
                if this.canvas_drag.is_some() {
                    this.end_canvas_drag();
                    cx.notify();
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _event, _window, cx| {
                if this.canvas_drag.is_some() {
                    this.end_canvas_drag();
                    cx.notify();
                }
            }),
        );

    match &frame {
        Ok(frame) => match widgets::frame_image(frame) {
            Ok(image) => {
                surface = surface.child(
                    img(image)
                        .w(px(display_w))
                        .h(px(display_h))
                        .object_fit(ObjectFit::Fill),
                );
            }
            Err(message) => {
                surface = surface.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size_full()
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::warning()))
                        .child(format!("Unable to display rendered frame: {message}")),
                );
            }
        },
        Err(message) => {
            surface = surface.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size_full()
                    .text_size(px(t::TEXT_XS))
                    .text_color(rgb(t::warning()))
                    .child(format!("Scene render failed: {message}")),
            );
        }
    }

    // Interactive layer boxes sit on top of the rendered pixels. Paint order
    // ascends so the topmost layer is painted (and hit-tested) last.
    let scale = (display_w / scene.canvas.width.max(1.0)).max(0.00001);
    for element in SceneLibrary::layers_paint_order(&scene) {
        if !element.visible() || element.kind() == ElementKind::AudioInput {
            continue;
        }
        let f = element.frame();
        if f.width <= 0.0 || f.height <= 0.0 {
            continue;
        }
        let id = element.id().to_string();
        let selected = selected_element.as_deref() == Some(id.as_str());
        let locked = element.locked();
        let x = f.x * scale;
        let y = f.y * scale;
        let w = (f.width * scale).max(1.0);
        let h = (f.height * scale).max(1.0);
        let border = if selected {
            rgb(t::primary())
        } else if locked {
            rgba(0xce9331aa)
        } else {
            rgba(0xe4e4e840)
        };
        let sid = scene_id.to_string();
        let eid = id.clone();
        let mut overlay = div()
            .id(format!("editor-layer-{id}"))
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .border_1()
            .border_color(border)
            .cursor_move()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    this.begin_canvas_drag(
                        &sid,
                        &eid,
                        false,
                        (f32::from(event.position.x), f32::from(event.position.y)),
                    );
                    cx.notify();
                }),
            );
        if selected {
            overlay = overlay.bg(rgba(0xeeeef114));
            if w >= 64.0 && h >= 24.0 {
                overlay = overlay.child(
                    div()
                        .absolute()
                        .left(px(3.))
                        .top(px(3.))
                        .px(px(4.))
                        .py(px(1.))
                        .bg(rgba(0x151517cc))
                        .rounded(px(2.))
                        .text_size(px(t::TEXT_2XS))
                        .text_color(rgb(t::fg()))
                        .child(element.name().to_string()),
                );
            }
            if !locked {
                let hs = scene_id.to_string();
                let he = id.clone();
                overlay = overlay.child(
                    div()
                        .id(format!("editor-resize-{id}"))
                        .absolute()
                        .right(px(0.))
                        .bottom(px(0.))
                        .w(px(12.))
                        .h(px(12.))
                        .bg(rgb(t::primary()))
                        .border_1()
                        .border_color(rgb(t::bg()))
                        .cursor_nwse_resize()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                                cx.stop_propagation();
                                this.begin_canvas_drag(
                                    &hs,
                                    &he,
                                    true,
                                    (f32::from(event.position.x), f32::from(event.position.y)),
                                );
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        surface = surface.child(overlay);
    }

    inner = inner.child(surface);

    // --- Render status footer -------------------------------------------------
    match &frame {
        Ok(frame) => {
            let (w, h) = frame.rgba().map(|(w, h, _)| (w, h)).unwrap_or((0, 0));
            let visible = frame.plan.layers.len();
            inner = inner.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(t::GAP_2))
                    .w(px(display_w))
                    .child(components::meta(format!(
                        "{w}×{h} · {:.1} ms · seq {} · {} layer{}",
                        frame.render_duration_us as f32 / 1000.0,
                        frame.sequence,
                        visible,
                        if visible == 1 { "" } else { "s" }
                    )))
                    .child(if frame.plan.source_keys.is_empty() {
                        components::meta("")
                    } else {
                        components::meta(format!("Sources: {}", frame.plan.source_keys.join(", ")))
                    }),
            );
            if !frame.warnings.is_empty() {
                let summary = frame
                    .warnings
                    .iter()
                    .take(3)
                    .map(|warning| warning.message.clone())
                    .collect::<Vec<_>>()
                    .join(" · ");
                inner = inner.child(
                    div()
                        .w(px(display_w))
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::warning()))
                        .child(format!(
                            "{} render warning{}: {summary}",
                            frame.warnings.len(),
                            if frame.warnings.len() == 1 { "" } else { "s" }
                        )),
                );
            }
        }
        Err(message) => {
            inner = inner.child(components::hint(format!(
                "Could not render this scene: {message}"
            )));
        }
    }

    column = column.child(inner);
    column.into_any_element()
}

// ---------------------------------------------------------------------------
// Inspector panel
// ---------------------------------------------------------------------------

fn inspector_panel(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    scene_id: &str,
) -> AnyElement {
    let element = app
        .selected_element_id
        .as_deref()
        .and_then(|_| app.core.scene(scene_id))
        .and_then(|scene| {
            scene
                .elements
                .iter()
                .find(|el| el.id() == app.selected_element_id.as_deref().unwrap_or(""))
        })
        .cloned();
    let scene_id = scene_id.to_string();

    let header_kind = element
        .as_ref()
        .map(|el| el.kind().label().to_string())
        .unwrap_or_else(|| "No layer selected".into());

    let body: AnyElement = match element {
        None => div()
            .flex()
            .flex_col()
            .gap(px(t::GAP_2))
            .child(components::hint(
                "Select a layer in the Layers panel to edit its frame, appearance and source settings.",
            ))
            .into_any_element(),
        Some(element) => {
            let element_id = element.id().to_string();
            let mut fields: Vec<AnyElement> = Vec::new();
            let sid = scene_id.as_str();
            let eid = element_id.as_str();
            let media_catalog = app.core.media_device_catalog().clone();

            // --- Common base fields ---
            fields.push(section("Layer"));
            fields.push(string_field(app, cx,
                "el-name",
                "Name",
                element.name().to_string(),
                sid,
                eid,
                |el, value| el.base_mut().name = value,
            ));
            fields.push(bool_field(
                cx,
                "el-visible",
                "Visible",
                element.visible(),
                "On air eligible",
                "Hidden",
                if element.visible() { "Hide" } else { "Show" },
                sid,
                eid,
                |el, value| el.base_mut().visible = value,
            ));
            fields.push(bool_field(
                cx,
                "el-locked",
                "Locked",
                element.locked(),
                "Locked in editor",
                "Unlocked",
                if element.locked() { "Unlock" } else { "Lock" },
                sid,
                eid,
                |el, value| el.base_mut().locked = value,
            ));

            // --- Frame ---
            let frame = element.frame().clone();
            fields.push(section("Frame"));
            fields.push(f32_field(app, cx, "el-x", "X", frame.x, sid, eid, |el, v| set_frame_x(el, v)));
            fields.push(f32_field(app, cx, "el-y", "Y", frame.y, sid, eid, |el, v| set_frame_y(el, v)));
            fields.push(f32_field(app, cx, "el-w", "Width", frame.width, sid, eid, |el, v| set_frame_w(el, v)));
            fields.push(f32_field(app, cx, "el-h", "Height", frame.height, sid, eid, |el, v| set_frame_h(el, v)));
            fields.push(f32_field(app, cx,
                "el-rotation",
                "Rotation",
                frame.rotation.unwrap_or(0.0),
                sid,
                eid,
                |el, v| el.frame_mut().rotation = Some(v),
            ));
            fields.push(f32_slider_field(
                cx,
                "el-opacity",
                "Opacity",
                frame.effective_opacity(),
                0.0,
                1.0,
                0.05,
                true,
                sid,
                eid,
                |el, v| el.frame_mut().opacity = Some(v.clamp(0.0, 1.0)),
            ));

            // --- Crop ---
            if element.supports_crop() {
                let crop = element.base().crop.clone().unwrap_or_default();
                fields.push(section("Crop"));
                fields.push(f32_field(app, cx, "el-crop-left", "Left", crop.left, sid, eid, crop_left));
                fields.push(f32_field(app, cx, "el-crop-top", "Top", crop.top, sid, eid, crop_top));
                fields.push(f32_field(app, cx, "el-crop-right", "Right", crop.right, sid, eid, crop_right));
                fields.push(f32_field(app, cx, "el-crop-bottom", "Bottom", crop.bottom, sid, eid, crop_bottom));
                let sid_clear = sid.to_string();
                let eid_clear = eid.to_string();
                fields.push(
                    div().flex().justify_end().child(components::choice(
                        "el-crop-clear",
                        "Clear crop",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.core.update_element(
                                &sid_clear,
                                &eid_clear,
                                |el| el.base_mut().crop = None,
                                this.now(),
                            );
                            cx.notify();
                        }),
                    )).into_any_element(),
                );
            }

            // --- Effects ---
            fields.push(section("Effects"));
            fields.push(f32_slider_field(
                cx,
                "el-blur",
                "Blur",
                element.base().blur.unwrap_or(0.0),
                0.0,
                64.0,
                1.0,
                false,
                sid,
                eid,
                |el, v| {
                    el.base_mut().blur = if v <= 0.0 { None } else { Some(v.clamp(0.0, 64.0)) };
                },
            ));
            let flip = element.base().flip_vertical.unwrap_or(false);
            fields.push(bool_field(
                cx,
                "el-flip",
                "Flip vertical",
                flip,
                "Flipped",
                "Not flipped",
                if flip { "Unflip" } else { "Flip" },
                sid,
                eid,
                |el, value| el.base_mut().flip_vertical = Some(value),
            ));

            // --- Animation ---
            let animation = element.base().animation.clone().unwrap_or_default();
            fields.push(section("Animation"));
            let presets = AnimationPreset::ALL;
            let preset_options = presets
                .iter()
                .map(|preset| (preset.label(), *preset))
                .collect::<Vec<_>>();
            fields.push(choice_row(
                app,
                cx,
                "anim-preset",
                "Animation preset",
                animation.preset.label(),
                &preset_options,
                animation.preset,
                sid,
                eid,
                |el, preset| set_animation_preset(el, preset),
            ));
            fields.push(u32_field(app, cx,
                "anim-duration",
                "Duration (ms)",
                animation.duration_ms,
                sid,
                eid,
                |el, v| {
                    let mut anim = el.base().animation.clone().unwrap_or_default();
                    anim.duration_ms = v.min(60_000);
                    el.base_mut().animation = Some(anim);
                },
            ));
            fields.push(u32_field(app, cx,
                "anim-delay",
                "Delay (ms)",
                animation.delay_ms,
                sid,
                eid,
                |el, v| {
                    let mut anim = el.base().animation.clone().unwrap_or_default();
                    anim.delay_ms = v.min(60_000);
                    el.base_mut().animation = Some(anim);
                },
            ));
            let easing_options = [
                ("Linear", Easing::Linear),
                ("Ease out", Easing::EaseOut),
                ("Ease in-out", Easing::EaseInOut),
            ];
            let easing = animation.easing.unwrap_or(Easing::EaseOut);
            fields.push(choice_row(app, cx,
                "anim-easing",
                "Easing",
                easing.label(),
                &easing_options,
                easing,
                sid,
                eid,
                |el, value| {
                    let mut anim = el.base().animation.clone().unwrap_or_default();
                    anim.easing = Some(value);
                    el.base_mut().animation = Some(anim);
                },
            ));
            fields.push(bool_field(
                cx,
                "anim-loop",
                "Loop",
                animation.loop_,
                "Loops",
                "Plays once",
                if animation.loop_ { "Stop looping" } else { "Loop" },
                sid,
                eid,
                |el, value| {
                    let mut anim = el.base().animation.clone().unwrap_or_default();
                    anim.loop_ = value;
                    el.base_mut().animation = Some(anim);
                },
            ));

            // --- Type-specific ---
            match &element {
                SceneElement::Text(text) => {
                    fields.push(section("Text"));
                    fields.push(string_field(app, cx, "text-content", "Content", text.content.clone(), sid, eid, |el, value| {
                        if let SceneElement::Text(text) = el {
                            text.content = value;
                        }
                    }));
                    let mut binding_options: Vec<(&str, Option<TextBinding>)> = vec![("None", None)];
                    for binding in TextBinding::ALL {
                        binding_options.push((binding.label(), Some(binding)));
                    }
                    fields.push(choice_row(app, cx,
                        "text-binding",
                        "Binding",
                        text.binding.map(|binding| binding.label()).unwrap_or("None"),
                        &binding_options,
                        text.binding,
                        sid,
                        eid,
                        |el, value| {
                            if let SceneElement::Text(text) = el {
                                text.binding = value;
                            }
                        },
                    ));
                    fields.push(string_field(app, cx, "text-font", "Font family", text.font_family.clone(), sid, eid, |el, value| {
                        if let SceneElement::Text(text) = el {
                            text.font_family = value;
                        }
                    }));
                    fields.push(f32_slider_field(
                        cx,
                        "text-size",
                        "Font size",
                        text.font_size,
                        8.0,
                        240.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::Text(text) = el {
                                text.font_size = v.clamp(4.0, 400.0);
                            }
                        },
                    ));
                    fields.push(string_field(app, cx, "text-weight", "Font weight", text.font_weight.clone(), sid, eid, |el, value| {
                        if let SceneElement::Text(text) = el {
                            text.font_weight = value;
                        }
                    }));
                    fields.push(string_field(app, cx, "text-color", "Color", text.color.clone(), sid, eid, |el, value| {
                        if let SceneElement::Text(text) = el {
                            text.color = value;
                        }
                    }));
                    let align_options = [
                        ("Left", TextAlign::Left),
                        ("Center", TextAlign::Center),
                        ("Right", TextAlign::Right),
                    ];
                    fields.push(choice_row(app, cx, "text-align", "Align", text.align.label(), &align_options, text.align, sid, eid, |el, value| {
                        if let SceneElement::Text(text) = el {
                            text.align = value;
                        }
                    }));
                    let valign_options = [
                        ("Top", VerticalAlign::Top),
                        ("Middle", VerticalAlign::Middle),
                        ("Bottom", VerticalAlign::Bottom),
                    ];
                    let valign = text.vertical_align.unwrap_or(VerticalAlign::Middle);
                    fields.push(choice_row(app, cx, "text-valign", "Vertical align", valign.label(), &valign_options, valign, sid, eid, |el, value| {
                        if let SceneElement::Text(text) = el {
                            text.vertical_align = Some(value);
                        }
                    }));
                    let uppercase = text.uppercase.unwrap_or(false);
                    fields.push(bool_field(cx, "text-uppercase", "Uppercase", uppercase, "Uppercase", "As written", if uppercase { "Turn off" } else { "Turn on" }, sid, eid, |el, value| {
                        if let SceneElement::Text(text) = el {
                            text.uppercase = Some(value);
                        }
                    }));
                    fields.push(f32_slider_field(
                        cx,
                        "text-radius",
                        "Radius",
                        text.radius,
                        0.0,
                        200.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::Text(text) = el {
                                text.radius = v.clamp(0.0, 200.0);
                            }
                        },
                    ));
                }
                SceneElement::Image(image) => {
                    fields.push(section("Image"));
                    fields.push(string_field(app, cx, "image-src", "Source", image.src.clone(), sid, eid, |el, value| {
                        if let SceneElement::Image(image) = el {
                            image.src = value;
                        }
                    }));
                    fields.push(fit_row(app, cx, "image-fit", image.fit, sid, eid));
                    fields.push(f32_slider_field(
                        cx,
                        "image-radius",
                        "Radius",
                        image.radius,
                        0.0,
                        200.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::Image(image) = el {
                                image.radius = v.clamp(0.0, 200.0);
                            }
                        },
                    ));
                }
                SceneElement::Shape(shape) => {
                    fields.push(section("Shape"));
                    let kind_options = [("Rectangle", ShapeKind::Rect), ("Circle", ShapeKind::Circle)];
                    fields.push(choice_row(app, cx, "shape-kind", "Shape", shape.kind.label(), &kind_options, shape.kind, sid, eid, |el, value| {
                        if let SceneElement::Shape(shape) = el {
                            shape.kind = value;
                        }
                    }));
                    fields.push(string_field(app, cx, "shape-fill", "Fill", shape.fill.clone(), sid, eid, |el, value| {
                        if let SceneElement::Shape(shape) = el {
                            shape.fill = value;
                        }
                    }));
                    fields.push(f32_slider_field(
                        cx,
                        "shape-radius",
                        "Radius",
                        shape.radius,
                        0.0,
                        200.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::Shape(shape) = el {
                                shape.radius = v.clamp(0.0, 400.0);
                            }
                        },
                    ));
                }
                SceneElement::Camera(camera) => {
                    fields.push(section("Camera"));
                    let mut device_options: Vec<(String, String)> = vec![
                        ("Default camera".into(), String::new()),
                    ];
                    for device in &media_catalog.cameras {
                        device_options.push((device.name.clone(), device.id.clone()));
                    }
                    let selected = media_catalog
                        .camera(if camera.device_id.is_empty() { "" } else { &camera.device_id })
                        .cloned();
                    let current_label = selected
                        .as_ref()
                        .map(|device| device.name.clone())
                        .unwrap_or_else(|| {
                            if camera.device_id.is_empty() {
                                "System default".into()
                            } else {
                                camera.device_id.clone()
                            }
                        });
                    fields.push(dynamic_choice_row(app, cx,
                        "camera-device-picker",
                        "Camera",
                        &current_label,
                        &device_options,
                        camera.device_id.clone(),
                        sid,
                        eid,
                        |el, value| {
                            if let SceneElement::Camera(camera) = el {
                                camera.device_id = value;
                            }
                        },
                    ));
                    let mut resolution_options: Vec<(String, (u32, u32))> =
                        vec![("Auto".into(), (0, 0))];
                    let mut fps_options: Vec<(String, u32)> = vec![("Auto".into(), 0)];
                    if let Some(camera_device) = &selected {
                        for (width, height) in camera_device.resolutions() {
                            resolution_options.push((format!("{width}×{height}"), (width, height)));
                        }
                        let rates = if camera.width > 0 && camera.height > 0 {
                            camera_device.frame_rates(camera.width, camera.height)
                        } else {
                            let mut all: Vec<u32> = camera_device
                                .formats
                                .iter()
                                .map(VideoFormat::fps_rounded)
                                .collect();
                            all.sort_unstable();
                            all.dedup();
                            all
                        };
                        for fps in rates {
                            fps_options.push((format!("{fps} fps"), fps));
                        }
                    }
                    if !resolution_options
                        .iter()
                        .any(|(_, value)| *value == (camera.width, camera.height))
                    {
                        resolution_options.push((
                            format!("{}×{}", camera.width, camera.height),
                            (camera.width, camera.height),
                        ));
                    }
                    if !fps_options.iter().any(|(_, value)| *value == camera.fps) {
                        fps_options.push((format!("{} fps", camera.fps), camera.fps));
                    }
                    fields.push(dynamic_choice_row(app, cx,
                        "camera-resolution",
                        "Resolution",
                        &format!(
                            "{}",
                            if camera.width == 0 || camera.height == 0 {
                                "Auto".to_string()
                            } else {
                                format!("{}×{}", camera.width, camera.height)
                            }
                        ),
                        &resolution_options,
                        (camera.width, camera.height),
                        sid,
                        eid,
                        |el, value| {
                            if let SceneElement::Camera(camera) = el {
                                camera.width = value.0;
                                camera.height = value.1;
                            }
                        },
                    ));
                    fields.push(dynamic_choice_row(app, cx,
                        "camera-fps",
                        "Frame rate",
                        &if camera.fps == 0 {
                            "Auto".to_string()
                        } else {
                            format!("{} fps", camera.fps)
                        },
                        &fps_options,
                        camera.fps,
                        sid,
                        eid,
                        |el, value| {
                            if let SceneElement::Camera(camera) = el {
                                camera.fps = value;
                            }
                        },
                    ));
                    if media_catalog.cameras.is_empty() {
                        fields.push(components::meta("No cameras detected"));
                    }
                    fields.push(components::btn(
                        "camera-refresh-devices",
                        "Refresh devices",
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.refresh_media_devices();
                            cx.notify();
                        }),
                    ));
                    let status_key = format!(
                        "camera:{}",
                        if camera.device_id.is_empty() {
                            "default"
                        } else {
                            &camera.device_id
                        }
                    );
                    if let Some(status) = app.core.media_source_diagnostics(&status_key) {
                        let detail = if let Some(message) = &status.message {
                            format!(" · {message}")
                        } else {
                            String::new()
                        };
                        fields.push(components::meta(format!(
                            "Capture: {} · {}×{} @ {:.0} fps · {} frames · {} dropped · {} restart(s){}",
                            status.phase.label(),
                            status.width,
                            status.height,
                            status.fps,
                            status.frames_received,
                            status.frames_dropped,
                            status.restart_count,
                            detail
                        )));
                    }
                    fields.push(string_field(app, cx, "camera-device", "Device path", camera.device_id.clone(), sid, eid, |el, value| {
                        if let SceneElement::Camera(camera) = el {
                            camera.device_id = value;
                        }
                    }));
                    fields.push(fit_row(app, cx, "camera-fit", camera.fit, sid, eid));
                    fields.push(bool_field(cx, "camera-mirror", "Mirror", camera.mirror, "Mirrored", "Normal", if camera.mirror { "Turn off" } else { "Turn on" }, sid, eid, |el, value| {
                        if let SceneElement::Camera(camera) = el {
                            camera.mirror = value;
                        }
                    }));
                    fields.push(f32_slider_field(
                        cx,
                        "camera-radius",
                        "Radius",
                        camera.radius,
                        0.0,
                        200.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::Camera(camera) = el {
                                camera.radius = v.clamp(0.0, 200.0);
                            }
                        },
                    ));
                }
                SceneElement::Display(capture) | SceneElement::Window(capture) => {
                    let is_display = matches!(element, SceneElement::Display(_));
                    let kind_label = if is_display { "Display capture" } else { "Window capture" };
                    fields.push(section(kind_label));
                    let options: Vec<(String, String)> = if is_display {
                        media_catalog
                            .desktop_displays
                            .iter()
                            .map(|display| (display.name.clone(), display.id.clone()))
                            .collect()
                    } else {
                        media_catalog
                            .desktop_windows
                            .iter()
                            .map(|window| {
                                (
                                    format!(
                                        "{} ({}×{})",
                                        window.title, window.width, window.height
                                    ),
                                    window.id.clone(),
                                )
                            })
                            .collect()
                    };
                    let display_label = if capture.source_id.is_empty() {
                        "(select a source)".to_string()
                    } else if is_display {
                        media_catalog
                            .desktop_display(&capture.source_id)
                            .map(|display| display.name.clone())
                            .unwrap_or_else(|| capture.source_id.clone())
                    } else {
                        media_catalog
                            .desktop_window(&capture.source_id)
                            .map(|window| format!("{} ({})", window.title, window.id))
                            .unwrap_or_else(|| capture.source_id.clone())
                    };
                    if options.is_empty() {
                        fields.push(components::meta(if is_display {
                            "No X11 displays detected. Start an X11 or XWayland session and refresh devices."
                        } else {
                            "No capturable windows detected. Open a window and refresh devices."
                        }));
                    } else {
                        fields.push(dynamic_choice_row(
                            app,
                            cx,
                            if is_display { "display-picker" } else { "window-picker" },
                            if is_display { "Display" } else { "Window" },
                            &display_label,
                            &options,
                            capture.source_id.clone(),
                            sid,
                            eid,
                            |el, value| match el {
                                SceneElement::Display(capture)
                                | SceneElement::Window(capture) => {
                                    capture.source_id = value;
                                    capture.source_name = None;
                                }
                                _ => {}
                            },
                        ));
                    }
                    fields.push(components::btn(
                        "capture-refresh-devices",
                        "Refresh sources",
                        BtnKind::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.refresh_media_devices();
                            cx.notify();
                        }),
                    ));
                    fields.push(string_field(
                        app,
                        cx,
                        "capture-source",
                        if is_display { "Display source id" } else { "Window source id" },
                        capture.source_id.clone(),
                        sid,
                        eid,
                        move |el, value| match el {
                            SceneElement::Display(capture) | SceneElement::Window(capture) => {
                                capture.source_id = value;
                                capture.source_name = None;
                            }
                            _ => {}
                        },
                    ));
                    if !capture.source_id.is_empty() {
                        let status_key = format!("desktop:{}", capture.source_id);
                        if let Some(status) = app.core.media_source_diagnostics(&status_key) {
                            fields.push(components::meta(format!(
                                "{} · {}×{} · {} frames · {} dropped · {} restart(s){}",
                                status.phase.label(),
                                status.width,
                                status.height,
                                status.frames_received,
                                status.frames_dropped,
                                status.restart_count,
                                status
                                    .message
                                    .as_ref()
                                    .map(|message| format!(" · {message}"))
                                    .unwrap_or_default()
                            )));
                        }
                    }
                    fields.push(fit_row(app, cx, "capture-fit", capture.fit, sid, eid));
                    fields.push(f32_slider_field(
                        cx,
                        "capture-radius",
                        "Radius",
                        capture.radius,
                        0.0,
                        200.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        move |el, v| match el {
                            SceneElement::Display(capture) | SceneElement::Window(capture) => {
                                capture.radius = v.clamp(0.0, 200.0);
                            }
                            _ => {}
                        },
                    ));
                }
                SceneElement::VideoDevice(device) => {
                    fields.push(section("Video capture device"));
                    let mut device_options: Vec<(String, String)> = vec![
                        ("Default video device".into(), String::new()),
                    ];
                    for capture in &media_catalog.cameras {
                        device_options.push((capture.name.clone(), capture.id.clone()));
                    }
                    let selected = media_catalog
                        .camera(if device.device_id.is_empty() { "" } else { &device.device_id })
                        .cloned();
                    let current_label = selected
                        .as_ref()
                        .map(|capture| capture.name.clone())
                        .unwrap_or_else(|| {
                            if device.device_id.is_empty() {
                                "System default".into()
                            } else {
                                device.device_id.clone()
                            }
                        });
                    fields.push(dynamic_choice_row(app, cx,
                        "video-device-picker",
                        "Device",
                        &current_label,
                        &device_options,
                        device.device_id.clone(),
                        sid,
                        eid,
                        |el, value| {
                            if let SceneElement::VideoDevice(device) = el {
                                device.device_id = value;
                            }
                        },
                    ));
                    let mut resolution_options: Vec<(String, (u32, u32))> =
                        vec![("Auto".into(), (0, 0))];
                    let mut fps_options: Vec<(String, u32)> = vec![("Auto".into(), 0)];
                    if let Some(capture) = &selected {
                        for (width, height) in capture.resolutions() {
                            resolution_options.push((format!("{width}×{height}"), (width, height)));
                        }
                        let rates = if device.width > 0 && device.height > 0 {
                            capture.frame_rates(device.width, device.height)
                        } else {
                            let mut all: Vec<u32> = capture
                                .formats
                                .iter()
                                .map(VideoFormat::fps_rounded)
                                .collect();
                            all.sort_unstable();
                            all.dedup();
                            all
                        };
                        for fps in rates {
                            fps_options.push((format!("{fps} fps"), fps));
                        }
                    }
                    if !resolution_options
                        .iter()
                        .any(|(_, value)| *value == (device.width, device.height))
                    {
                        resolution_options.push((
                            format!("{}×{}", device.width, device.height),
                            (device.width, device.height),
                        ));
                    }
                    if !fps_options.iter().any(|(_, value)| *value == device.fps) {
                        fps_options.push((format!("{} fps", device.fps), device.fps));
                    }
                    fields.push(dynamic_choice_row(app, cx,
                        "video-resolution",
                        "Resolution",
                        &if device.width == 0 || device.height == 0 {
                            "Auto".to_string()
                        } else {
                            format!("{}×{}", device.width, device.height)
                        },
                        &resolution_options,
                        (device.width, device.height),
                        sid,
                        eid,
                        |el, value| {
                            if let SceneElement::VideoDevice(device) = el {
                                device.width = value.0;
                                device.height = value.1;
                            }
                        },
                    ));
                    fields.push(dynamic_choice_row(app, cx,
                        "video-fps",
                        "Frame rate",
                        &if device.fps == 0 {
                            "Auto".to_string()
                        } else {
                            format!("{} fps", device.fps)
                        },
                        &fps_options,
                        device.fps,
                        sid,
                        eid,
                        |el, value| {
                            if let SceneElement::VideoDevice(device) = el {
                                device.fps = value;
                            }
                        },
                    ));
                    let status_key = format!(
                        "video:{}",
                        if device.device_id.is_empty() {
                            "default"
                        } else {
                            &device.device_id
                        }
                    );
                    if let Some(status) = app.core.media_source_diagnostics(&status_key) {
                        fields.push(components::meta(format!(
                            "Capture: {} · {}×{} · {} frames · {} dropped · {} restart(s){}",
                            status.phase.label(),
                            status.width,
                            status.height,
                            status.frames_received,
                            status.frames_dropped,
                            status.restart_count,
                            status
                                .message
                                .as_ref()
                                .map(|message| format!(" · {message}"))
                                .unwrap_or_default()
                        )));
                    }
                    fields.push(string_field(app, cx, "video-device", "Device path", device.device_id.clone(), sid, eid, |el, value| {
                        if let SceneElement::VideoDevice(device) = el {
                            device.device_id = value;
                        }
                    }));
                    fields.push(fit_row(app, cx, "video-fit", device.fit, sid, eid));
                    fields.push(bool_field(cx, "video-mirror", "Mirror", device.mirror, "Mirrored", "Normal", if device.mirror { "Turn off" } else { "Turn on" }, sid, eid, |el, value| {
                        if let SceneElement::VideoDevice(device) = el {
                            device.mirror = value;
                        }
                    }));
                    fields.push(f32_slider_field(
                        cx,
                        "video-radius",
                        "Radius",
                        device.radius,
                        0.0,
                        200.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::VideoDevice(device) = el {
                                device.radius = v.clamp(0.0, 200.0);
                            }
                        },
                    ));
                }
                SceneElement::AudioInput(input) => {
                    fields.push(section("Audio input"));
                    let mut device_options: Vec<(String, String)> =
                        vec![("Default input".into(), String::new())];
                    for device in &media_catalog.audio_inputs {
                        device_options.push((device.name.clone(), device.id.clone()));
                    }
                    let selected_label = media_catalog
                        .input_device(&input.device_id)
                        .map(|device| device.name.clone())
                        .unwrap_or_else(|| {
                            if input.device_id.is_empty() {
                                "System default".into()
                            } else {
                                input.device_id.clone()
                            }
                        });
                    fields.push(dynamic_choice_row(app, cx,
                        "audio-device-picker",
                        "Device",
                        &selected_label,
                        &device_options,
                        input.device_id.clone(),
                        sid,
                        eid,
                        |el, value| {
                            if let SceneElement::AudioInput(input) = el {
                                input.device_id = value;
                            }
                        },
                    ));
                    fields.push(bool_field(cx, "audio-muted", "Muted", input.muted, "Muted", "Live", if input.muted { "Unmute" } else { "Mute" }, sid, eid, |el, value| {
                        if let SceneElement::AudioInput(input) = el {
                            input.muted = value;
                        }
                    }));
                    fields.push(string_field(app, cx, "audio-device", "Device id", input.device_id.clone(), sid, eid, |el, value| {
                        if let SceneElement::AudioInput(input) = el {
                            input.device_id = value;
                        }
                    }));
                }
                SceneElement::Media(media) => {
                    fields.push(section("Media"));
                    let playback = app.core.media_playback_for_element(eid);
                    let status_key = format!("media:{eid}");
                    let status = app.core.media_source_status(&status_key);
                    let eid_play = eid.to_string();
                    let eid_pause = eid.to_string();
                    let eid_stop = eid.to_string();
                    let mut controls = div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.));
                    if let Some(playback) = &playback {
                        controls = controls
                            .child(components::choice(
                                format!("media-play-{eid}"),
                                "Play",
                                playback.state == broadcast_core::media::PlaybackState::Playing,
                                cx.listener(move |this, _, _, cx| {
                                    this.media_play(&eid_play);
                                    cx.notify();
                                }),
                            ))
                            .child(components::choice(
                                format!("media-pause-{eid}"),
                                "Pause",
                                playback.state == broadcast_core::media::PlaybackState::Paused,
                                cx.listener(move |this, _, _, cx| {
                                    this.media_pause(&eid_pause);
                                    cx.notify();
                                }),
                            ))
                            .child(components::choice(
                                format!("media-stop-{eid}"),
                                "Stop",
                                playback.state == broadcast_core::media::PlaybackState::Stopped,
                                cx.listener(move |this, _, _, cx| {
                                    this.media_stop(&eid_stop);
                                    cx.notify();
                                }),
                            ));
                    } else {
                        controls = controls.child(components::meta("Inactive"));
                    }
                    fields.push(field_with_action(
                        "Playback",
                        playback
                            .as_ref()
                            .map(|playback| {
                                format!(
                                    "{} · {:.1}s / {:.1}s",
                                    playback.state.label(),
                                    playback.position_ms as f32 / 1000.0,
                                    playback.duration_ms as f32 / 1000.0
                                )
                            })
                            .unwrap_or_else(|| "Inactive".into()),
                        controls.into_any_element(),
                    ));
                    if let Some(playback) = &playback {
                        let seek_eid = eid.to_string();
                        let position = playback.position_ms.to_string();
                        fields.push(forms::compact_text_field(
                            app,
                            cx,
                            "media-seek",
                            "Seek (ms)",
                            &position,
                            "0",
                            |_this, _input| {},
                            move |this, input, now| {
                                let pos = parse_i64(input, "Media position")?;
                                this.core.media_seek_element(
                                    &seek_eid,
                                    pos.max(0) as u64,
                                    now,
                                )
                            },
                        ));
                    }
                    if let Some((phase, message)) = status {
                        fields.push(components::meta(format!(
                            "{}: {}{}",
                            phase.label(),
                            media.src,
                            message
                                .map(|message| format!(" — {message}"))
                                .unwrap_or_default()
                        )));
                    }
                    fields.push(string_field(app, cx, "media-src", "Source", media.src.clone(), sid, eid, |el, value| {
                        if let SceneElement::Media(media) = el {
                            media.src = value;
                        }
                    }));
                    fields.push(bool_field(cx, "media-loop", "Loop", media.loop_playback, "Loops behind every slide", "Plays once", if media.loop_playback { "Turn off" } else { "Turn on" }, sid, eid, |el, value| {
                        if let SceneElement::Media(media) = el {
                            media.loop_playback = value;
                        }
                    }));
                    fields.push(bool_field(cx, "media-audio", "Audio", media.audio_enabled, "Sent to broadcast mix", "Silent", if media.audio_enabled { "Disable audio" } else { "Enable audio" }, sid, eid, |el, value| {
                        if let SceneElement::Media(media) = el {
                            media.audio_enabled = value;
                        }
                    }));
                    fields.push(f32_slider_field(
                        cx,
                        "media-volume",
                        "Volume",
                        media.volume,
                        0.0,
                        1.0,
                        0.05,
                        true,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::Media(media) = el {
                                media.volume = v.clamp(0.0, 1.0);
                            }
                        },
                    ));
                    fields.push(fit_row(app, cx, "media-fit", media.fit, sid, eid));
                    fields.push(f32_slider_field(
                        cx,
                        "media-radius",
                        "Radius",
                        media.radius,
                        0.0,
                        200.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::Media(media) = el {
                                media.radius = v.clamp(0.0, 200.0);
                            }
                        },
                    ));
                }
                SceneElement::Scene(source) => {
                    fields.push(section("Nested scene"));
                    let scenes = app.core.library().scenes.clone();
                    let options = scenes
                        .iter()
                        .filter(|other| other.id != sid)
                        .map(|other| (other.name.clone(), other.id.clone()))
                        .collect::<Vec<_>>();
                    let display = scenes
                        .iter()
                        .find(|other| other.id == source.scene_id)
                        .map(|other| other.name.clone())
                        .unwrap_or_else(|| {
                            if source.scene_id.is_empty() {
                                "(none)".into()
                            } else {
                                source.scene_id.clone()
                            }
                        });
                    if options.is_empty() {
                        fields.push(components::meta("No other scenes available"));
                    } else {
                        fields.push(dynamic_choice_row(
                            app,
                            cx,
                            "nested-scene",
                            "Scene",
                            &display,
                            &options,
                            source.scene_id.clone(),
                            sid,
                            eid,
                            |el, value| {
                                if let SceneElement::Scene(source) = el {
                                    source.scene_id = value;
                                }
                            },
                        ));
                    }
                    fields.push(fit_row(app, cx, "scene-fit", source.fit, sid, eid));
                }
                SceneElement::Browser(browser) => {
                    let is_ndi = element.ndi_source().is_some();
                    fields.push(section(if is_ndi { "NDI source" } else { "Browser source" }));
                    fields.push(string_field(app, cx, "browser-url", "URL", browser.url.clone(), sid, eid, |el, value| {
                        if let SceneElement::Browser(browser) = el {
                            browser.url = value;
                        }
                    }));
                    fields.push(f32_slider_field(
                        cx,
                        "browser-fps",
                        "Capture frame rate",
                        browser.frame_rate.unwrap_or(30.0),
                        1.0,
                        60.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::Browser(browser) = el {
                                browser.frame_rate = Some(v.clamp(1.0, 60.0));
                            }
                        },
                    ));
                    let mirror = browser.mirror.unwrap_or(false);
                    fields.push(bool_field(cx, "browser-mirror", "Mirror", mirror, "Mirrored", "Normal", if mirror { "Turn off" } else { "Turn on" }, sid, eid, |el, value| {
                        if let SceneElement::Browser(browser) = el {
                            browser.mirror = Some(value);
                        }
                    }));
                    fields.push(f32_slider_field(
                        cx,
                        "browser-radius",
                        "Radius",
                        browser.radius,
                        0.0,
                        200.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::Browser(browser) = el {
                                browser.radius = v.clamp(0.0, 200.0);
                            }
                        },
                    ));
                    let status_key = format!("browser:{}:{}", eid, browser.url);
                    if let Some(status) = app.core.media_source_diagnostics(&status_key) {
                        fields.push(components::meta(format!(
                            "{} · {}×{} · {:.1} fps · {} frames · {} dropped · {} restart(s){}",
                            status.phase.label(),
                            status.width,
                            status.height,
                            status.fps,
                            status.frames_received,
                            status.frames_dropped,
                            status.restart_count,
                            status
                                .message
                                .as_ref()
                                .map(|message| format!(" · {message}"))
                                .unwrap_or_default()
                        )));
                    } else if is_ndi {
                        fields.push(components::meta(
                            "NDI runtime/source status is in the Network and Diagnostics screens.",
                        ));
                    } else {
                        fields.push(components::meta(
                            "Headless Chrome/Chromium renders the page; install Chrome or set LIVEPSALM_BROWSER_BIN.",
                        ));
                    }
                    if !is_ndi {
                        fields.push(components::btn(
                            "browser-refresh-devices",
                            "Refresh devices & NDI sources",
                            BtnKind::Ghost,
                            cx.listener(|this, _, _, cx| {
                                this.refresh_media_devices();
                                cx.notify();
                            }),
                        ));
                    }
                }
                SceneElement::Presentation(presentation) => {
                    fields.push(section("Presentation"));
                    fields.push(fit_row(app, cx, "presentation-fit", presentation.fit, sid, eid));
                    fields.push(bool_field(cx, "presentation-bg", "Background", presentation.show_background, "Shown", "Transparent", if presentation.show_background { "Hide" } else { "Show" }, sid, eid, |el, value| {
                        if let SceneElement::Presentation(presentation) = el {
                            presentation.show_background = value;
                        }
                    }));
                    fields.push(f32_slider_field(
                        cx,
                        "presentation-radius",
                        "Radius",
                        presentation.radius,
                        0.0,
                        200.0,
                        1.0,
                        false,
                        sid,
                        eid,
                        |el, v| {
                            if let SceneElement::Presentation(presentation) = el {
                                presentation.radius = v.clamp(0.0, 200.0);
                            }
                        },
                    ));
                }
            }

            // --- Destructive action ---
            let sid_remove = sid.to_string();
            let eid_remove = eid.to_string();
            fields.push(components::divider());
            fields.push(
                div().flex().justify_end().child(components::btn(
                    "inspector-remove-layer",
                    "Remove layer",
                    BtnKind::Ghost,
                    cx.listener(move |this, _, _, cx| {
                        this.remove_layer(&sid_remove, &eid_remove);
                        cx.notify();
                    }),
                )).into_any_element(),
            );

            div()
                .flex()
                .flex_col()
                .gap(px(t::GAP_2))
                .w_full()
                .children(fields)
                .into_any_element()
        }
    };

    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(260.))
        .h_full()
        .bg(rgb(t::card()))
        .border_l_1()
        .border_color(rgb(t::border()))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .h(px(t::PANEL_HEADER_H))
                .px(px(t::GAP_3))
                .child(components::title("Inspector"))
                .child(components::meta(header_kind)),
        )
        .child(
            div()
                .id("editor-inspector")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(t::GAP_2))
                        .p(px(t::GAP_3))
                        .child(body),
                ),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Field builders
// ---------------------------------------------------------------------------

fn section(label: &str) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(t::GAP_2))
        .w_full()
        .pt(px(t::GAP_2))
        .child(components::field_label(label))
        .child(div().flex_1().h(px(1.)).bg(rgb(t::border())))
        .into_any_element()
}

fn number(value: f32) -> String {
    if (value.fract()).abs() < 0.0001 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

fn canvas_dimension_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    scene_id: &str,
    is_width: bool,
    value: f32,
    other: f32,
) -> AnyElement {
    let sid_change = scene_id.to_string();
    let sid_commit = scene_id.to_string();
    let label = if is_width { "Width" } else { "Height" };
    let id = if is_width {
        "scene-width"
    } else {
        "scene-height"
    };
    forms::text_field(
        app,
        cx,
        id,
        label,
        &format!("{value:.0}"),
        "",
        move |this, input| {
            if let Ok(v) = parse_f32(input, "dimension") {
                if (16.0..=8192.0).contains(&v) {
                    let (w, h) = if is_width { (v, other) } else { (other, v) };
                    this.core
                        .set_scene_canvas_size(&sid_change, w, h, this.now());
                    this.canvas_drag = None;
                }
            }
        },
        move |this, input, now| {
            let v = parse_f32(input, "dimension")?;
            if !(16.0..=8192.0).contains(&v) {
                return Err("Scene dimensions must be between 16 and 8192 pixels.".into());
            }
            let (w, h) = if is_width { (v, other) } else { (other, v) };
            if this.core.set_scene_canvas_size(&sid_commit, w, h, now) {
                this.canvas_drag = None;
                Ok(())
            } else {
                Err("Scene dimensions must be between 16 and 8192 pixels.".into())
            }
        },
    )
}

fn field_with_action(
    label: &str,
    value: impl Into<SharedString>,
    action: AnyElement,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(t::GAP_2))
        .min_h(px(26.))
        .min_w_0()
        .child(components::field_label(label))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .text_size(px(t::TEXT_SM))
                .text_color(rgb(t::fg()))
                .text_ellipsis()
                .child(value.into()),
        )
        .child(action)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn f32_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: f32,
    scene_id: &str,
    element_id: &str,
    apply: fn(&mut SceneElement, f32),
) -> AnyElement {
    let initial = number(value);
    let sid_change = scene_id.to_string();
    let eid_change = element_id.to_string();
    let sid_commit = scene_id.to_string();
    let eid_commit = element_id.to_string();
    let parse_change = label.to_string();
    let parse_commit = label.to_string();
    forms::compact_text_field(
        app,
        cx,
        id,
        label,
        &initial,
        "",
        move |this, input| {
            if let Ok(v) = parse_f32(input, &parse_change) {
                this.core.update_element(
                    &sid_change,
                    &eid_change,
                    move |el| apply(el, v),
                    this.now(),
                );
            }
        },
        move |this, input, now| {
            let v = parse_f32(input, &parse_commit)?;
            if this
                .core
                .update_element(&sid_commit, &eid_commit, move |el| apply(el, v), now)
            {
                Ok(())
            } else {
                Err("That layer no longer exists.".into())
            }
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn f32_slider_field(
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    percent: bool,
    scene_id: &str,
    element_id: &str,
    apply: fn(&mut SceneElement, f32),
) -> AnyElement {
    let sid = scene_id.to_string();
    let eid = element_id.to_string();
    let display = if percent {
        format!("{:.0}%", value * 100.0)
    } else {
        number(value)
    };
    forms::slider_field(
        cx,
        id,
        label,
        value,
        min,
        max,
        step,
        display,
        250.0,
        move |this, v| {
            this.core
                .update_element(&sid, &eid, move |el| apply(el, v), this.now());
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn u32_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: u32,
    scene_id: &str,
    element_id: &str,
    apply: fn(&mut SceneElement, u32),
) -> AnyElement {
    let initial = value.to_string();
    let sid_change = scene_id.to_string();
    let eid_change = element_id.to_string();
    let sid_commit = scene_id.to_string();
    let eid_commit = element_id.to_string();
    let parse_change = label.to_string();
    let parse_commit = label.to_string();
    forms::compact_text_field(
        app,
        cx,
        id,
        label,
        &initial,
        "",
        move |this, input| {
            if let Ok(v) = parse_u32(input, &parse_change) {
                this.core.update_element(
                    &sid_change,
                    &eid_change,
                    move |el| apply(el, v),
                    this.now(),
                );
            }
        },
        move |this, input, now| {
            let v = parse_u32(input, &parse_commit)?;
            if this
                .core
                .update_element(&sid_commit, &eid_commit, move |el| apply(el, v), now)
            {
                Ok(())
            } else {
                Err("That layer no longer exists.".into())
            }
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn string_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: String,
    scene_id: &str,
    element_id: &str,
    apply: fn(&mut SceneElement, String),
) -> AnyElement {
    let sid_change = scene_id.to_string();
    let eid_change = element_id.to_string();
    let sid_commit = scene_id.to_string();
    let eid_commit = element_id.to_string();
    forms::compact_text_field(
        app,
        cx,
        id,
        label,
        &value,
        "",
        move |this, input| {
            let value = input.to_string();
            this.core.update_element(
                &sid_change,
                &eid_change,
                move |el| apply(el, value),
                this.now(),
            );
        },
        move |this, input, now| {
            let value = input.to_string();
            if this
                .core
                .update_element(&sid_commit, &eid_commit, move |el| apply(el, value), now)
            {
                Ok(())
            } else {
                Err("That layer no longer exists.".into())
            }
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn bool_field(
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: bool,
    _on_text: &str,
    _off_text: &str,
    _action_label: &str,
    scene_id: &str,
    element_id: &str,
    apply: fn(&mut SceneElement, bool),
) -> AnyElement {
    let sid = scene_id.to_string();
    let eid = element_id.to_string();
    forms::switch_field(
        cx,
        &format!("{id}-toggle"),
        label,
        value,
        None,
        move |this, new_value| {
            this.core
                .update_element(&sid, &eid, move |el| apply(el, new_value), this.now());
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn choice_row<T: Copy + PartialEq + 'static>(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value_text: &str,
    options: &[(&str, T)],
    selected: T,
    scene_id: &str,
    element_id: &str,
    apply: fn(&mut SceneElement, T),
) -> AnyElement {
    let option_values = options
        .iter()
        .map(|(option_label, value)| ((*option_label).to_string(), *value))
        .collect::<Vec<_>>();
    let sid = scene_id.to_string();
    let eid = element_id.to_string();
    forms::select_field(
        app,
        cx,
        id,
        label,
        value_text.to_string(),
        option_values,
        selected,
        move |this, value| {
            this.core
                .update_element(&sid, &eid, move |el| apply(el, value), this.now());
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn dynamic_choice_row<T: Clone + PartialEq + 'static>(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value_text: &str,
    options: &[(String, T)],
    selected: T,
    scene_id: &str,
    element_id: &str,
    apply: fn(&mut SceneElement, T),
) -> AnyElement {
    let sid = scene_id.to_string();
    let eid = element_id.to_string();
    forms::select_field(
        app,
        cx,
        id,
        label,
        value_text.to_string(),
        options.to_vec(),
        selected,
        move |this, value| {
            this.core
                .update_element(&sid, &eid, move |el| apply(el, value), this.now());
        },
    )
}

fn fit_row(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    fit: Fit,
    scene_id: &str,
    element_id: &str,
) -> AnyElement {
    let options = [("Contain", Fit::Contain), ("Cover", Fit::Cover)];
    let label = match fit {
        Fit::Contain => "Contain",
        Fit::Cover => "Cover",
    };
    let label = label.to_string();
    choice_row(
        app,
        cx,
        id,
        "Fit",
        &label,
        &options,
        fit,
        scene_id,
        element_id,
        |el, value| match el {
            SceneElement::Image(image) => image.fit = value,
            SceneElement::Camera(camera) => camera.fit = value,
            SceneElement::Display(capture) | SceneElement::Window(capture) => capture.fit = value,
            SceneElement::VideoDevice(device) => device.fit = value,
            SceneElement::Media(media) => media.fit = value,
            SceneElement::Scene(source) => source.fit = value,
            SceneElement::Presentation(presentation) => presentation.fit = value,
            _ => {}
        },
    )
}

// Type-specific apply functions kept as plain `fn` pointers because closure
// listeners are `Fn` and must be callable more than once.
fn on_off(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

fn set_frame_x(el: &mut SceneElement, value: f32) {
    el.frame_mut().x = value;
}

fn set_frame_y(el: &mut SceneElement, value: f32) {
    el.frame_mut().y = value;
}

fn set_frame_w(el: &mut SceneElement, value: f32) {
    el.frame_mut().width = value.clamp(0.0, 10_000.0);
}

fn set_frame_h(el: &mut SceneElement, value: f32) {
    el.frame_mut().height = value.clamp(0.0, 10_000.0);
}

fn crop_left(el: &mut SceneElement, value: f32) {
    let mut crop = el.base().crop.clone().unwrap_or_default();
    crop.left = value.clamp(0.0, 0.45);
    el.base_mut().crop = Some(crop.clamped());
}

fn crop_top(el: &mut SceneElement, value: f32) {
    let mut crop = el.base().crop.clone().unwrap_or_default();
    crop.top = value.clamp(0.0, 0.45);
    el.base_mut().crop = Some(crop.clamped());
}

fn crop_right(el: &mut SceneElement, value: f32) {
    let mut crop = el.base().crop.clone().unwrap_or_default();
    crop.right = value.clamp(0.0, 0.45);
    el.base_mut().crop = Some(crop.clamped());
}

fn crop_bottom(el: &mut SceneElement, value: f32) {
    let mut crop = el.base().crop.clone().unwrap_or_default();
    crop.bottom = value.clamp(0.0, 0.45);
    el.base_mut().crop = Some(crop.clamped());
}

fn set_animation_preset(el: &mut SceneElement, preset: AnimationPreset) {
    let mut anim = el.base().animation.clone().unwrap_or_default();
    anim.preset = preset;
    el.base_mut().animation = Some(anim);
}

/// Keep the unused `SceneFrame` import meaningful: the test suite and docs
/// reference it when describing editor frames.
#[allow(dead_code)]
fn _frame_type_anchor(_frame: &SceneFrame) {}
