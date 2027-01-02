//! Service planning: services, templates, ordered items and notes.
//!
//! A service item references a song, Bible passage, presentation or media
//! file. Execution is deliberately separate: the content workspace resolves a
//! launch target into the Preview/Program workflow so planning data never owns
//! live production state.

use serde::{Deserialize, Serialize};

use crate::bible::BiblePassage;
use crate::error::{ContentError, invalid, not_found};
use crate::media::MediaBackground;
use crate::presentation::new_id;

/// Service item kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceItemKind {
    /// Song.
    Song,
    /// Bible passage.
    BiblePassage,
    /// Presentation.
    Presentation,
    /// Announcement.
    Announcement,
    /// Sermon section.
    Sermon,
    /// Media reference.
    Media,
    /// Prayer.
    Prayer,
    /// Countdown opener.
    Countdown,
    /// Section heading.
    Header,
    /// Benediction.
    Benediction,
}

impl ServiceItemKind {
    /// All kinds in selector order.
    pub const ALL: [Self; 10] = [
        Self::Song,
        Self::BiblePassage,
        Self::Presentation,
        Self::Announcement,
        Self::Sermon,
        Self::Media,
        Self::Prayer,
        Self::Countdown,
        Self::Header,
        Self::Benediction,
    ];

    /// Operator-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Song => "Song",
            Self::BiblePassage => "Bible passage",
            Self::Presentation => "Presentation",
            Self::Announcement => "Announcement",
            Self::Sermon => "Sermon",
            Self::Media => "Media",
            Self::Prayer => "Prayer",
            Self::Countdown => "Countdown",
            Self::Header => "Section",
            Self::Benediction => "Benediction",
        }
    }

    /// Stable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Song => "song",
            Self::BiblePassage => "bible_passage",
            Self::Presentation => "presentation",
            Self::Announcement => "announcement",
            Self::Sermon => "sermon",
            Self::Media => "media",
            Self::Prayer => "prayer",
            Self::Countdown => "countdown",
            Self::Header => "header",
            Self::Benediction => "benediction",
        }
    }

    /// Parse a stable identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "song" => Some(Self::Song),
            "bible_passage" | "scripture" => Some(Self::BiblePassage),
            "presentation" => Some(Self::Presentation),
            "announcement" => Some(Self::Announcement),
            "sermon" => Some(Self::Sermon),
            "media" => Some(Self::Media),
            "prayer" => Some(Self::Prayer),
            "countdown" => Some(Self::Countdown),
            "header" => Some(Self::Header),
            "benediction" => Some(Self::Benediction),
            _ => None,
        }
    }
}

/// Source referenced by a service item, when it points at library content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServiceItemSource {
    /// Song reference, optionally with a specific arrangement.
    Song {
        /// Song identifier.
        song_id: String,
        /// Arrangement identifier, or `None` for the song default.
        arrangement_id: Option<String>,
    },
    /// Bible passage reference.
    Bible {
        /// Passage selection. The text is resolved from the installed library
        /// at launch time, so switching translations does not corrupt plans.
        passage: BiblePassage,
    },
    /// Presentation identifier.
    Presentation {
        /// Presentation identifier.
        presentation_id: String,
    },
    /// Presentation to be generated from the resolved source at launch time.
    Generate {
        /// What should be generated.
        generator: ServiceGenerator,
    },
    /// Media file reference.
    Media {
        /// Local or application-relative path.
        path: String,
    },
}

/// Generated content kinds that can be launched from a service item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceGenerator {
    /// Generate slides from the referenced song or Bible passage.
    FromSource,
    /// Produce a simple title/countdown slide.
    TitleCard,
}

/// One planned item in a service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceItem {
    /// Stable item identifier.
    pub id: String,
    /// Item kind.
    pub kind: ServiceItemKind,
    /// Display title.
    pub title: String,
    /// Supporting detail shown in the plan.
    pub detail: String,
    /// Planned duration in minutes; zero means unspecified.
    pub duration_minutes: u16,
    /// Cue owner or team.
    pub cue: String,
    /// Operator notes for this item.
    pub notes: String,
    /// Optional linked library source.
    pub source: Option<ServiceItemSource>,
    /// Optional item-level service background behind every slide of this item.
    #[serde(default)]
    pub background: Option<MediaBackground>,
}

