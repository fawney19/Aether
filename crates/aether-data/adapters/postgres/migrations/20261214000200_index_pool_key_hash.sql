-- no-transaction
-- Load balance seeks by seed and wraps at most once.
CREATE INDEX CONCURRENTLY IF NOT EXISTS ix_pool_key_hash
    ON public.provider_api_keys (provider_id, (md5(id::text) COLLATE "C"), id)
    WHERE is_active IS TRUE;
