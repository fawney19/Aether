-- no-transaction
-- Single-account mode uses recency inside a priority, then key ID.
CREATE INDEX CONCURRENTLY IF NOT EXISTS ix_pool_key_single
    ON public.provider_api_keys (provider_id, internal_priority, last_used_at DESC NULLS LAST, id)
    WHERE is_active IS TRUE;