impl ServiceItem {
    /// Build a service item.
    #[must_use]
    pub fn new(kind: ServiceItemKind, title: impl Into<String>) -> Self {
        Self {
            id: new_id("svcitem"),
            kind,
            title: title.into(),
            detail: String::new(),
            duration_minutes: 0,
            cue: String::new(),
            notes: String::new(),
            source: None,
            background: None,
        }
    }

    /// Build a song item referencing a song.
    #[must_use]
    pub fn song(
        song_id: impl Into<String>,
        title: impl Into<String>,
        arrangement_id: Option<String>,
    ) -> Self {
        let mut item = Self::new(ServiceItemKind::Song, title);
        item.source = Some(ServiceItemSource::Song {
            song_id: song_id.into(),
            arrangement_id,
        });
        item
    }

    /// Build a Bible passage item.
    #[must_use]
    pub fn bible(passage: BiblePassage, translation_label: impl Into<String>) -> Self {
        let mut item = Self::new(ServiceItemKind::BiblePassage, passage.reference());
        item.detail = translation_label.into();
        item.source = Some(ServiceItemSource::Bible { passage });
        item
    }

    /// Build a presentation item.
    #[must_use]
    pub fn presentation(presentation_id: impl Into<String>, title: impl Into<String>) -> Self {
        let mut item = Self::new(ServiceItemKind::Presentation, title);
        item.source = Some(ServiceItemSource::Presentation {
            presentation_id: presentation_id.into(),
        });
        item
    }

    /// Build a media reference item.
    #[must_use]
    pub fn media(path: impl Into<String>, title: impl Into<String>) -> Self {
        let path = path.into();
        let mut item = Self::new(ServiceItemKind::Media, title);
        item.detail = path.clone();
        item.source = Some(ServiceItemSource::Media { path });
        item
    }

    /// Validate this item.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for missing titles or malformed source
    /// references.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.id.trim().is_empty() {
            return Err(invalid("service item id must not be empty"));
        }
        if self.title.trim().is_empty() {
            return Err(invalid("service item title must not be empty"));
        }
        if let Some(background) = &self.background {
            background.validate()?;
        }
        match (&self.kind, &self.source) {
            (ServiceItemKind::Song, Some(ServiceItemSource::Song { song_id, .. }))
                if song_id.trim().is_empty() =>
            {
                Err(invalid("song service item requires a song id"))
            }
            (ServiceItemKind::BiblePassage, Some(ServiceItemSource::Bible { passage }))
                if passage.start_verse == 0 || passage.end_verse < passage.start_verse =>
            {
                Err(invalid("Bible service item has an invalid verse range"))
            }
            (
                ServiceItemKind::Presentation,
                Some(ServiceItemSource::Presentation { presentation_id }),
            ) if presentation_id.trim().is_empty() => Err(invalid(
                "presentation service item requires a presentation id",
            )),
            (ServiceItemKind::Media, Some(ServiceItemSource::Media { path }))
                if path.trim().is_empty() =>
            {
                Err(invalid("media service item requires a path"))
            }
            (ServiceItemKind::Header, _) if self.title.trim().is_empty() => {
                Err(invalid("section heading requires a title"))
            }
            _ => Ok(()),
        }
    }
}

/// A service plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    /// Stable service identifier.
    pub id: String,
    /// Service title.
    pub title: String,
    /// Optional date/time label in ISO 8601 form.
    pub scheduled_for: Option<String>,
    /// Service-wide notes.
    pub notes: String,
    /// Ordered items.
    pub items: Vec<ServiceItem>,
    /// Template this service was instantiated from, when any.
    pub template_id: Option<String>,
    /// Creation timestamp.
    pub created_at: String,
    /// Modification timestamp.
    pub updated_at: String,
}

