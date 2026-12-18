-- no-transaction
-- Index only the reporting projection, never the live requests table.
CREATE INDEX CONCURRENTLY IF NOT EXISTS ix_stats_overview_hourly_owner
  ON public.stats_overview_hourly (projection_version, (dimensions->>'credential_owner_id'), bucket_start);
