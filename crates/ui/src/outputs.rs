//! Native output window management.
//!
//! Audience and stage output windows are real operating-system windows hosted
//! by Slint. Each window displays a frame produced by the native renderer for
//! its assigned surface. Preview/Program state lives in the core; the window
//! manager only mirrors the output plans derived from it.

use std::cell::RefCell;
use std::collections::HashMap;

use content::{ContentReadModel, OutputPlan, OutputRole};
use render::{FontBook, RenderFrame, render_output_plan};
use slint::{
    ComponentHandle, Image, PhysicalPosition, PhysicalSize, Rgba8Pixel, SharedPixelBuffer,
};

use crate::OutputWindow;

#[derive(Debug, Clone, PartialEq, Eq)]
struct WindowKey {
    program_revision: u64,
    role: OutputRole,
    resolution: (u32, u32),
    aspect_ratio: content::AspectRatio,
    fullscreen: bool,
    content_tag: String,
}

struct OutputEntry {
    window: OutputWindow,
    key: WindowKey,
}

struct OutputWindowManager {
    fonts: FontBook,
    windows: HashMap<String, OutputEntry>,
}

impl OutputWindowManager {
    fn new() -> Self {
        Self {
            fonts: FontBook::new(),
            windows: HashMap::new(),
        }
    }

    fn sync(&mut self, model: &ContentReadModel) {
        let plans = model.outputs.output_plans(&model.runtime);
        // Remove windows whose assignment was deleted or became inactive (for
        // example because its display was disconnected).
        self.windows.retain(|assignment_id, entry| {
            let active = plans
                .iter()
                .any(|plan| &plan.surface.assignment_id == assignment_id);
            if !active {
                let _ = entry.window.hide();
            }
            active
        });
        for plan in plans {
            let key = window_key(&plan);
            if self
                .windows
                .get(&plan.surface.assignment_id)
                .is_some_and(|entry| entry.key == key)
            {
                continue;
            }
            match render_output_plan(&plan, &self.fonts) {
                Ok(frame) => {
                    if let Some(entry) = self.windows.get_mut(&plan.surface.assignment_id) {
                        apply_frame(&entry.window, &frame, "Live output");
                        entry.key = key;
                        update_window_geometry(&entry.window, &plan, model);
                    } else {
                        match OutputWindow::new() {
                            Ok(window) => {
                                if create_window(&window, &plan, model, &frame) {
                                    self.windows.insert(
                                        plan.surface.assignment_id.clone(),
                                        OutputEntry { window, key },
                                    );
                                }
                            }
                            Err(error) => {
                                tracing::error!(%error, "could not create an output window");
                            }
                        }
                    }
                }
                Err(error) => {
                    tracing::error!(%error, "output frame rendering failed");
                    if let Some(entry) = self.windows.get_mut(&plan.surface.assignment_id) {
                        apply_error(&entry.window, &error.to_string());
                        entry.key = key;
                    }
                }
            }
        }
    }

    fn shutdown(&mut self) {
        for (_, entry) in self.windows.drain() {
            let _ = entry.window.hide();
        }
    }
}

fn window_key(plan: &OutputPlan) -> WindowKey {
    let content_tag = match &plan.content {
        content::OutputContent::Audience {
            slide,
            black,
            cleared,
            ..
        } => format!(
            "audience:{:?}:{black}:{cleared}:{}",
            slide.as_ref().map(|slide| slide.id.as_str()),
            plan.surface.assignment_id
        ),
        content::OutputContent::Stage {
            current,
            next,
            audience_black,
            audience_cleared,
            ..
        } => format!(
            "stage:{}:{}:{audience_black}:{audience_cleared}:{}",
            current
                .as_ref()
                .map(|slide| slide.id.as_str())
                .unwrap_or("-"),
            next.as_ref().map(|slide| slide.id.as_str()).unwrap_or("-"),
            plan.surface.assignment_id
        ),
    };
    WindowKey {
        program_revision: plan.program_revision,
        role: plan.surface.role,
        resolution: (
            plan.surface.resolution.width,
            plan.surface.resolution.height,
        ),
        aspect_ratio: plan.surface.aspect_ratio,
        fullscreen: plan.surface.fullscreen,
        content_tag,
    }
}

fn frame_to_image(frame: &RenderFrame) -> Image {
    let buffer =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&frame.rgba, frame.width, frame.height);
    Image::from_rgba8(buffer)
}

fn apply_frame(window: &OutputWindow, frame: &RenderFrame, status: &str) {
    window.set_frame(frame_to_image(frame));
    window.set_has_frame(true);
    window.set_status(status.into());
}

fn apply_error(window: &OutputWindow, message: &str) {
    window.set_has_frame(false);
    window.set_status(format!("Output unavailable: {message}").into());
}

fn update_window_geometry(window: &OutputWindow, plan: &OutputPlan, model: &ContentReadModel) {
    let window = window.window();
    window.set_size(PhysicalSize::new(
        plan.surface.resolution.width,
        plan.surface.resolution.height,
    ));
    if let Some(display) = model
        .outputs
        .displays
        .iter()
        .find(|display| display.id == plan.surface.display_id)
    {
        window.set_position(PhysicalPosition::new(display.x, display.y));
    }
    window.set_fullscreen(plan.surface.fullscreen);
}

fn create_window(
    window: &OutputWindow,
    plan: &OutputPlan,
    model: &ContentReadModel,
    frame: &RenderFrame,
) -> bool {
    window.set_role_label(
        match plan.surface.role {
            OutputRole::Audience => "Audience",
            OutputRole::Stage => "Stage",
        }
        .into(),
    );
    apply_frame(
        window,
        frame,
        match plan.surface.role {
            OutputRole::Audience => "Audience output",
            OutputRole::Stage => "Stage display",
        },
    );
    update_window_geometry(window, plan, model);
    match window.show() {
        Ok(()) => true,
        Err(error) => {
            tracing::error!(error = %error, "could not open native output window");
            false
        }
    }
}

thread_local! {
    static MANAGER: RefCell<Option<OutputWindowManager>> = const { RefCell::new(None) };
}

/// Synchronize native output windows with the content read model. Must be
/// called on the Slint UI thread; [`crate::present`] invokes it.
pub(crate) fn sync(model: &ContentReadModel) {
    if model.outputs.active_assignments().is_empty() {
        // Avoid loading fonts and creating a manager when no output is
        // assigned, but still close windows if all outputs were removed.
        MANAGER.with(|cell| {
            if let Some(manager) = cell.borrow_mut().as_mut() {
                manager.shutdown();
            }
        });
        return;
    }
    MANAGER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let manager = borrow.get_or_insert_with(OutputWindowManager::new);
        manager.sync(model);
    });
}

/// Hide and drop every output window. Called when the main window closes.
pub fn shutdown() {
    MANAGER.with(|cell| {
        if let Some(manager) = cell.borrow_mut().as_mut() {
            manager.shutdown();
        }
    });
}