impl Service {
    /// Build an empty service.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        let now = crate::presentation::now_utc();
        Self {
            id: new_id("service"),
            title: title.into(),
            scheduled_for: None,
            notes: String::new(),
            items: Vec::new(),
            template_id: None,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    /// Validate identifiers and items.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for empty titles, duplicate item ids
    /// or invalid items.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.id.trim().is_empty() {
            return Err(invalid("service id must not be empty"));
        }
        if self.title.trim().is_empty() {
            return Err(invalid("service title must not be empty"));
        }
        let mut ids = std::collections::HashSet::new();
        for item in &self.items {
            item.validate()?;
            if !ids.insert(item.id.as_str()) {
                return Err(invalid(format!(
                    "service contains duplicate item id {}",
                    item.id
                )));
            }
        }
        Ok(())
    }

    /// Add an item at the end or after a specific item.
    pub fn insert_item(&mut self, item: ServiceItem, after_item_id: Option<&str>) {
        let position = after_item_id
            .and_then(|id| self.items.iter().position(|existing| existing.id == id))
            .map(|index| index + 1)
            .unwrap_or(self.items.len());
        self.items.insert(position, item);
        self.touch();
    }

    /// Remove an item by identifier, returning it.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn remove_item(&mut self, item_id: &str) -> Result<ServiceItem, ContentError> {
        let index = self
            .items
            .iter()
            .position(|item| item.id == item_id)
            .ok_or_else(|| not_found(format!("service item {item_id}")))?;
        let item = self.items.remove(index);
        self.touch();
        Ok(item)
    }

    /// Move an item to a new index, clamping to the valid range.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn move_item(&mut self, item_id: &str, new_index: usize) -> Result<(), ContentError> {
        let from = self
            .items
            .iter()
            .position(|item| item.id == item_id)
            .ok_or_else(|| not_found(format!("service item {item_id}")))?;
        let item = self.items.remove(from);
        let target = new_index.min(self.items.len());
        self.items.insert(target, item);
        self.touch();
        Ok(())
    }

    /// Replace the item order with an explicit permutation.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for an incomplete or unknown order.
    pub fn reorder_items(&mut self, order: &[String]) -> Result<(), ContentError> {
        if order.len() != self.items.len() {
            return Err(invalid("reorder must list every service item exactly once"));
        }
        let mut remaining = self.items.clone();
        let mut ordered = Vec::with_capacity(order.len());
        for id in order {
            let Some(index) = remaining.iter().position(|item| &item.id == id) else {
                return Err(invalid(format!(
                    "reorder references unknown or duplicate item {id:?}"
                )));
            };
            ordered.push(remaining.remove(index));
        }
        self.items = ordered;
        self.touch();
        Ok(())
    }

    /// Replace an item with a validated edit of the same id.
    ///
    /// # Errors
    ///
    /// Returns a not-found or validation error.
    pub fn update_item(&mut self, updated: ServiceItem) -> Result<(), ContentError> {
        updated.validate()?;
        let item = self
            .items
            .iter_mut()
            .find(|item| item.id == updated.id)
            .ok_or_else(|| not_found(format!("service item {}", updated.id)))?;
        *item = updated;
        self.touch();
        Ok(())
    }

    /// Total planned duration in minutes.
    #[must_use]
    pub fn total_duration_minutes(&self) -> u32 {
        self.items
            .iter()
            .map(|item| u32::from(item.duration_minutes))
            .sum()
    }

    /// Set service-level notes.
    pub fn set_notes(&mut self, notes: impl Into<String>) {
        self.notes = notes.into();
        self.touch();
    }

    /// Find an item.
    #[must_use]
    pub fn item(&self, item_id: &str) -> Option<&ServiceItem> {
        self.items.iter().find(|item| item.id == item_id)
    }

    fn touch(&mut self) {
        self.updated_at = crate::presentation::now_utc();
    }
}

