-- Phase 3 durable content: presentations, songs, services, themes, service
-- templates, installed Bible translations and workspace metadata. Payloads
-- are versioned JSON documents; schema_version allows forward migrations
-- without changing the row identity (kind, id).
CREATE TABLE content_documents (
    kind TEXT NOT NULL CHECK (length(kind) > 0),
    id TEXT NOT NULL CHECK (length(id) > 0),
    schema_version INTEGER NOT NULL CHECK (schema_version >= 1),
    data TEXT NOT NULL CHECK (length(data) > 0),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (kind, id)
) WITHOUT ROWID;

CREATE INDEX idx_content_documents_kind ON content_documents (kind);
