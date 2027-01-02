//! Electron media-library and service-background parity tests.

use content::{
    Background, BackgroundOrigin, ContentRecord, ContentWorkspace, MediaAsset, MediaAssetKind,
    MediaBackground, MediaCategory, resolve_effective_background, slide_is_pure_media,
    theme_background_blur,
};

fn sample_asset(id: &str, kind: MediaAssetKind, category: MediaCategory, source: &str) -> MediaAsset {
    MediaAsset::new(id, format!("Asset {id}"), kind, source, category)
}

fn merge_records(initial: &[ContentRecord], workspace: &mut ContentWorkspace) -> Vec<ContentRecord> {
    let delta = workspace.take_pending_changes().expect("pending changes");
    let mut records = initial.to_vec();
    for (kind, id) in delta.deletes {
        records.retain(|record| !(record.kind == kind && record.id == id));
    }
    for record in delta.upserts {
        if let Some(position) = records
            .iter()
            .position(|existing| existing.kind == record.kind && existing.id == record.id)
        {
            records[position] = record;
        } else {
            records.push(record);
        }
    }
    records
}

#[test]
fn media_library_categories_and_background_precedence_match_reference() {
    let mut workspace = ContentWorkspace::seed();
    let mut initial: Vec<ContentRecord> = workspace
        .take_pending_changes()
        .expect("seed")
        .upserts;
    let image = sample_asset(
        "vault-image",
        MediaAssetKind::Image,
        MediaCategory::Backgrounds,
        "/tmp/bg-image.png",
    );
    let video = sample_asset(
        "vault-video",
        MediaAssetKind::Video,
        MediaCategory::Backgrounds,
        "/tmp/bg-loop.mp4",
    );
    let foreground = sample_asset(
        "vault-clip",
        MediaAssetKind::Video,
        MediaCategory::Videos,
        "/tmp/clip.mp4",
    );
    workspace.install_media_asset(image.clone()).expect("install image");
    workspace.install_media_asset(video.clone()).expect("install video");
    workspace.install_media_asset(foreground.clone()).expect("install clip");
    let model = workspace.read_model();
    assert_eq!(model.media_assets.len(), 3);
    assert!(model
        .media_assets
        .iter()
        .any(|asset| asset.id == "vault-image" && asset.category == MediaCategory::Backgrounds));
    assert!(model
        .media_assets
        .iter()
        .any(|asset| asset.id == "vault-clip" && asset.category == MediaCategory::Videos));

    // Presenting a foreground video creates a textless pure-media slide that
    // takes priority over all service layers and never inherits theme blur.
    let media_presentation = workspace
        .add_media_asset_to_service("vault-video", None, false)
        .expect("media presentation");
    let model = workspace.read_model();
    let presentation = model
        .presentations
        .iter()
        .find(|presentation| presentation.id == media_presentation)
        .expect("media presentation");
    let slide = presentation.slides.first().expect("media slide");
    assert!(slide.elements.is_empty());
    assert!(slide_is_pure_media(slide));
    assert!(slide.background_media.is_some());
    let theme = model.themes.iter().find(|theme| theme.id == model.active_theme_id).unwrap();
    let effective = resolve_effective_background(
        Some(slide),
        theme,
        None,
        Some(&MediaBackground::from_asset(&image)),
    )
    .expect("effective media");
    assert_eq!(effective.source, "/tmp/bg-loop.mp4");
    assert_eq!(effective.kind, MediaAssetKind::Video);
    assert_eq!(effective.origin, BackgroundOrigin::Slide);
    assert!(effective.is_pure_media);
    let mut blurred_theme = theme.clone();
    blurred_theme.blur_amount = 24.0;
    assert_eq!(theme_background_blur(&blurred_theme, Some(&effective)), 0.0);

    // Create a decorative presentation with a Theme background and apply the
    // item, global and slide layers in turn.
    let presentation_id = workspace
        .create_presentation("Background Layer Test")
        .expect("presentation");
    let service_id = workspace
        .create_service("Background Layers", None)
        .expect("service");
    let _ = service_id;
    let item_id = workspace
        .add_presentation_to_service(&presentation_id, None)
        .expect("add presentation item");
    workspace
        .launch_service_item(Some(&item_id))
        .expect("launch item");
    workspace
        .set_item_background(None, Some(MediaBackground::from_asset(&image)))
        .expect("item background");
    let model = workspace.read_model();
    assert_eq!(
        model
            .runtime
            .preview_item_background()
            .map(|layer| layer.source.as_str()),
        Some("/tmp/bg-image.png")
    );
    let selected_service = model
        .services
        .iter()
        .find(|service| service.id == model.selected_service_id.as_deref().unwrap_or(""))
        .unwrap();
    assert_eq!(
        selected_service
            .items
            .iter()
            .find(|item| item.id == item_id)
            .and_then(|item| item.background.as_ref())
            .map(|layer| layer.source.as_str()),
        Some("/tmp/bg-image.png")
    );
    let slide = model.runtime.preview_slide().expect("preview slide");
    let effective = resolve_effective_background(
        Some(slide),
        model.runtime.preview_theme(),
        model.runtime.preview_item_background(),
        model.runtime.global_background(),
    )
    .expect("item effective background");
    assert_eq!(effective.origin, BackgroundOrigin::Item);
    assert!(!effective.is_pure_media);

    // Every-slide layer clears item/decorative slide layers but preserves the
    // textless foreground media slide created above.
    workspace
        .set_global_background(Some(MediaBackground::from_asset(&video)))
        .expect("global background");
    let model = workspace.read_model();
    assert_eq!(
        model.runtime.global_background().map(|layer| layer.source.as_str()),
        Some("/tmp/bg-loop.mp4")
    );
    assert!(model.runtime.preview_item_background().is_none());
    let selected_service = model
        .services
        .iter()
        .find(|service| service.id == model.selected_service_id.as_deref().unwrap_or(""))
        .unwrap();
    assert!(selected_service
        .items
        .iter()
        .find(|item| item.id == item_id)
        .unwrap()
        .background
        .is_none());
    let preview_slide = model.runtime.preview_slide().expect("preview slide");
    assert!(matches!(preview_slide.background, Background::Theme));
    let effective = resolve_effective_background(
        Some(preview_slide),
        model.runtime.preview_theme(),
        model.runtime.preview_item_background(),
        model.runtime.global_background(),
    )
    .expect("global effective background");
    assert_eq!(effective.origin, BackgroundOrigin::Global);
    assert!(effective.is_video());
    let pure_media = model
        .presentations
        .iter()
        .find(|presentation| presentation.id == media_presentation)
        .and_then(|presentation| presentation.slides.first())
        .expect("pure media slide preserved");
    assert!(slide_is_pure_media(pure_media));

    // Slide-level background wins over global.
    workspace
        .set_slide_media_background(None, Some(MediaBackground::from_asset(&image)))
        .expect("slide background");
    let model = workspace.read_model();
    let slide = model.runtime.preview_slide().expect("preview slide");
    assert!(slide.background_media.is_some());
    let effective = resolve_effective_background(
        Some(slide),
        model.runtime.preview_theme(),
        model.runtime.preview_item_background(),
        model.runtime.global_background(),
    )
    .expect("slide effective background");
    assert_eq!(effective.origin, BackgroundOrigin::Slide);
    assert_eq!(effective.source, "/tmp/bg-image.png");

    // Clear all backgrounds restores the theme and decorative slide layer.
    workspace.clear_all_backgrounds();
    let model = workspace.read_model();
    assert!(model.runtime.global_background().is_none());
    assert!(model.runtime.preview_item_background().is_none());
    assert!(model
        .runtime
        .preview_slide()
        .is_some_and(|slide| matches!(slide.background, Background::Theme)));
    let preserved = model
        .presentations
        .iter()
        .find(|presentation| presentation.id == media_presentation)
        .and_then(|presentation| presentation.slides.first())
        .expect("pure media preserved");
    assert!(slide_is_pure_media(preserved));

    // Persist and reload: media assets and global background survive.
    workspace
        .set_global_background(Some(MediaBackground::from_asset(&video)))
        .expect("global background again");
    let records = merge_records(&initial, &mut workspace);
    initial.clear();
    let reloaded = ContentWorkspace::from_records(&records).expect("reload");
    let model = reloaded.read_model();
    assert_eq!(model.media_assets.len(), 3);
    assert_eq!(
        model.runtime.global_background().map(|layer| layer.source.as_str()),
        Some("/tmp/bg-loop.mp4")
    );

    // Deleting an asset clears service layers pointing at it.
    let mut workspace = reloaded;
    workspace
        .delete_media_asset("vault-video")
        .expect("delete asset");
    let model = workspace.read_model();
    assert!(model.media_assets.iter().all(|asset| asset.id != "vault-video"));
    assert!(model.runtime.global_background().is_none());
}

#[test]
fn media_catalog_validation_rejects_empty_fields() {
    let mut workspace = ContentWorkspace::seed();
    let invalid = MediaAsset::new(
        "vault-empty",
        "",
        MediaAssetKind::Image,
        "/tmp/x.png",
        MediaCategory::Images,
    );
    assert!(workspace.install_media_asset(invalid).is_err());
    let invalid_background = MediaBackground {
        source: "  ".to_owned(),
        kind: MediaAssetKind::Image,
        asset_id: None,
    };
    assert!(workspace.set_global_background(Some(invalid_background)).is_err());
}