/// One item inside a service template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceTemplateItem {
    /// Item kind.
    pub kind: ServiceItemKind,
    /// Default title.
    pub title: String,
    /// Default detail.
    pub detail: String,
    /// Default duration in minutes.
    pub duration_minutes: u16,
    /// Default cue owner.
    pub cue: String,
}

impl ServiceTemplateItem {
    /// Build a template item.
    #[must_use]
    pub fn new(kind: ServiceItemKind, title: impl Into<String>, duration_minutes: u16) -> Self {
        Self {
            kind,
            title: title.into(),
            detail: String::new(),
            duration_minutes,
            cue: String::new(),
        }
    }

    fn to_item(&self) -> ServiceItem {
        let mut item = ServiceItem::new(self.kind, self.title.clone());
        item.detail = self.detail.clone();
        item.duration_minutes = self.duration_minutes;
        item.cue = self.cue.clone();
        if self.kind == ServiceItemKind::Media {
            item.source = Some(ServiceItemSource::Media {
                path: self.detail.clone(),
            });
        }
        item
    }
}

/// Reusable service template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceTemplate {
    /// Stable template identifier.
    pub id: String,
    /// Template name.
    pub name: String,
    /// Description.
    pub description: String,
    /// Items to create.
    pub items: Vec<ServiceTemplateItem>,
    /// Built-in marker.
    pub builtin: bool,
}

impl ServiceTemplate {
    /// Validate the template.
    ///
    /// # Errors
    ///
    /// Returns [`ContentError::Invalid`] for missing names or empty item titles.
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.id.trim().is_empty() || self.name.trim().is_empty() {
            return Err(invalid("template id and name must not be empty"));
        }
        if self.items.is_empty() {
            return Err(invalid("template must contain at least one item"));
        }
        if self.items.iter().any(|item| item.title.trim().is_empty()) {
            return Err(invalid("template item titles must not be empty"));
        }
        Ok(())
    }

    /// Instantiate a service with fresh service/item identifiers.
    ///
    /// # Errors
    ///
    /// Returns a validation error.
    pub fn instantiate(&self, title: impl Into<String>) -> Result<Service, ContentError> {
        self.validate()?;
        let mut service = Service::new(title);
        service.template_id = Some(self.id.clone());
        for template_item in &self.items {
            service.items.push(template_item.to_item());
        }
        service.validate()?;
        Ok(service)
    }
}

