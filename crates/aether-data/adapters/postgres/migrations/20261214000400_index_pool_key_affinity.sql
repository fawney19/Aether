-- no-transaction
-- A backward LRU scan would reverse priority and ID on equal timestamps.
CREATE INDEX CONCURRENTLY IF NOT EXISTS ix_pool_key_affinity
    ON public.provider_api_keys (provider_id, last_used_at DESC NULLS LAST, internal_priority, id)
    WHERE is_active IS TRUE;
