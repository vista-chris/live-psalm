//! Native presentation editor matching the legacy object-based editor.
//!
//! The editor keeps its durable document authoritative in `content` through
//! typed `PresentationEdit` commands. Local view state (slide selection,
//! inspector fields, export path, layout choice) is transient UI state.

use std::rc::Rc;

use app_commands::{ContentAction, PresentationEdit};
use app_state::AppSnapshot;
use content::slide_settings::TextTransform;
use content::{
    Background, BorderStyle, Bounds, Color, ContentReadModel, Element, ElementAlignment,
    ElementKind, HorizontalAlign, ImageEffectsPatch, ImageFit, PRESENTATION_LAYOUTS,
    Presentation, ShadowStyle, ShapeKind, ShapePatch,
    TextShadow, TextStylePatch, Transition, TransitionKind, VerticalAlign, VideoEffectsPatch,
};
use gpui::{AnyElement, Context, ObjectFit, div, img, prelude::*, px, rgb, rgba};

use crate::app::BroadcastApp;
use crate::ui::components::{self, BtnKind, Tone};
use crate::ui::forms;
use crate::ui::phase3;
use crate::ui::theme as t;

fn meta_text(text: impl Into<gpui::SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(t::TEXT_XS))
        .text_color(rgb(t::muted_fg()))
        .child(text.into())
        .into_any_element()
}

fn body_text(text: impl Into<gpui::SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(t::TEXT_SM))
        .font_weight(t::WEIGHT_MEDIUM)
        .text_color(rgb(t::fg()))
        .child(text.into())
        .into_any_element()
}

fn mini_btn(
    id: impl Into<String>,
    label: impl Into<gpui::SharedString>,
    kind: BtnKind,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label: gpui::SharedString = label.into();
    let base = div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(22.))
        .px(px(6.))
        .rounded(px(4.))
        .text_size(px(9.5))
        .font_weight(t::WEIGHT_MEDIUM)
        .cursor_pointer()
        .child(label);
    let styled = match kind {
        BtnKind::Primary => base.bg(rgb(t::primary())).text_color(rgb(t::primary_fg())),
        BtnKind::Secondary => base
            .bg(rgb(t::card_raised()))
            .text_color(rgb(t::fg()))
            .border_1()
            .border_color(rgb(t::border_strong()))
            .hover(|s| s.bg(rgb(t::accent()))),
        BtnKind::Ghost => base.text_color(rgb(t::muted_fg())).hover(|s| {
            s.bg(rgb(t::accent())).text_color(rgb(t::fg()))
        }),
        BtnKind::Live => base.bg(rgb(t::live())).text_color(rgb(0xffffff)),
    };
    styled.on_click(on_click).into_any_element()
}

fn section_label(title: &str) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .w_full()
        .pt(px(4.))
        .child(
            div()
                .text_size(px(t::TEXT_2XS))
                .font_weight(t::WEIGHT_SEMIBOLD)
                .text_color(rgb(t::muted_fg()))
                .child(title.to_uppercase()),
        )
        .child(div().flex_1().h(px(1.)).bg(rgb(t::border())))
        .into_any_element()
}

fn compact_switch_row(
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    checked: bool,
    on_toggle: impl Fn(&mut BroadcastApp, bool) + 'static,
) -> AnyElement {
    let toggle: Rc<dyn Fn(&mut BroadcastApp, bool)> = Rc::new(on_toggle);
    let next = !checked;
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .w_full()
        .child(
            div()
                .text_size(px(t::TEXT_XS))
                .font_weight(t::WEIGHT_MEDIUM)
                .text_color(rgb(t::fg()))
                .child(label.to_owned()),
        )
        .child(components::switch(
            format!("pe-switch-{id}"),
            checked,
            false,
            cx.listener(move |this, _, _, cx| {
                toggle(this, next);
                cx.notify();
            }),
        ))
        .into_any_element()
}

fn color_input(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: &str,
    on_color: impl Fn(&mut BroadcastApp, Color) + 'static,
) -> AnyElement {
    let on_color: Rc<dyn Fn(&mut BroadcastApp, Color)> = Rc::new(on_color);
    forms::text_field(
        app,
        cx,
        id,
        label,
        value,
        "#RRGGBB",
        |_, _| {},
        move |this, value, _| {
            let color = Color::from_hex(value).map_err(|error| error.to_string())?;
            on_color(this, color);
            Ok(())
        },
    )
}

fn number_input(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: &str,
    placeholder: &str,
    on_number: impl Fn(&mut BroadcastApp, f32) -> Result<(), String> + 'static,
) -> AnyElement {
    let on_number: Rc<dyn Fn(&mut BroadcastApp, f32) -> Result<(), String>> = Rc::new(on_number);
    let label_owned = label.to_owned();
    forms::text_field(
        app,
        cx,
        id,
        label,
        value,
        placeholder,
        |_, _| {},
        move |this, value, _| {
            let number = value
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|number| number.is_finite())
                .ok_or_else(|| format!("Enter a number for {label_owned}."))?;
            on_number(this, number)
        },
    )
}

fn editor_document(content: &ContentReadModel) -> Option<(Presentation, content::Theme)> {
    let presentation = content
        .editor
        .presentation_id
        .as_deref()
        .and_then(|id| content.presentations.iter().find(|presentation| presentation.id == id))
        .or_else(|| content.runtime.preview_presentation())?
        .clone();
    let theme = content
        .themes
        .iter()
        .find(|theme| theme.id == presentation.theme_id)
        .cloned()
        .unwrap_or_else(|| content.runtime.preview_theme().clone());
    Some((presentation, theme))
}

fn live_element(app: &BroadcastApp) -> Option<(String, Element)> {
    let content = &app.services.as_ref()?.snapshot().content;
    let (presentation, _) = editor_document(content)?;
    let slide_id = content.editor.active_slide_id.as_deref()?;
    let slide = presentation.slide(slide_id)?;
    let selected = content.editor.selected_element_ids.first()?;
    slide
        .elements
        .iter()
        .find(|element| &element.id == selected)
        .cloned()
        .map(|element| (slide.id.clone(), element))
}

fn parse_fit(value: &str) -> ImageFit {
    match value {
        "Contain" => ImageFit::Contain,
        "Stretch" => ImageFit::Stretch,
        _ => ImageFit::Cover,
    }
}

fn fit_label(fit: ImageFit) -> &'static str {
    match fit {
        ImageFit::Contain => "Contain",
        ImageFit::Stretch => "Stretch",
        ImageFit::Cover => "Cover",
    }
}

fn parse_align(value: &str) -> HorizontalAlign {
    match value {
        "Left" => HorizontalAlign::Left,
        "Right" => HorizontalAlign::Right,
        "Justify" => HorizontalAlign::Justify,
        _ => HorizontalAlign::Center,
    }
}

fn align_label(align: HorizontalAlign) -> &'static str {
    match align {
        HorizontalAlign::Left => "Left",
        HorizontalAlign::Center => "Center",
        HorizontalAlign::Right => "Right",
        HorizontalAlign::Justify => "Justify",
    }
}

fn parse_valign(value: &str) -> VerticalAlign {
    match value {
        "Top" => VerticalAlign::Top,
        "Bottom" => VerticalAlign::Bottom,
        _ => VerticalAlign::Middle,
    }
}

fn valign_label(value: VerticalAlign) -> &'static str {
    match value {
        VerticalAlign::Top => "Top",
        VerticalAlign::Middle => "Middle",
        VerticalAlign::Bottom => "Bottom",
    }
}

fn parse_transform(value: &str) -> TextTransform {
    match value {
        "Uppercase" => TextTransform::Uppercase,
        "Lowercase" => TextTransform::Lowercase,
        "Capitalize" => TextTransform::Capitalize,
        _ => TextTransform::None,
    }
}

fn transform_label(value: TextTransform) -> &'static str {
    match value {
        TextTransform::None => "As typed",
        TextTransform::Uppercase => "UPPERCASE",
        TextTransform::Lowercase => "lowercase",
        TextTransform::Capitalize => "Capitalize",
    }
}

fn parse_shape(value: &str) -> ShapeKind {
    ShapeKind::parse(value).unwrap_or(ShapeKind::Rect)
}

fn element_kind_label(element: &Element) -> &'static str {
    match element.kind {
        ElementKind::Text(_) => "Text",
        ElementKind::Image(_) => "Image",
        ElementKind::Shape(_) => "Shape",
        ElementKind::Video(_) => "Video",
    }
}

