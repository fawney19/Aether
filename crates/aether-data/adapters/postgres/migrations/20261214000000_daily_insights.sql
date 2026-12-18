-- Published in the same transaction as an overview hour. No user identifiers.
-- Check both revision and timestamp when reading. A previous writer, or a
-- removed and rebuilt state row, must not silently reuse an older result.
CREATE TABLE IF NOT EXISTS public.analytics_hourly_totals (
    bucket_start timestamptz PRIMARY KEY,
    source_revision bigint NOT NULL,
    published_at timestamptz NOT NULL DEFAULT now(),
    metrics jsonb NOT NULL
);

-- Reporting budgets only. These rows do not participate in request authorization.
CREATE TABLE IF NOT EXISTS public.analytics_monthly_budgets (
    scope_kind text NOT NULL CHECK (scope_kind IN ('installation', 'personal')),
    owner_id text NOT NULL,
    month_start date NOT NULL CHECK (EXTRACT(day FROM month_start) = 1),
    amount_usd numeric(20,8) NOT NULL CHECK (amount_usd > 0),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (scope_kind, owner_id, month_start),
    CHECK ((scope_kind = 'installation') = (owner_id = ''))
);

-- Append-only by API key. A later edit must not relabel past request costs.
-- Null project and department together represent an explicit unassignment.
CREATE TABLE IF NOT EXISTS public.analytics_key_assignments (
    api_key_id varchar(36) NOT NULL,
    effective_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    project varchar(64),
    department varchar(64),
    PRIMARY KEY (api_key_id, effective_at)
);
