-- Slice VI8 (ADR 0016): full-text retrieval over collected content. The
-- 'simple' configuration does no stemming, so English, Hindi and Hinglish
-- titles all match on their words. Vectors (pgvector) are deferred until
-- measured recall says they are needed (plan §9.3).
ALTER TABLE content_items ADD COLUMN search tsvector GENERATED ALWAYS AS
    (to_tsvector('simple', coalesce(title, '') || ' ' || coalesce(description, ''))) STORED;
CREATE INDEX content_items_search ON content_items USING gin (search);