/// Render the full presentation editor modal.
pub fn render(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    snapshot: &AppSnapshot,
) -> AnyElement {
    let content = &snapshot.content;
    let Some((presentation, theme)) = editor_document(content) else {
        return phase3::modal_overlay(
            app,
            cx,
            "presentation-editor",
            "Presentation editor",
            "No presentation open.",
            520.0,
            |app| app.phase3.presentation_editor_open = false,
            div()
                .child(meta_text(
                    "Open a presentation from the Slides library first.",
                ))
                .into_any_element(),
            None,
        );
    };
    let active_slide_id = content
        .editor
        .active_slide_id
        .clone()
        .or_else(|| content.runtime.preview_state().slide_id.clone());
    let active_index = active_slide_id
        .as_deref()
        .and_then(|id| presentation.slide_index(id))
        .unwrap_or(0);
    let active_slide = presentation.slides.get(active_index).cloned();
    let slide_count = presentation.slides.len();
    let selected_ids = content.editor.selected_element_ids.clone();
    let preview_slide_id = content.runtime.preview_state().slide_id.clone();

    // ---- Left: slide navigator + layout ---------------------------------
    let mut slide_rows = Vec::new();
    for (index, slide) in presentation.slides.iter().enumerate() {
        let selected = index == active_index;
        let id = slide.id.clone();
        slide_rows.push(
            div()
                .id(format!("editor-slide-row-{}", slide.id))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .w_full()
                .px(px(6.))
                .py(px(5.))
                .rounded(px(4.))
                .cursor_pointer()
                .when(selected, |el| el.bg(rgb(t::accent())))
                .hover(|s| s.bg(rgb(t::accent_hover())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::SelectSlide {
                            slide_id: id.clone(),
                            additive: false,
                        },
                    });
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(18.))
                        .text_size(px(t::TEXT_2XS))
                        .text_color(rgb(t::muted_fg()))
                        .child(format!("{}", index + 1)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(t::TEXT_XS))
                        .text_color(rgb(t::fg()))
                        .child(slide.name.clone()),
                )
                .when(slide.hidden, |el| {
                    el.child(components::badge("Hidden", Tone::Neutral))
                })
                .into_any_element(),
        );
    }
    let layout_options = PRESENTATION_LAYOUTS
        .iter()
        .map(|layout| (layout.name.to_owned(), layout.id.to_owned()))
        .collect::<Vec<_>>();
    let layout_selected = app.phase3.presentation_layout_id.clone();
    let layout_display = PRESENTATION_LAYOUTS
        .iter()
        .find(|layout| layout.id == layout_selected)
        .map(|layout| layout.name.to_owned())
        .unwrap_or_else(|| "Title and content".to_owned());
    let layout_select = forms::compact_select_field(
        app,
        cx,
        "editor-layout",
        layout_display,
        layout_options,
        layout_selected,
        |this, layout_id| {
            this.phase3.presentation_layout_id = layout_id;
        },
    );
    let layout_replace = app.phase3.presentation_layout_replace;
    let layout_replace_row = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .w_full()
        .child(meta_text("Replace existing elements"))
        .child(components::switch(
            "editor-layout-replace",
            layout_replace,
            false,
            cx.listener(|this, _, _, cx| {
                this.phase3.presentation_layout_replace = !this.phase3.presentation_layout_replace;
                cx.notify();
            }),
        ));
    let left = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .w(px(190.))
        .flex_none()
        .child(section_label(&format!("Slides · {slide_count}")))
        .child(
            div()
                .id("editor-slide-list")
                .flex()
                .flex_col()
                .gap(px(2.))
                .max_h(px(360.))
                .min_h(px(120.))
                .overflow_y_scroll()
                .children(slide_rows),
        )
        .child(components::btn(
            "editor-add-slide",
            "Add slide",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::AddSlide,
                });
                cx.notify();
            }),
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .child(mini_btn(
                    "editor-duplicate-slide",
                    "Duplicate",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::DuplicateSelectedSlides,
                        });
                        cx.notify();
                    }),
                ))
                .child(mini_btn(
                    "editor-delete-slide",
                    "Delete",
                    BtnKind::Ghost,
                    cx.listener(|this, _, _, cx| {
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::DeleteSelectedSlides,
                        });
                        cx.notify();
                    }),
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .child(mini_btn(
                    "editor-slide-up",
                    "Move up",
                    BtnKind::Ghost,
                    {
                        let move_id = (active_index > 0)
                            .then(|| presentation.slides.get(active_index).map(|slide| slide.id.clone()))
                            .flatten();
                        cx.listener(move |this, _, _, cx| {
                            if let Some(slide_id) = move_id.clone() {
                                this.dispatch_content(ContentAction::EditPresentation {
                                    edit: PresentationEdit::MoveSlide {
                                        slide_id,
                                        new_index: active_index - 1,
                                    },
                                });
                            }
                            cx.notify();
                        })
                    },
                ))
                .child(mini_btn(
                    "editor-slide-down",
                    "Move down",
                    BtnKind::Ghost,
                    {
                        let move_id = (active_index + 1 < slide_count)
                            .then(|| presentation.slides.get(active_index).map(|slide| slide.id.clone()))
                            .flatten();
                        cx.listener(move |this, _, _, cx| {
                            if let Some(slide_id) = move_id.clone() {
                                this.dispatch_content(ContentAction::EditPresentation {
                                    edit: PresentationEdit::MoveSlide {
                                        slide_id,
                                        new_index: active_index + 1,
                                    },
                                });
                            }
                            cx.notify();
                        })
                    },
                )),
        )
        .child(section_label("Apply layout"))
        .child(layout_select)
        .child(layout_replace_row)
        .child(components::btn(
            "editor-apply-layout",
            "Apply layout",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                let layout_id = this.phase3.presentation_layout_id.clone();
                let replace = this.phase3.presentation_layout_replace;
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::ApplyLayout {
                        layout_id,
                        replace,
                    },
                });
                cx.notify();
            }),
        ));

    // ---- Right: inspector -------------------------------------------------
    let mut right = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .w(px(335.))
        .flex_none()
        .id("editor-inspector")
        .max_h(px(620.))
        .overflow_y_scroll();
    right = right
        .child(section_label("Presentation"))
        .child(forms::text_field(
            app,
            cx,
            "editor-deck-title",
            "Presentation title",
            &presentation.metadata.title,
            "Title",
            |_, _| {},
            {
                let metadata = presentation.metadata.clone();
                move |this, value, _| {
                    let title = value.trim();
                    if title.is_empty() {
                        return Err("Presentation title cannot be empty.".to_owned());
                    }
                    let mut metadata = metadata.clone();
                    metadata.title = title.to_owned();
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::SetMetadata { metadata },
                    });
                    Ok(())
                }
            },
        ));
    if let Some(slide) = active_slide.as_ref() {
        let slide_id = slide.id.clone();
        right = right
            .child(section_label("Slide"))
            .child(forms::text_field(
                app,
                cx,
                "editor-slide-name",
                "Slide name",
                &slide.name,
                "Slide name",
                |_, _| {},
                {
                    let slide_id = slide_id.clone();
                    move |this, value, _| {
                        if value.trim().is_empty() {
                            return Err("Slide name cannot be empty.".to_owned());
                        }
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetSlideName {
                                slide_id: slide_id.clone(),
                                name: value.trim().to_owned(),
                            },
                        });
                        Ok(())
                    }
                },
            ))
            .child(forms::textarea_field(
                app,
                cx,
                "editor-slide-notes",
                "Speaker notes",
                &slide.notes,
                "Notes for the presenter",
                |_, _| {},
                {
                    let slide_id = slide_id.clone();
                    move |this, value, _| {
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetSlideNotes {
                                slide_id: slide_id.clone(),
                                notes: value.to_owned(),
                            },
                        });
                        Ok(())
                    }
                },
            ))
            .child(compact_switch_row(
                cx,
                "slide-hidden",
                "Hide slide",
                slide.hidden,
                {
                    let slide_id = slide_id.clone();
                    move |this, value| {
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetSlideHidden {
                                slide_id: slide_id.clone(),
                                hidden: value,
                            },
                        });
                    }
                },
            ))
            .child(number_input(
                app,
                cx,
                "editor-slide-auto",
                "Auto-advance seconds (0 = manual)",
                &slide.auto_advance_seconds.to_string(),
                "0",
                {
                    let slide_id = slide_id.clone();
                    move |this, seconds| {
                        if !seconds.is_finite() || seconds < 0.0 || seconds > 3600.0 {
                            return Err("Auto-advance must be 0–3600 seconds.".to_owned());
                        }
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetSlideAutoAdvance {
                                slide_id: slide_id.clone(),
                                seconds: seconds.round() as u16,
                            },
                        });
                        Ok(())
                    }
                },
            ));
        let transition_options = vec![
            ("Cut".to_owned(), TransitionKind::None),
            ("Fade".to_owned(), TransitionKind::Fade),
            ("Dissolve".to_owned(), TransitionKind::Dissolve),
            ("Slide left".to_owned(), TransitionKind::SlideLeft),
            ("Slide right".to_owned(), TransitionKind::SlideRight),
            ("Slide up".to_owned(), TransitionKind::SlideUp),
            ("Slide down".to_owned(), TransitionKind::SlideDown),
        ];
        let transition_kind = slide.transition.kind;
        let transition_ms = slide.transition.duration_ms;
        right = right.child(forms::compact_select_field(
            app,
            cx,
            "editor-slide-transition",
            transition_kind.label().to_owned(),
            transition_options,
            transition_kind,
            {
                let slide_id = slide_id.clone();
                move |this, kind| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::SetSlideTransition {
                            slide_id: slide_id.clone(),
                            transition: Transition {
                                kind,
                                duration_ms: transition_ms,
                            },
                        },
                    });
                }
            },
        ));
        right = right.child(number_input(
            app,
            cx,
            "editor-slide-transition-ms",
            "Transition (ms)",
            &transition_ms.to_string(),
            "400",
            {
                let slide_id = slide_id.clone();
                move |this, ms| {
                    if !ms.is_finite() || ms < 0.0 || ms > 10_000.0 {
                        return Err("Transition duration must be 0–10000 ms.".to_owned());
                    }
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::SetSlideTransition {
                            slide_id: slide_id.clone(),
                            transition: Transition {
                                kind: transition_kind,
                                duration_ms: ms.round() as u16,
                            },
                        },
                    });
                    Ok(())
                }
            },
        ));

        // Background editor.
        let bg_kind = match &slide.background {
            Background::Theme => "Theme",
            Background::Solid { .. } => "Solid",
            Background::Gradient { .. } => "Gradient",
            Background::Image { .. } => "Image",
        };
        let bg_target_slide = slide_id.clone();
        let bg_current = slide.background.clone();
        right = right
            .child(section_label("Background"))
            .child(forms::compact_select_field(
                app,
                cx,
                "editor-slide-bg-kind",
                bg_kind.to_owned(),
                vec![
                    ("Theme".to_owned(), "Theme".to_owned()),
                    ("Solid".to_owned(), "Solid".to_owned()),
                    ("Gradient".to_owned(), "Gradient".to_owned()),
                    ("Image".to_owned(), "Image".to_owned()),
                ],
                bg_kind.to_owned(),
                move |this, kind| {
                    let background = match kind.as_str() {
                        "Theme" => Background::Theme,
                        "Solid" => Background::Solid {
                            color: match &bg_current {
                                Background::Solid { color } => *color,
                                _ => Color::rgb(11, 17, 32),
                            },
                        },
                        "Gradient" => Background::Gradient {
                            start: Color::rgb(15, 23, 42),
                            end: Color::rgb(2, 6, 23),
                            angle_degrees: 135.0,
                        },
                        _ => Background::Image {
                            source: String::new(),
                            fit: ImageFit::Cover,
                            overlay: Some(Color::rgba(0, 0, 0, 80)),
                        },
                    };
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::SetSlideBackground {
                            slide_id: bg_target_slide.clone(),
                            background,
                        },
                    });
                },
            ));
        match slide.background.clone() {
            Background::Theme => {
                right = right.child(meta_text("Uses the theme background."));
            }
            Background::Solid { color } => {
                let slide_id_bg = slide_id.clone();
                right = right.child(color_input(
                    app,
                    cx,
                    "editor-slide-bg-color",
                    "Solid colour",
                    &color.to_hex(),
                    move |this, color| {
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetSlideBackground {
                                slide_id: slide_id_bg.clone(),
                                background: Background::Solid { color },
                            },
                        });
                    },
                ));
            }
            Background::Gradient {
                start,
                end,
                angle_degrees,
            } => {
                let make_bg = move |start: Color, end: Color, angle: f32| Background::Gradient {
                    start,
                    end,
                    angle_degrees: angle,
                };
                right = right
                    .child(color_input(
                        app,
                        cx,
                        "editor-slide-bg-start",
                        "Gradient start",
                        &start.to_hex(),
                        {
                            let slide_id = slide_id.clone();
                            move |this, value| {
                                this.dispatch_content(ContentAction::EditPresentation {
                                    edit: PresentationEdit::SetSlideBackground {
                                        slide_id: slide_id.clone(),
                                        background: make_bg(value, end, angle_degrees),
                                    },
                                });
                            }
                        },
                    ))
                    .child(color_input(
                        app,
                        cx,
                        "editor-slide-bg-end",
                        "Gradient end",
                        &end.to_hex(),
                        {
                            let slide_id = slide_id.clone();
                            move |this, value| {
                                this.dispatch_content(ContentAction::EditPresentation {
                                    edit: PresentationEdit::SetSlideBackground {
                                        slide_id: slide_id.clone(),
                                        background: make_bg(start, value, angle_degrees),
                                    },
                                });
                            }
                        },
                    ))
                    .child(number_input(
                        app,
                        cx,
                        "editor-slide-bg-angle",
                        "Gradient angle",
                        &angle_degrees.to_string(),
                        "135",
                        {
                            let slide_id = slide_id.clone();
                            move |this, angle| {
                                this.dispatch_content(ContentAction::EditPresentation {
                                    edit: PresentationEdit::SetSlideBackground {
                                        slide_id: slide_id.clone(),
                                        background: make_bg(start, end, angle),
                                    },
                                });
                                Ok(())
                            }
                        },
                    ));
            }
            Background::Image { source, fit, overlay } => {
                let slide_id_bg = slide_id.clone();
                right = right.child(forms::text_field(
                    app,
                    cx,
                    "editor-slide-bg-image",
                    "Background image path",
                    &source,
                    "media/background.jpg",
                    |_, _| {},
                    move |this, value, _| {
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetSlideBackground {
                                slide_id: slide_id_bg.clone(),
                                background: Background::Image {
                                    source: value.trim().to_owned(),
                                    fit,
                                    overlay,
                                },
                            },
                        });
                        Ok(())
                    },
                ));
                let slide_id_bg = slide_id.clone();
                right = right.child(forms::compact_select_field(
                    app,
                    cx,
                    "editor-slide-bg-fit",
                    fit_label(fit).to_owned(),
                    vec![
                        ("Cover".to_owned(), "Cover".to_owned()),
                        ("Contain".to_owned(), "Contain".to_owned()),
                        ("Stretch".to_owned(), "Stretch".to_owned()),
                    ],
                    fit_label(fit).to_owned(),
                    move |this, value| {
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetSlideBackground {
                                slide_id: slide_id_bg.clone(),
                                background: Background::Image {
                                    source: source.clone(),
                                    fit: parse_fit(&value),
                                    overlay,
                                },
                            },
                        });
                    },
                ));
            }
        }

        // Layers list.
        right = right.child(section_label(&format!(
            "Layers · {}",
            slide.elements.len()
        )));
        let mut layers = Vec::new();
        for (index, element) in slide.elements.iter().enumerate().rev() {
            let is_selected = selected_ids.contains(&element.id);
            let id_click = element.id.clone();
            let id_vis = element.id.clone();
            let id_lock = element.id.clone();
            let id_up = element.id.clone();
            let id_down = element.id.clone();
            let id_delete = element.id.clone();
            let visible = element.visible;
            let locked = element.locked;
            let can_up = index + 1 < slide.elements.len();
            let can_down = index > 0;
            layers.push(
                div()
                    .id(format!("editor-layer-{}", element.id))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(3.))
                    .w_full()
                    .px(px(4.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .when(is_selected, |el| el.bg(rgb(t::accent())))
                    .hover(|s| s.bg(rgb(t::accent_hover())))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SelectElement {
                                element_id: id_click.clone(),
                                additive: event.modifiers().shift,
                            },
                        });
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(t::TEXT_XS))
                            .text_color(rgb(t::fg()))
                            .child(format!(
                                "{} · {}",
                                element.name,
                                element_kind_label(element)
                            )),
                    )
                    .when(element.group_id.is_some(), |el| {
                        el.child(components::badge("G", Tone::Neutral))
                    })
                    .child(mini_btn(
                        format!("editor-layer-eye-{}", element.id),
                        if visible { "👁" } else { "–" },
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::SetElementVisible {
                                    element_id: id_vis.clone(),
                                    visible: !visible,
                                },
                            });
                            cx.notify();
                        }),
                    ))
                    .child(mini_btn(
                        format!("editor-layer-lock-{}", element.id),
                        if locked { "L" } else { "U" },
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::SetElementLocked {
                                    element_id: id_lock.clone(),
                                    locked: !locked,
                                },
                            });
                            cx.notify();
                        }),
                    ))
                    .when(can_up, |el| {
                        el.child(mini_btn(
                            format!("editor-layer-up-{}", element.id),
                            "↑",
                            BtnKind::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.dispatch_content(ContentAction::EditPresentation {
                                    edit: PresentationEdit::ReorderElement {
                                        element_id: id_up.clone(),
                                        new_index: index + 1,
                                    },
                                });
                                cx.notify();
                            }),
                        ))
                    })
                    .when(can_down, |el| {
                        el.child(mini_btn(
                            format!("editor-layer-down-{}", element.id),
                            "↓",
                            BtnKind::Ghost,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.dispatch_content(ContentAction::EditPresentation {
                                    edit: PresentationEdit::ReorderElement {
                                        element_id: id_down.clone(),
                                        new_index: index - 1,
                                    },
                                });
                                cx.notify();
                            }),
                        ))
                    })
                    .child(mini_btn(
                        format!("editor-layer-delete-{}", element.id),
                        "×",
                        BtnKind::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::SelectElement {
                                    element_id: id_delete.clone(),
                                    additive: false,
                                },
                            });
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::DeleteSelectedElements,
                            });
                            cx.notify();
                        }),
                    )),
            );
        }
        right = right.child(div().flex().flex_col().gap(px(1.)).children(layers));

        // Selected element inspector.
        if selected_ids.len() == 1
            && let Some(element) = slide
                .elements
                .iter()
                .find(|element| element.id == selected_ids[0])
        {
            right = right
                .child(section_label(&format!(
                    "Element · {}",
                    element_kind_label(element)
                )))
                .child(forms::text_field(
                    app,
                    cx,
                    "editor-element-name",
                    "Layer name",
                    &element.name,
                    "Layer name",
                    |_, _| {},
                    {
                        let element_id = element.id.clone();
                        move |this, value, _| {
                            let name = value.trim();
                            if name.is_empty() {
                                return Err("Layer name cannot be empty.".to_owned());
                            }
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::SetElementName {
                                    element_id: element_id.clone(),
                                    name: name.to_owned(),
                                },
                            });
                            Ok(())
                        }
                    },
                ));
            let bounds = element.bounds;
            let element_id = element.id.clone();
            let x_field = number_input(
                app,
                cx,
                "editor-element-x",
                "X",
                &bounds.x.to_string(),
                "0",
                {
                    let element_id = element_id.clone();
                    move |this, value| {
                        let Some((_, live)) = live_element(this) else {
                            return Ok(());
                        };
                        let mut bounds = live.bounds;
                        bounds.x = value;
                        bounds.validate("element").map_err(|e| e.to_string())?;
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetElementTransform {
                                element_id: element_id.clone(),
                                bounds: Some(bounds),
                                rotation_degrees: None,
                                opacity: None,
                            },
                        });
                        Ok(())
                    }
                },
            );
            let y_field = number_input(
                app,
                cx,
                "editor-element-y",
                "Y",
                &bounds.y.to_string(),
                "0",
                {
                    let element_id = element_id.clone();
                    move |this, value| {
                        let Some((_, live)) = live_element(this) else {
                            return Ok(());
                        };
                        let mut bounds = live.bounds;
                        bounds.y = value;
                        bounds.validate("element").map_err(|e| e.to_string())?;
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetElementTransform {
                                element_id: element_id.clone(),
                                bounds: Some(bounds),
                                rotation_degrees: None,
                                opacity: None,
                            },
                        });
                        Ok(())
                    }
                },
            );
            let w_field = number_input(
                app,
                cx,
                "editor-element-w",
                "Width",
                &bounds.width.to_string(),
                "100",
                {
                    let element_id = element_id.clone();
                    move |this, value| {
                        let Some((_, live)) = live_element(this) else {
                            return Ok(());
                        };
                        let mut bounds = live.bounds;
                        bounds.width = value;
                        bounds.validate("element").map_err(|e| e.to_string())?;
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetElementTransform {
                                element_id: element_id.clone(),
                                bounds: Some(bounds),
                                rotation_degrees: None,
                                opacity: None,
                            },
                        });
                        Ok(())
                    }
                },
            );
            let h_field = number_input(
                app,
                cx,
                "editor-element-h",
                "Height",
                &bounds.height.to_string(),
                "100",
                {
                    let element_id = element_id.clone();
                    move |this, value| {
                        let Some((_, live)) = live_element(this) else {
                            return Ok(());
                        };
                        let mut bounds = live.bounds;
                        bounds.height = value;
                        bounds.validate("element").map_err(|e| e.to_string())?;
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetElementTransform {
                                element_id: element_id.clone(),
                                bounds: Some(bounds),
                                rotation_degrees: None,
                                opacity: None,
                            },
                        });
                        Ok(())
                    }
                },
            );
            right = right.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .w_full()
                    .child(div().flex_1().min_w_0().child(x_field))
                    .child(div().flex_1().min_w_0().child(y_field)),
            );
            right = right.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .w_full()
                    .child(div().flex_1().min_w_0().child(w_field))
                    .child(div().flex_1().min_w_0().child(h_field)),
            );
            let rotation_field = number_input(
                app,
                cx,
                "editor-element-rotation",
                "Rotation (°)",
                &element.rotation_degrees.to_string(),
                "0",
                {
                    let element_id = element.id.clone();
                    move |this, value| {
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetElementTransform {
                                element_id: element_id.clone(),
                                bounds: None,
                                rotation_degrees: Some(value),
                                opacity: None,
                            },
                        });
                        Ok(())
                    }
                },
            );
            let opacity_field = number_input(
                app,
                cx,
                "editor-element-opacity",
                "Opacity (0–1)",
                &element.opacity.to_string(),
                "1",
                {
                    let element_id = element.id.clone();
                    move |this, value| {
                        if !(0.0..=1.0).contains(&value) {
                            return Err("Opacity must be between 0 and 1.".to_owned());
                        }
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SetElementTransform {
                                element_id: element_id.clone(),
                                bounds: None,
                                rotation_degrees: None,
                                opacity: Some(value),
                            },
                        });
                        Ok(())
                    }
                },
            );
            right = right.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .w_full()
                    .child(div().flex_1().min_w_0().child(rotation_field))
                    .child(div().flex_1().min_w_0().child(opacity_field)),
            );
            right = right.child(element_inspector(app, cx, element));
        }
    }

    // ---- Centre: tools + canvas + exports --------------------------------
    let mut toolbar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.))
        .w_full()
        .child(mini_btn(
            "editor-undo",
            "Undo",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::Undo,
                });
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "editor-redo",
            "Redo",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::Redo,
                });
                cx.notify();
            }),
        ));
    let theme_for_add = theme.clone();
    toolbar = toolbar
        .child(mini_btn(
            "editor-add-text",
            "+ Text",
            BtnKind::Secondary,
            cx.listener(move |this, _, _, cx| {
                let mut style =
                    content::TextStyle::for_theme("Inter", 64.0, theme_for_add.foreground);
                style.align = HorizontalAlign::Center;
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::AddText {
                        content: "Your text".to_owned(),
                        bounds: Bounds::new(260.0, 380.0, 1400.0, 280.0),
                        style,
                        name: Some("Text".to_owned()),
                    },
                });
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "editor-add-image",
            "+ Image",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::AddImage {
                        source: String::new(),
                        bounds: Bounds::new(560.0, 260.0, 800.0, 560.0),
                        fit: ImageFit::Cover,
                        alt_text: "Image".to_owned(),
                    },
                });
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "editor-add-shape",
            "+ Shape",
            BtnKind::Secondary,
            cx.listener(move |this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::AddShape {
                        shape: ShapeKind::Rect,
                        bounds: Bounds::new(660.0, 420.0, 600.0, 240.0),
                        fill: theme_for_add.accent,
                        name: Some("Shape".to_owned()),
                    },
                });
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "editor-add-video",
            "+ Video",
            BtnKind::Secondary,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::AddVideo {
                        source: "media/clip.mp4".to_owned(),
                        bounds: Bounds::new(560.0, 260.0, 800.0, 450.0),
                        poster: None,
                    },
                });
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "editor-duplicate-element",
            "Duplicate",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::DuplicateSelectedElements,
                });
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "editor-copy",
            "Copy",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::CopySelection,
                });
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "editor-paste",
            "Paste",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::Paste,
                });
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "editor-delete-element",
            "Delete",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::DeleteSelectedElements,
                });
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "editor-group",
            "Group",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::GroupSelectedElements,
                });
                cx.notify();
            }),
        ))
        .child(mini_btn(
            "editor-ungroup",
            "Ungroup",
            BtnKind::Ghost,
            cx.listener(|this, _, _, cx| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UngroupSelectedElements,
                });
                cx.notify();
            }),
        ));
    let align_select = forms::compact_select_field(
        app,
        cx,
        "editor-align-select",
        "Align".to_owned(),
        vec![
            ("Left".to_owned(), ElementAlignment::Left),
            ("Centre H".to_owned(), ElementAlignment::CenterHorizontal),
            ("Right".to_owned(), ElementAlignment::Right),
            ("Top".to_owned(), ElementAlignment::Top),
            ("Middle V".to_owned(), ElementAlignment::Middle),
            ("Bottom".to_owned(), ElementAlignment::Bottom),
        ],
        ElementAlignment::Left,
        |this, alignment| {
            this.dispatch_content(ContentAction::EditPresentation {
                edit: PresentationEdit::AlignSelectedElements { alignment },
            });
        },
    );
    toolbar = toolbar.child(div().w(px(100.)).child(align_select));

    let mut centre = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .flex_1()
        .min_w_0()
        .child(toolbar);
    if let Some(slide) = active_slide.as_ref() {
        let updated = presentation.updated_at.clone();
        let key = format!(
            "editor:{}:{}:{}:{}x{}",
            slide.id, updated, theme.id, 640, 360
        );
        let image = match app.shell_slide_image(
            key,
            &theme,
            slide,
            640,
            360,
            render::RenderContext::default(),
        ) {
            Ok(image) => img(image)
                .w_full()
                .h_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            Err(error) => div()
                .text_size(px(t::TEXT_XS))
                .text_color(rgb(t::warning()))
                .child(format!("Slide preview unavailable: {error}"))
                .into_any_element(),
        };
        let mut canvas = div()
            .relative()
            .w(px(640.))
            .h(px(360.))
            .flex_none()
            .rounded(px(4.))
            .overflow_hidden()
            .bg(rgb(t::surface_monitor()))
            .border_1()
            .border_color(rgb(t::border()))
            .child(image);
        for element in &slide.elements {
            if !element.visible {
                continue;
            }
            let selected = selected_ids.contains(&element.id);
            let id = element.id.clone();
            let left = element.bounds.x / 1920.0 * 640.0;
            let top = element.bounds.y / 1080.0 * 360.0;
            let width = (element.bounds.width / 1920.0 * 640.0).max(4.0);
            let height = (element.bounds.height / 1080.0 * 360.0).max(4.0);
            canvas = canvas.child(
                div()
                    .id(format!("editor-canvas-el-{}", element.id))
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(width))
                    .h(px(height))
                    .border_1()
                    .border_color(if selected {
                        rgba(t::preview_line())
                    } else {
                        rgba(0xffffff18)
                    })
                    .when(selected, |el| el.bg(rgba(t::preview_bg())))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::SelectElement {
                                element_id: id.clone(),
                                additive: event.modifiers().shift,
                            },
                        });
                        cx.notify();
                    })),
            );
        }
        centre = centre
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .w_full()
                    .child(body_text(format!(
                        "{} · {}",
                        presentation.metadata.title, slide.name
                    )))
                    .child(meta_text(format!(
                        "{} of {} · {}×{}",
                        active_index + 1,
                        slide_count,
                        content::presentation::SLIDE_WIDTH,
                        content::presentation::SLIDE_HEIGHT
                    ))),
            )
            .child(canvas)
            .child(meta_text(
                "Click an element to select · Shift-click for multi-select · Inspector edits geometry, styles and exports.",
            ));
    }

    let export_path = app.phase3.presentation_export_path.clone();
    let presentation_id_json = presentation.id.clone();
    let presentation_id_png = presentation.id.clone();
    let presentation_id_pdf = presentation.id.clone();
    let export_field = forms::text_field(
        app,
        cx,
        "editor-export-path",
        "Export path",
        &export_path,
        "/tmp/presentation.json · .png · .pdf",
        |this, value| this.phase3.presentation_export_path = value.to_owned(),
        |_, _, _| Ok(()),
    );
    let export_row = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w_full()
        .pt(px(4.))
        .border_t_1()
        .border_color(rgb(t::border()))
        .child(export_field)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .child(components::btn(
                    "editor-export-json",
                    "Export JSON",
                    BtnKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        let path = this.phase3.presentation_export_path.trim().to_owned();
                        if path.is_empty() {
                            this.set_error("Enter an export path first.");
                        } else {
                            this.dispatch_content(ContentAction::ExportPresentationToPath {
                                id: presentation_id_json.clone(),
                                path,
                            });
                        }
                        cx.notify();
                    }),
                ))
                .child(components::btn(
                    "editor-export-png",
                    "Export PNG",
                    BtnKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        let path = this.phase3.presentation_export_path.trim().to_owned();
                        if path.is_empty() {
                            this.set_error("Enter a .png path or directory first.");
                        } else {
                            this.dispatch_content(ContentAction::ExportPresentationPngToPath {
                                id: presentation_id_png.clone(),
                                path,
                            });
                        }
                        cx.notify();
                    }),
                ))
                .child(components::btn(
                    "editor-export-pdf",
                    "Export PDF",
                    BtnKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        let path = this.phase3.presentation_export_path.trim().to_owned();
                        if path.is_empty() {
                            this.set_error("Enter a .pdf path first.");
                        } else {
                            this.dispatch_content(ContentAction::ExportPresentationPdfToPath {
                                id: presentation_id_pdf.clone(),
                                path,
                            });
                        }
                        cx.notify();
                    }),
                )),
        );
    centre = centre.child(export_row);
    let _ = preview_slide_id;

    let body = div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.))
        .w_full()
        .h(px(640.))
        .child(left)
        .child(centre)
        .child(right);

    phase3::modal_overlay(
        app,
        cx,
        "presentation-editor",
        "Presentation editor",
        &format!(
            "{} · {} slide{} · {} undo / {} redo · clipboard {}",
            presentation.metadata.title,
            slide_count,
            if slide_count == 1 { "" } else { "s" },
            content.editor.undo_len,
            content.editor.redo_len,
            content.editor.clipboard_len
        ),
        1320.0,
        |app| app.phase3.presentation_editor_open = false,
        body,
        None,
    )
}