/// Built-in service templates.
#[must_use]
pub fn builtin_service_templates() -> Vec<ServiceTemplate> {
    vec![
        ServiceTemplate {
            id: "template-sunday".to_owned(),
            name: "Sunday Service".to_owned(),
            description: "Welcome, worship, sermon and closing".to_owned(),
            items: vec![
                ServiceTemplateItem::new(
                    ServiceItemKind::Announcement,
                    "Welcome and announcements",
                    5,
                ),
                ServiceTemplateItem::new(ServiceItemKind::Song, "Worship set", 25),
                ServiceTemplateItem::new(ServiceItemKind::BiblePassage, "Psalm 23:1-6", 5),
                ServiceTemplateItem::new(ServiceItemKind::Sermon, "Sermon", 35),
                ServiceTemplateItem::new(ServiceItemKind::Prayer, "Prayer", 5),
                ServiceTemplateItem::new(ServiceItemKind::Benediction, "Benediction", 2),
            ],
            builtin: true,
        },
        ServiceTemplate {
            id: "template-prayer".to_owned(),
            name: "Prayer Meeting".to_owned(),
            description: "Short devotional with extended prayer".to_owned(),
            items: vec![
                ServiceTemplateItem::new(ServiceItemKind::Announcement, "Welcome", 3),
                ServiceTemplateItem::new(ServiceItemKind::Song, "Praise", 12),
                ServiceTemplateItem::new(ServiceItemKind::BiblePassage, "Psalm 1:1-3", 8),
                ServiceTemplateItem::new(ServiceItemKind::Prayer, "Prayer", 25),
                ServiceTemplateItem::new(ServiceItemKind::Benediction, "Benediction", 2),
            ],
            builtin: true,
        },
        ServiceTemplate {
            id: "template-media".to_owned(),
            name: "Media Night".to_owned(),
            description: "Announcements, media presentation and reflection".to_owned(),
            items: vec![
                ServiceTemplateItem::new(ServiceItemKind::Header, "Opening", 1),
                ServiceTemplateItem::new(ServiceItemKind::Media, "Opening video", 4),
                ServiceTemplateItem::new(
                    ServiceItemKind::Presentation,
                    "Featured presentation",
                    20,
                ),
                ServiceTemplateItem::new(ServiceItemKind::Sermon, "Reflection", 15),
                ServiceTemplateItem::new(ServiceItemKind::Benediction, "Closing", 2),
            ],
            builtin: true,
        },
        ServiceTemplate {
            id: "template-midweek".to_owned(),
            name: "Midweek Service".to_owned(),
            description: "Midweek prayer, worship and Bible study".to_owned(),
            items: vec![
                ServiceTemplateItem::new(
                    ServiceItemKind::Announcement,
                    "Midweek Prayer & Study Welcome",
                    3,
                ),
                ServiceTemplateItem::new(ServiceItemKind::Song, "Worship", 15),
                ServiceTemplateItem::new(ServiceItemKind::BiblePassage, "Scripture Focus", 10),
                ServiceTemplateItem::new(ServiceItemKind::Prayer, "Prayer", 15),
                ServiceTemplateItem::new(ServiceItemKind::Benediction, "Closing", 2),
            ],
            builtin: true,
        },
        ServiceTemplate {
            id: "template-youth".to_owned(),
            name: "Youth Worship Night".to_owned(),
            description: "Pre-service countdown, worship and message".to_owned(),
            items: vec![
                ServiceTemplateItem::new(
                    ServiceItemKind::Countdown,
                    "Youth Night Countdown (5 Min)",
                    5,
                ),
                ServiceTemplateItem::new(ServiceItemKind::Song, "Worship Set", 25),
                ServiceTemplateItem::new(ServiceItemKind::Sermon, "Message", 20),
                ServiceTemplateItem::new(ServiceItemKind::Announcement, "Next Steps", 3),
                ServiceTemplateItem::new(ServiceItemKind::Benediction, "Closing", 2),
            ],
            builtin: true,
        },
        ServiceTemplate {
            id: "template-funeral".to_owned(),
            name: "Funeral Service".to_owned(),
            description: "Comfort, scripture, remembrance and committal".to_owned(),
            items: vec![
                ServiceTemplateItem::new(ServiceItemKind::Announcement, "Celebration of Life", 4),
                ServiceTemplateItem::new(
                    ServiceItemKind::BiblePassage,
                    "Scripture Comfort: Psalm 23:1-6",
                    6,
                ),
                ServiceTemplateItem::new(ServiceItemKind::Song, "Comfort and Hope", 12),
                ServiceTemplateItem::new(ServiceItemKind::Sermon, "Reflection", 12),
                ServiceTemplateItem::new(ServiceItemKind::Prayer, "Prayer", 8),
                ServiceTemplateItem::new(ServiceItemKind::Benediction, "Committal", 3),
            ],
            builtin: true,
        },
        ServiceTemplate {
            id: "template-wedding".to_owned(),
            name: "Wedding Ceremony".to_owned(),
            description: "Processional, vows, message and recessional".to_owned(),
            items: vec![
                ServiceTemplateItem::new(
                    ServiceItemKind::Announcement,
                    "Wedding Ceremony Welcome",
                    3,
                ),
                ServiceTemplateItem::new(ServiceItemKind::Song, "Processional", 5),
                ServiceTemplateItem::new(ServiceItemKind::BiblePassage, "1 Corinthians 13:4-7", 5),
                ServiceTemplateItem::new(ServiceItemKind::Sermon, "Message", 12),
                ServiceTemplateItem::new(ServiceItemKind::Prayer, "Prayer", 4),
                ServiceTemplateItem::new(ServiceItemKind::Song, "Recessional", 5),
            ],
            builtin: true,
        },
        ServiceTemplate {
            id: "template-conference".to_owned(),
            name: "Conference Event".to_owned(),
            description: "Session welcome, worship, keynote and closing".to_owned(),
            items: vec![
                ServiceTemplateItem::new(ServiceItemKind::Announcement, "Conference Welcome", 4),
                ServiceTemplateItem::new(ServiceItemKind::Song, "Worship", 20),
                ServiceTemplateItem::new(ServiceItemKind::Sermon, "Keynote Session", 40),
                ServiceTemplateItem::new(ServiceItemKind::Announcement, "Session Announcements", 4),
                ServiceTemplateItem::new(ServiceItemKind::Prayer, "Closing Prayer", 5),
            ],
            builtin: true,
        },
    ]
}

