-- no-transaction
-- Read the oldest key first, including the never-used group.
CREATE INDEX CONCURRENTLY IF NOT EXISTS ix_pool_key_lru
    ON public.provider_api_keys (provider_id, last_used_at ASC NULLS FIRST, internal_priority, id)
    WHERE is_active IS TRUE;