fn element_inspector(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    element: &Element,
) -> AnyElement {
    match &element.kind {
        ElementKind::Text(text) => text_inspector(app, cx, element, text),
        ElementKind::Image(image) => image_inspector(app, cx, element, image),
        ElementKind::Shape(shape) => shape_inspector(app, cx, element, shape),
        ElementKind::Video(video) => video_inspector(app, cx, element, video),
    }
}

fn text_inspector(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    element: &Element,
    text: &content::TextElement,
) -> AnyElement {
    let element_id = element.id.clone();
    let style = text.style.clone();
    let mut col = div().flex().flex_col().gap(px(5.)).w_full();
    col = col
        .child(section_label("Text"))
        .child(forms::text_field(
            app,
            cx,
            "editor-text-content",
            "Content",
            &text.content,
            "Text content",
            |_, _| {},
            {
                let element_id = element_id.clone();
                move |this, value, _| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::SetTextContent {
                            element_id: element_id.clone(),
                            content: value.to_owned(),
                        },
                    });
                    Ok(())
                }
            },
        ))
        .child(forms::text_field(
            app,
            cx,
            "editor-text-font",
            "Font family",
            &style.font_family,
            "Inter",
            |_, _| {},
            {
                let element_id = element_id.clone();
                move |this, value, _| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateTextStyle {
                            element_id: element_id.clone(),
                            patch: TextStylePatch {
                                font_family: Some(value.trim().to_owned()),
                                ..TextStylePatch::default()
                            },
                        },
                    });
                    Ok(())
                }
            },
        ))
        .child(number_input(
            app,
            cx,
            "editor-text-size",
            "Font size",
            &style.font_size.to_string(),
            "64",
            {
                let element_id = element_id.clone();
                move |this, value| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateTextStyle {
                            element_id: element_id.clone(),
                            patch: TextStylePatch {
                                font_size: Some(value),
                                ..TextStylePatch::default()
                            },
                        },
                    });
                    Ok(())
                }
            },
        ))
        .child(color_input(
            app,
            cx,
            "editor-text-color",
            "Text colour",
            &style.color.to_hex(),
            {
                let element_id = element_id.clone();
                move |this, color| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateTextStyle {
                            element_id: element_id.clone(),
                            patch: TextStylePatch {
                                color: Some(color),
                                ..TextStylePatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(compact_switch_row(cx, "text-bold", "Bold", style.bold, {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateTextStyle {
                        element_id: element_id.clone(),
                        patch: TextStylePatch {
                            bold: Some(value),
                            ..TextStylePatch::default()
                        },
                    },
                });
            }
        }))
        .child(compact_switch_row(cx, "text-italic", "Italic", style.italic, {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateTextStyle {
                        element_id: element_id.clone(),
                        patch: TextStylePatch {
                            italic: Some(value),
                            ..TextStylePatch::default()
                        },
                    },
                });
            }
        }))
        .child(compact_switch_row(cx, "text-underline", "Underline", style.underline, {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateTextStyle {
                        element_id: element_id.clone(),
                        patch: TextStylePatch {
                            underline: Some(value),
                            ..TextStylePatch::default()
                        },
                    },
                });
            }
        }))
        .child(compact_switch_row(
            cx,
            "text-strike",
            "Strikethrough",
            style.strikethrough,
            {
                let element_id = element_id.clone();
                move |this, value| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateTextStyle {
                            element_id: element_id.clone(),
                            patch: TextStylePatch {
                                strikethrough: Some(value),
                                ..TextStylePatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(compact_switch_row(
            cx,
            "text-autofit",
            "Auto-fit text",
            style.auto_fit,
            {
                let element_id = element_id.clone();
                move |this, value| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateTextStyle {
                            element_id: element_id.clone(),
                            patch: TextStylePatch {
                                auto_fit: Some(value),
                                ..TextStylePatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(compact_switch_row(cx, "text-wrap", "Wrap text", style.wrap, {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateTextStyle {
                        element_id: element_id.clone(),
                        patch: TextStylePatch {
                            wrap: Some(value),
                            ..TextStylePatch::default()
                        },
                    },
                });
            }
        }))
        .child(compact_switch_row(
            cx,
            "text-shadow",
            "Shadow",
            style.shadow.is_some(),
            {
                let element_id = element_id.clone();
                move |this, value| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateTextStyle {
                            element_id: element_id.clone(),
                            patch: TextStylePatch {
                                shadow: Some(value.then_some(TextShadow {
                                    color: Color::rgba(0, 0, 0, 166),
                                    offset_x: 0.0,
                                    offset_y: 8.0,
                                    blur: 18.0,
                                })),
                                ..TextStylePatch::default()
                            },
                        },
                    });
                }
            },
        ));
    let align_select = forms::compact_select_field(
        app,
        cx,
        "editor-text-align",
        align_label(style.align).to_owned(),
        vec![
            ("Left".to_owned(), "Left".to_owned()),
            ("Center".to_owned(), "Center".to_owned()),
            ("Right".to_owned(), "Right".to_owned()),
            ("Justify".to_owned(), "Justify".to_owned()),
        ],
        align_label(style.align).to_owned(),
        {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateTextStyle {
                        element_id: element_id.clone(),
                        patch: TextStylePatch {
                            align: Some(parse_align(&value)),
                            ..TextStylePatch::default()
                        },
                    },
                });
            }
        },
    );
    let valign_select = forms::compact_select_field(
        app,
        cx,
        "editor-text-valign",
        valign_label(style.vertical_align).to_owned(),
        vec![
            ("Top".to_owned(), "Top".to_owned()),
            ("Middle".to_owned(), "Middle".to_owned()),
            ("Bottom".to_owned(), "Bottom".to_owned()),
        ],
        valign_label(style.vertical_align).to_owned(),
        {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateTextStyle {
                        element_id: element_id.clone(),
                        patch: TextStylePatch {
                            vertical_align: Some(parse_valign(&value)),
                            ..TextStylePatch::default()
                        },
                    },
                });
            }
        },
    );
    let transform_select = forms::compact_select_field(
        app,
        cx,
        "editor-text-transform",
        transform_label(style.text_transform).to_owned(),
        vec![
            ("As typed".to_owned(), "As typed".to_owned()),
            ("UPPERCASE".to_owned(), "Uppercase".to_owned()),
            ("lowercase".to_owned(), "Lowercase".to_owned()),
            ("Capitalize".to_owned(), "Capitalize".to_owned()),
        ],
        transform_label(style.text_transform).to_owned(),
        {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateTextStyle {
                        element_id: element_id.clone(),
                        patch: TextStylePatch {
                            text_transform: Some(parse_transform(&value)),
                            ..TextStylePatch::default()
                        },
                    },
                });
            }
        },
    );
    col = col
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .w_full()
                .child(div().flex_1().min_w_0().child(align_select))
                .child(div().flex_1().min_w_0().child(valign_select)),
        )
        .child(transform_select)
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .w_full()
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-text-line-height",
                    "Line height",
                    &style.line_height.to_string(),
                    "1.2",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateTextStyle {
                                    element_id: element_id.clone(),
                                    patch: TextStylePatch {
                                        line_height: Some(value),
                                        ..TextStylePatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                )))
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-text-spacing",
                    "Letter spacing",
                    &style.letter_spacing.to_string(),
                    "0",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateTextStyle {
                                    element_id: element_id.clone(),
                                    patch: TextStylePatch {
                                        letter_spacing: Some(value),
                                        ..TextStylePatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                ))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .w_full()
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-text-padding",
                    "Padding",
                    &style.padding.to_string(),
                    "0",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateTextStyle {
                                    element_id: element_id.clone(),
                                    patch: TextStylePatch {
                                        padding: Some(value),
                                        ..TextStylePatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                )))
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-text-radius",
                    "Box radius",
                    &style.radius.to_string(),
                    "0",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateTextStyle {
                                    element_id: element_id.clone(),
                                    patch: TextStylePatch {
                                        radius: Some(value),
                                        ..TextStylePatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                ))),
        )
        .child(color_input(
            app,
            cx,
            "editor-text-bg",
            "Text box background",
            &style
                .background_color
                .unwrap_or(Color::BLACK)
                .to_hex(),
            {
                let element_id = element_id.clone();
                move |this, color| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateTextStyle {
                            element_id: element_id.clone(),
                            patch: TextStylePatch {
                                background_color: Some(Some(color)),
                                ..TextStylePatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(number_input(
            app,
            cx,
            "editor-text-bg-opacity",
            "Background opacity (0–1)",
            &style.background_opacity.to_string(),
            "0",
            {
                let element_id = element_id.clone();
                move |this, value| {
                    if !(0.0..=1.0).contains(&value) {
                        return Err("Background opacity must be 0–1.".to_owned());
                    }
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateTextStyle {
                            element_id: element_id.clone(),
                            patch: TextStylePatch {
                                background_opacity: Some(value),
                                ..TextStylePatch::default()
                            },
                        },
                    });
                    Ok(())
                }
            },
        ));
    col.into_any_element()
}

fn image_inspector(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    element: &Element,
    image: &content::presentation::ImageElement,
) -> AnyElement {
    let element_id = element.id.clone();
    let mut col = div().flex().flex_col().gap(px(5.)).w_full();
    col = col
        .child(section_label("Image"))
        .child(forms::text_field(
            app,
            cx,
            "editor-image-source",
            "Source path",
            &image.source,
            "media/image.jpg",
            |_, _| {},
            {
                let element_id = element_id.clone();
                let fit = image.fit;
                let alt = image.alt_text.clone();
                move |this, value, _| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateImage {
                            element_id: element_id.clone(),
                            source: Some(value.trim().to_owned()),
                            fit: Some(fit),
                            alt_text: Some(alt.clone()),
                        },
                    });
                    Ok(())
                }
            },
        ))
        .child(forms::compact_select_field(
            app,
            cx,
            "editor-image-fit",
            fit_label(image.fit).to_owned(),
            vec![
                ("Cover".to_owned(), "Cover".to_owned()),
                ("Contain".to_owned(), "Contain".to_owned()),
                ("Stretch".to_owned(), "Stretch".to_owned()),
            ],
            fit_label(image.fit).to_owned(),
            {
                let element_id = element_id.clone();
                move |this, value| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateImage {
                            element_id: element_id.clone(),
                            source: None,
                            fit: Some(parse_fit(&value)),
                            alt_text: None,
                        },
                    });
                }
            },
        ))
        .child(section_label("Crop (%)"))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .w_full()
                .child(div().flex_1().min_w_0().child(crop_field(
                    app,
                    cx,
                    "image-crop-top",
                    "Top",
                    image.crop.top,
                    CropEdge::Top,
                    element_id.clone(),
                )))
                .child(div().flex_1().min_w_0().child(crop_field(
                    app,
                    cx,
                    "image-crop-right",
                    "Right",
                    image.crop.right,
                    CropEdge::Right,
                    element_id.clone(),
                ))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .w_full()
                .child(div().flex_1().min_w_0().child(crop_field(
                    app,
                    cx,
                    "image-crop-bottom",
                    "Bottom",
                    image.crop.bottom,
                    CropEdge::Bottom,
                    element_id.clone(),
                )))
                .child(div().flex_1().min_w_0().child(crop_field(
                    app,
                    cx,
                    "image-crop-left",
                    "Left",
                    image.crop.left,
                    CropEdge::Left,
                    element_id.clone(),
                ))),
        )
        .child(section_label("Frame & shadow"))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .w_full()
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-image-radius",
                    "Radius",
                    &image.radius.to_string(),
                    "0",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateImageEffects {
                                    element_id: element_id.clone(),
                                    patch: ImageEffectsPatch {
                                        radius: Some(value),
                                        ..ImageEffectsPatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                )))
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-image-border-width",
                    "Border px",
                    &image.border_width.to_string(),
                    "0",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateImageEffects {
                                    element_id: element_id.clone(),
                                    patch: ImageEffectsPatch {
                                        border_width: Some(value),
                                        ..ImageEffectsPatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                ))),
        )
        .child(color_input(
            app,
            cx,
            "editor-image-border-color",
            "Border colour",
            &image.border_color.to_hex(),
            {
                let element_id = element_id.clone();
                move |this, color| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateImageEffects {
                            element_id: element_id.clone(),
                            patch: ImageEffectsPatch {
                                border_color: Some(color),
                                ..ImageEffectsPatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(forms::compact_select_field(
            app,
            cx,
            "editor-image-border-style",
            image.border_style.as_str().to_owned(),
            vec![
                ("Solid".to_owned(), BorderStyle::Solid),
                ("Dashed".to_owned(), BorderStyle::Dashed),
                ("Dotted".to_owned(), BorderStyle::Dotted),
            ],
            image.border_style,
            {
                let element_id = element_id.clone();
                move |this, style| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateImageEffects {
                            element_id: element_id.clone(),
                            patch: ImageEffectsPatch {
                                border_style: Some(style),
                                ..ImageEffectsPatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(compact_switch_row(
            cx,
            "image-lock-aspect",
            "Lock aspect ratio",
            image.lock_aspect,
            {
                let element_id = element_id.clone();
                move |this, value| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateImageEffects {
                            element_id: element_id.clone(),
                            patch: ImageEffectsPatch {
                                lock_aspect: Some(value),
                                ..ImageEffectsPatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(shadow_controls(
            app,
            cx,
            "image",
            &image.shadow,
            {
                let element_id = element_id.clone();
                move |this, shadow| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateImageEffects {
                            element_id: element_id.clone(),
                            patch: ImageEffectsPatch {
                                shadow: Some(shadow),
                                ..ImageEffectsPatch::default()
                            },
                        },
                    });
                }
            },
        ));
    col.into_any_element()
}

#[derive(Clone, Copy)]
enum CropEdge {
    Top,
    Right,
    Bottom,
    Left,
}

fn crop_field(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    id: &str,
    label: &str,
    value: f32,
    edge: CropEdge,
    element_id: String,
) -> AnyElement {
    number_input(
        app,
        cx,
        id,
        label,
        &value.to_string(),
        "0",
        move |this, value| {
            let Some((_, live)) = live_element(this) else {
                return Ok(());
            };
            let ElementKind::Image(image) = &live.kind else {
                return Ok(());
            };
            let mut crop = image.crop;
            match edge {
                CropEdge::Top => crop.top = value,
                CropEdge::Right => crop.right = value,
                CropEdge::Bottom => crop.bottom = value,
                CropEdge::Left => crop.left = value,
            }
            crop.validate().map_err(|error| error.to_string())?;
            this.dispatch_content(ContentAction::EditPresentation {
                edit: PresentationEdit::UpdateImageEffects {
                    element_id: element_id.clone(),
                    patch: ImageEffectsPatch {
                        crop: Some(crop),
                        ..ImageEffectsPatch::default()
                    },
                },
            });
            Ok(())
        },
    )
}

fn shadow_controls(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    prefix: &str,
    shadow: &ShadowStyle,
    apply: impl Fn(&mut BroadcastApp, ShadowStyle) + 'static,
) -> AnyElement {
    let apply: Rc<dyn Fn(&mut BroadcastApp, ShadowStyle)> = Rc::new(apply);
    let shadow_value = shadow.clone();
    let enabled = shadow.enabled;
    let prefix_owned = prefix.to_owned();
    let mut col = div().flex().flex_col().gap(px(4.)).w_full();
    col = col.child(compact_switch_row(
        cx,
        &format!("{prefix}-shadow"),
        "Shadow",
        enabled,
        {
            let apply = Rc::clone(&apply);
            move |this, value| {
                let mut next = shadow_value.clone();
                next.enabled = value;
                apply(this, next);
            }
        },
    ));
    if enabled {
        col = col
            .child(color_input(
                app,
                cx,
                &format!("editor-{prefix}-shadow-color"),
                "Shadow colour",
                &shadow.color.to_hex(),
                {
                    let apply = Rc::clone(&apply);
                    let shadow = shadow.clone();
                    move |this, color| {
                        let mut next = shadow.clone();
                        next.color = color;
                        apply(this, next);
                    }
                },
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .w_full()
                    .child(div().flex_1().min_w_0().child(number_input(
                        app,
                        cx,
                        &format!("editor-{prefix}-shadow-blur"),
                        "Blur",
                        &shadow.blur.to_string(),
                        "18",
                        {
                            let apply = Rc::clone(&apply);
                            let shadow = shadow.clone();
                            move |this, value| {
                                let mut next = shadow.clone();
                                next.blur = value.max(0.0);
                                apply(this, next);
                                Ok(())
                            }
                        },
                    )))
                    .child(div().flex_1().min_w_0().child(number_input(
                        app,
                        cx,
                        &format!("editor-{prefix}-shadow-x"),
                        "Offset X",
                        &shadow.offset_x.to_string(),
                        "0",
                        {
                            let apply = Rc::clone(&apply);
                            let shadow = shadow.clone();
                            move |this, value| {
                                let mut next = shadow.clone();
                                next.offset_x = value;
                                apply(this, next);
                                Ok(())
                            }
                        },
                    )))
                    .child(div().flex_1().min_w_0().child(number_input(
                        app,
                        cx,
                        &format!("editor-{prefix}-shadow-y"),
                        "Offset Y",
                        &shadow.offset_y.to_string(),
                        "10",
                        {
                            let apply = Rc::clone(&apply);
                            let shadow = shadow.clone();
                            move |this, value| {
                                let mut next = shadow.clone();
                                next.offset_y = value;
                                apply(this, next);
                                Ok(())
                            }
                        },
                    ))),
            );
    }
    let _ = prefix_owned;
    col.into_any_element()
}

fn shape_inspector(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    element: &Element,
    shape: &content::ShapeElement,
) -> AnyElement {
    let element_id = element.id.clone();
    let mut col = div().flex().flex_col().gap(px(5.)).w_full();
    let shape_select = forms::compact_select_field(
        app,
        cx,
        "editor-shape-kind",
        shape.shape.as_str().to_owned(),
        ShapeKind::ALL
            .iter()
            .map(|kind| (kind.as_str().to_owned(), kind.as_str().to_owned()))
            .collect(),
        shape.shape.as_str().to_owned(),
        {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateShape {
                        element_id: element_id.clone(),
                        patch: ShapePatch {
                            shape: Some(parse_shape(&value)),
                            ..ShapePatch::default()
                        },
                    },
                });
            }
        },
    );
    col = col
        .child(section_label("Shape"))
        .child(shape_select)
        .child(color_input(
            app,
            cx,
            "editor-shape-fill",
            "Fill colour",
            &shape.fill.to_hex(),
            {
                let element_id = element_id.clone();
                move |this, color| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateShape {
                            element_id: element_id.clone(),
                            patch: ShapePatch {
                                fill: Some(color),
                                ..ShapePatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(compact_switch_row(
            cx,
            "shape-gradient",
            "Gradient fill",
            shape.gradient.enabled,
            {
                let element_id = element_id.clone();
                let base = shape.gradient.clone();
                move |this, value| {
                    let mut gradient = base.clone();
                    gradient.enabled = value;
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateShape {
                            element_id: element_id.clone(),
                            patch: ShapePatch {
                                gradient: Some(gradient),
                                ..ShapePatch::default()
                            },
                        },
                    });
                }
            },
        ));
    if shape.gradient.enabled {
        col = col
            .child(color_input(
                app,
                cx,
                "editor-shape-grad-from",
                "Gradient from",
                &shape.gradient.from.to_hex(),
                {
                    let element_id = element_id.clone();
                    let base = shape.gradient.clone();
                    move |this, color| {
                        let mut gradient = base.clone();
                        gradient.from = color;
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::UpdateShape {
                                element_id: element_id.clone(),
                                patch: ShapePatch {
                                    gradient: Some(gradient),
                                    ..ShapePatch::default()
                                },
                            },
                        });
                    }
                },
            ))
            .child(color_input(
                app,
                cx,
                "editor-shape-grad-to",
                "Gradient to",
                &shape.gradient.to.to_hex(),
                {
                    let element_id = element_id.clone();
                    let base = shape.gradient.clone();
                    move |this, color| {
                        let mut gradient = base.clone();
                        gradient.to = color;
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::UpdateShape {
                                element_id: element_id.clone(),
                                patch: ShapePatch {
                                    gradient: Some(gradient),
                                    ..ShapePatch::default()
                                },
                            },
                        });
                    }
                },
            ))
            .child(number_input(
                app,
                cx,
                "editor-shape-grad-angle",
                "Gradient angle",
                &shape.gradient.angle_degrees.to_string(),
                "90",
                {
                    let element_id = element_id.clone();
                    let base = shape.gradient.clone();
                    move |this, value| {
                        let mut gradient = base.clone();
                        gradient.angle_degrees = value;
                        this.dispatch_content(ContentAction::EditPresentation {
                            edit: PresentationEdit::UpdateShape {
                                element_id: element_id.clone(),
                                patch: ShapePatch {
                                    gradient: Some(gradient),
                                    ..ShapePatch::default()
                                },
                            },
                        });
                        Ok(())
                    }
                },
            ));
    }
    col = col
        .child(section_label("Border & shadow"))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .w_full()
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-shape-radius",
                    "Radius",
                    &shape.radius.to_string(),
                    "0",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateShape {
                                    element_id: element_id.clone(),
                                    patch: ShapePatch {
                                        radius: Some(value),
                                        ..ShapePatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                )))
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-shape-border-width",
                    "Border px",
                    &shape.border_width.to_string(),
                    "0",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateShape {
                                    element_id: element_id.clone(),
                                    patch: ShapePatch {
                                        border_width: Some(value),
                                        ..ShapePatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                ))),
        )
        .child(color_input(
            app,
            cx,
            "editor-shape-border-color",
            "Border colour",
            &shape.border_color.to_hex(),
            {
                let element_id = element_id.clone();
                move |this, color| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateShape {
                            element_id: element_id.clone(),
                            patch: ShapePatch {
                                border_color: Some(color),
                                ..ShapePatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(forms::compact_select_field(
            app,
            cx,
            "editor-shape-border-style",
            shape.border_style.as_str().to_owned(),
            vec![
                ("Solid".to_owned(), BorderStyle::Solid),
                ("Dashed".to_owned(), BorderStyle::Dashed),
                ("Dotted".to_owned(), BorderStyle::Dotted),
            ],
            shape.border_style,
            {
                let element_id = element_id.clone();
                move |this, style| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateShape {
                            element_id: element_id.clone(),
                            patch: ShapePatch {
                                border_style: Some(style),
                                ..ShapePatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(shadow_controls(
            app,
            cx,
            "shape",
            &shape.shadow,
            {
                let element_id = element_id.clone();
                move |this, shadow| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateShape {
                            element_id: element_id.clone(),
                            patch: ShapePatch {
                                shadow: Some(shadow),
                                ..ShapePatch::default()
                            },
                        },
                    });
                }
            },
        ));
    col.into_any_element()
}

fn video_inspector(
    app: &mut BroadcastApp,
    cx: &mut Context<BroadcastApp>,
    element: &Element,
    video: &content::presentation::VideoElement,
) -> AnyElement {
    let element_id = element.id.clone();
    let mut col = div().flex().flex_col().gap(px(5.)).w_full();
    col = col
        .child(section_label("Video"))
        .child(forms::text_field(
            app,
            cx,
            "editor-video-source",
            "Source path",
            &video.source,
            "media/clip.mp4",
            |_, _| {},
            {
                let element_id = element_id.clone();
                move |this, value, _| {
                    let source = value.trim();
                    if source.is_empty() {
                        return Err("Video source cannot be empty.".to_owned());
                    }
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateVideo {
                            element_id: element_id.clone(),
                            source: Some(source.to_owned()),
                            poster: None,
                            autoplay: None,
                            loop_playback: None,
                            muted: None,
                        },
                    });
                    Ok(())
                }
            },
        ))
        .child(forms::text_field(
            app,
            cx,
            "editor-video-poster",
            "Poster path",
            video.poster.as_deref().unwrap_or(""),
            "media/poster.jpg",
            |_, _| {},
            {
                let element_id = element_id.clone();
                move |this, value, _| {
                    let poster = value.trim();
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateVideo {
                            element_id: element_id.clone(),
                            source: None,
                            poster: Some((!poster.is_empty()).then(|| poster.to_owned())),
                            autoplay: None,
                            loop_playback: None,
                            muted: None,
                        },
                    });
                    Ok(())
                }
            },
        ))
        .child(compact_switch_row(cx, "video-autoplay", "Autoplay", video.autoplay, {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateVideo {
                        element_id: element_id.clone(),
                        source: None,
                        poster: None,
                        autoplay: Some(value),
                        loop_playback: None,
                        muted: None,
                    },
                });
            }
        }))
        .child(compact_switch_row(cx, "video-loop", "Loop", video.loop_playback, {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateVideo {
                        element_id: element_id.clone(),
                        source: None,
                        poster: None,
                        autoplay: None,
                        loop_playback: Some(value),
                        muted: None,
                    },
                });
            }
        }))
        .child(compact_switch_row(cx, "video-muted", "Muted", video.muted, {
            let element_id = element_id.clone();
            move |this, value| {
                this.dispatch_content(ContentAction::EditPresentation {
                    edit: PresentationEdit::UpdateVideo {
                        element_id: element_id.clone(),
                        source: None,
                        poster: None,
                        autoplay: None,
                        loop_playback: None,
                        muted: Some(value),
                    },
                });
            }
        }))
        .child(forms::compact_select_field(
            app,
            cx,
            "editor-video-fit",
            fit_label(video.fit).to_owned(),
            vec![
                ("Cover".to_owned(), "Cover".to_owned()),
                ("Contain".to_owned(), "Contain".to_owned()),
                ("Stretch".to_owned(), "Stretch".to_owned()),
            ],
            fit_label(video.fit).to_owned(),
            {
                let element_id = element_id.clone();
                move |this, value| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateVideoEffects {
                            element_id: element_id.clone(),
                            patch: VideoEffectsPatch {
                                fit: Some(parse_fit(&value)),
                                ..VideoEffectsPatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .w_full()
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-video-radius",
                    "Radius",
                    &video.radius.to_string(),
                    "0",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateVideoEffects {
                                    element_id: element_id.clone(),
                                    patch: VideoEffectsPatch {
                                        radius: Some(value),
                                        ..VideoEffectsPatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                )))
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-video-volume",
                    "Volume (0–1)",
                    &video.volume.to_string(),
                    "1",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateVideoEffects {
                                    element_id: element_id.clone(),
                                    patch: VideoEffectsPatch {
                                        volume: Some(value),
                                        ..VideoEffectsPatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                ))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .w_full()
                .child(div().flex_1().min_w_0().child(number_input(
                    app,
                    cx,
                    "editor-video-border-width",
                    "Border px",
                    &video.border_width.to_string(),
                    "0",
                    {
                        let element_id = element_id.clone();
                        move |this, value| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateVideoEffects {
                                    element_id: element_id.clone(),
                                    patch: VideoEffectsPatch {
                                        border_width: Some(value),
                                        ..VideoEffectsPatch::default()
                                    },
                                },
                            });
                            Ok(())
                        }
                    },
                )))
                .child(div().flex_1().min_w_0().child(color_input(
                    app,
                    cx,
                    "editor-video-border-color",
                    "Border",
                    &video.border_color.to_hex(),
                    {
                        let element_id = element_id.clone();
                        move |this, color| {
                            this.dispatch_content(ContentAction::EditPresentation {
                                edit: PresentationEdit::UpdateVideoEffects {
                                    element_id: element_id.clone(),
                                    patch: VideoEffectsPatch {
                                        border_color: Some(color),
                                        ..VideoEffectsPatch::default()
                                    },
                                },
                            });
                        }
                    },
                ))),
        )
        .child(forms::compact_select_field(
            app,
            cx,
            "editor-video-border-style",
            video.border_style.as_str().to_owned(),
            vec![
                ("Solid".to_owned(), BorderStyle::Solid),
                ("Dashed".to_owned(), BorderStyle::Dashed),
                ("Dotted".to_owned(), BorderStyle::Dotted),
            ],
            video.border_style,
            {
                let element_id = element_id.clone();
                move |this, style| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateVideoEffects {
                            element_id: element_id.clone(),
                            patch: VideoEffectsPatch {
                                border_style: Some(style),
                                ..VideoEffectsPatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(compact_switch_row(
            cx,
            "video-lock-aspect",
            "Lock aspect ratio",
            video.lock_aspect,
            {
                let element_id = element_id.clone();
                move |this, value| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateVideoEffects {
                            element_id: element_id.clone(),
                            patch: VideoEffectsPatch {
                                lock_aspect: Some(value),
                                ..VideoEffectsPatch::default()
                            },
                        },
                    });
                }
            },
        ))
        .child(shadow_controls(
            app,
            cx,
            "video",
            &video.shadow,
            {
                let element_id = element_id.clone();
                move |this, shadow| {
                    this.dispatch_content(ContentAction::EditPresentation {
                        edit: PresentationEdit::UpdateVideoEffects {
                            element_id: element_id.clone(),
                            patch: VideoEffectsPatch {
                                shadow: Some(shadow),
                                ..VideoEffectsPatch::default()
                            },
                        },
                    });
                }
            },
        ));
    col.into_any_element()
}