/// Service library plus selection and templates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceLibrary {
    /// Planned services.
    pub services: Vec<Service>,
    /// Service templates.
    pub templates: Vec<ServiceTemplate>,
    /// Selected service identifier.
    pub selected_service_id: Option<String>,
    /// Selected item identifier.
    pub selected_item_id: Option<String>,
}

impl Default for ServiceLibrary {
    fn default() -> Self {
        Self {
            services: Vec::new(),
            templates: builtin_service_templates(),
            selected_service_id: None,
            selected_item_id: None,
        }
    }
}

impl ServiceLibrary {
    /// Create a service from a template or as an empty plan, and select it.
    ///
    /// # Errors
    ///
    /// Returns a not-found template error or validation error.
    pub fn create_service(
        &mut self,
        title: impl Into<String>,
        template_id: Option<&str>,
    ) -> Result<String, ContentError> {
        let title = title.into();
        let service = if let Some(template_id) = template_id {
            let template = self
                .templates
                .iter()
                .find(|template| template.id == template_id)
                .ok_or_else(|| not_found(format!("service template {template_id}")))?;
            template.instantiate(title)?
        } else {
            Service::new(title)
        };
        service.validate()?;
        let id = service.id.clone();
        self.services.push(service);
        self.selected_service_id = Some(id.clone());
        self.selected_item_id = None;
        Ok(id)
    }

    /// Create a service by saving an already constructed object (used by
    /// project import).
    ///
    /// # Errors
    ///
    /// Returns a conflict or validation error.
    pub fn insert_service(&mut self, service: Service) -> Result<(), ContentError> {
        service.validate()?;
        if self
            .services
            .iter()
            .any(|existing| existing.id == service.id)
        {
            return Err(ContentError::Conflict(format!(
                "service {} already exists",
                service.id
            )));
        }
        self.services.push(service);
        Ok(())
    }

    /// Selected service.
    #[must_use]
    pub fn selected_service(&self) -> Option<&Service> {
        let id = self.selected_service_id.as_deref()?;
        self.services.iter().find(|service| service.id == id)
    }

    /// Selected service, mutably.
    pub fn selected_service_mut(&mut self) -> Result<&mut Service, ContentError> {
        let id = self
            .selected_service_id
            .clone()
            .ok_or_else(|| ContentError::Empty("no service is selected".to_owned()))?;
        self.services
            .iter_mut()
            .find(|service| service.id == id)
            .ok_or_else(|| not_found(format!("service {id}")))
    }

    /// Select a service and clear the selected item.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn select_service(&mut self, service_id: &str) -> Result<(), ContentError> {
        if !self.services.iter().any(|service| service.id == service_id) {
            return Err(not_found(format!("service {service_id}")));
        }
        self.selected_service_id = Some(service_id.to_owned());
        self.selected_item_id = None;
        Ok(())
    }

    /// Delete a service, moving selection to the first remaining service.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn delete_service(&mut self, service_id: &str) -> Result<(), ContentError> {
        let Some(index) = self
            .services
            .iter()
            .position(|service| service.id == service_id)
        else {
            return Err(not_found(format!("service {service_id}")));
        };
        self.services.remove(index);
        if self.selected_service_id.as_deref() == Some(service_id) {
            self.selected_service_id = self.services.first().map(|service| service.id.clone());
            self.selected_item_id = None;
        }
        Ok(())
    }

    /// Add an item to the selected service.
    ///
    /// # Errors
    ///
    /// Returns a validation or selection error.
    pub fn add_item(
        &mut self,
        item: ServiceItem,
        after_item_id: Option<&str>,
    ) -> Result<String, ContentError> {
        item.validate()?;
        let service = self.selected_service_mut()?;
        if service.items.iter().any(|existing| existing.id == item.id) {
            return Err(ContentError::Conflict(format!(
                "service already contains item {}",
                item.id
            )));
        }
        let id = item.id.clone();
        service.insert_item(item, after_item_id);
        self.selected_item_id = Some(id.clone());
        Ok(id)
    }

    /// Remove an item from the selected service.
    ///
    /// # Errors
    ///
    /// Returns a not-found or selection error.
    pub fn remove_item(&mut self, item_id: &str) -> Result<(), ContentError> {
        let next_item = {
            let service = self.selected_service_mut()?;
            service.remove_item(item_id)?;
            service.items.first().map(|item| item.id.clone())
        };
        if self.selected_item_id.as_deref() == Some(item_id) {
            self.selected_item_id = next_item;
        }
        Ok(())
    }

    /// Move an item in the selected service.
    ///
    /// # Errors
    ///
    /// Returns a not-found or selection error.
    pub fn move_item(&mut self, item_id: &str, new_index: usize) -> Result<(), ContentError> {
        self.selected_service_mut()?.move_item(item_id, new_index)
    }

    /// Reorder every item in the selected service.
    ///
    /// # Errors
    ///
    /// Returns a validation, not-found or selection error.
    pub fn reorder_items(&mut self, order: &[String]) -> Result<(), ContentError> {
        self.selected_service_mut()?.reorder_items(order)
    }

    /// Update one item in the selected service.
    ///
    /// # Errors
    ///
    /// Returns a validation, not-found or selection error.
    pub fn update_item(&mut self, item: ServiceItem) -> Result<(), ContentError> {
        self.selected_service_mut()?.update_item(item)
    }

    /// Select an item in the selected service.
    ///
    /// # Errors
    ///
    /// Returns a not-found error.
    pub fn select_item(&mut self, item_id: &str) -> Result<(), ContentError> {
        let service = self
            .selected_service()
            .ok_or_else(|| ContentError::Empty("no service is selected".to_owned()))?;
        if !service.items.iter().any(|item| item.id == item_id) {
            return Err(not_found(format!("service item {item_id}")));
        }
        self.selected_item_id = Some(item_id.to_owned());
        Ok(())
    }

    /// Add a custom template.
    ///
    /// # Errors
    ///
    /// Returns a conflict or validation error.
    pub fn insert_template(&mut self, template: ServiceTemplate) -> Result<(), ContentError> {
        template.validate()?;
        if self
            .templates
            .iter()
            .any(|existing| existing.id == template.id)
        {
            return Err(ContentError::Conflict(format!(
                "template {} already exists",
                template.id
            )));
        }
        self.templates.push(template);
        Ok(())
    }

    /// Delete a template. Built-in templates are protected.
    ///
    /// # Errors
    ///
    /// Returns a not-found or invalid error.
    pub fn delete_template(&mut self, template_id: &str) -> Result<(), ContentError> {
        let Some(template) = self
            .templates
            .iter()
            .find(|template| template.id == template_id)
        else {
            return Err(not_found(format!("service template {template_id}")));
        };
        if template.builtin {
            return Err(invalid("built-in service templates cannot be deleted"));
        }
        self.templates.retain(|template| template.id != template_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library_with_service() -> ServiceLibrary {
        let mut library = ServiceLibrary::default();
        library
            .create_service("Sunday Morning", Some("template-sunday"))
            .expect("create");
        library
    }

    #[test]
    fn templates_instantiate_with_fresh_ids() {
        let template = &builtin_service_templates()[0];
        let first = template.instantiate("One").expect("one");
        let second = template.instantiate("Two").expect("two");
        assert_eq!(first.items.len(), template.items.len());
        assert_ne!(first.id, second.id);
        assert!(
            first
                .items
                .iter()
                .all(|item| second.items.iter().all(|other| item.id != other.id))
        );
        assert_eq!(first.template_id.as_deref(), Some(template.id.as_str()));
    }

    #[test]
    fn items_can_be_added_reordered_moved_and_removed() {
        let mut library = library_with_service();
        let template = library.templates[0].clone();
        let service = library.selected_service().expect("selected");
        assert_eq!(service.items.len(), template.items.len());
        let items: Vec<String> = service.items.iter().map(|item| item.id.clone()).collect();
        let last = items.last().expect("last").clone();
        library.move_item(&last, 0).expect("move");
        assert_eq!(
            library.selected_service().expect("selected").items[0].id,
            last
        );
        let mut order: Vec<String> = library
            .selected_service()
            .expect("selected")
            .items
            .iter()
            .map(|item| item.id.clone())
            .collect();
        order.swap(0, 1);
        library.reorder_items(&order).expect("reorder");
        let service = library.selected_service().expect("selected");
        assert_eq!(service.items[0].id, order[0]);
        let removed = service.items[0].id.clone();
        library.remove_item(&removed).expect("remove");
        assert!(
            library
                .selected_service()
                .expect("selected")
                .items
                .iter()
                .all(|item| item.id != removed)
        );
    }

    #[test]
    fn all_required_item_kinds_validate() {
        let passage = BiblePassage {
            translation_id: "bible-asv".to_owned(),
            book: "John".to_owned(),
            chapter: 3,
            start_verse: 16,
            end_verse: 17,
        };
        let items = vec![
            ServiceItem::song("song-1", "Grace", None),
            ServiceItem::bible(passage, "ASV"),
            ServiceItem::presentation("pres-1", "Welcome"),
            ServiceItem::new(ServiceItemKind::Announcement, "Notices"),
            ServiceItem::new(ServiceItemKind::Sermon, "Hope"),
            ServiceItem::media("media/welcome.mp4", "Welcome video"),
            ServiceItem::new(ServiceItemKind::Prayer, "Prayer"),
        ];
        for item in items {
            item.validate().unwrap_or_else(|error| panic!("{error}"));
        }
        let bad = ServiceItem::song("", "Bad", None);
        bad.validate().expect_err("empty song id");
    }

    #[test]
    fn service_notes_and_duration_totals() {
        let mut library = library_with_service();
        let service = library.selected_service_mut().expect("selected");
        service.set_notes("Arrive early");
        assert_eq!(service.notes, "Arrive early");
        assert_eq!(service.total_duration_minutes(), 77);
        assert!(service.validate().is_ok());
    }

    #[test]
    fn selection_moves_after_deletion() {
        let mut library = library_with_service();
        let first = library.selected_service_id.clone().expect("selected");
        let second = library
            .create_service("Evening", None)
            .expect("create second");
        library.select_service(&first).expect("select first");
        library.delete_service(&first).expect("delete");
        assert_eq!(
            library.selected_service_id.as_deref(),
            Some(second.as_str())
        );
        assert!(library.selected_service().is_some());
        assert!(library.delete_service("missing").is_err());
    }

    #[test]
    fn builtin_templates_are_protected() {
        let mut library = ServiceLibrary::default();
        let before = library.templates.len();
        assert!(library.delete_template("template-sunday").is_err());
        assert_eq!(library.templates.len(), before);
        let custom = ServiceTemplate {
            id: "template-custom".to_owned(),
            name: "Custom".to_owned(),
            description: String::new(),
            items: vec![ServiceTemplateItem::new(
                ServiceItemKind::Prayer,
                "Prayer",
                10,
            )],
            builtin: false,
        };
        library.insert_template(custom).expect("insert");
        library
            .delete_template("template-custom")
            .expect("delete custom");
        assert_eq!(library.templates.len(), before);
    }
}
