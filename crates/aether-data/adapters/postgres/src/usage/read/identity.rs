pub(in crate::usage) const USAGE_PROVIDER_IDENTITY_FILTER_SQL: &str = r#" AND (
      (
        BTRIM(COALESCE("usage".provider_id, '')) <> ''
        AND lower(BTRIM(COALESCE("usage".provider_id, ''))) NOT IN ('unknown', 'unknow', 'pending')
      )
      OR (
        BTRIM(COALESCE("usage".provider_name, '')) <> ''
        AND lower(BTRIM(COALESCE("usage".provider_name, ''))) NOT IN ('unknown', 'unknow', 'pending')
      )
    )"#;
pub(in crate::usage) const USAGE_RAW_PROVIDER_GROUP_KEY_SQL: &str = r#"CASE
      WHEN BTRIM(COALESCE("usage".provider_id, '')) = ''
        OR lower(BTRIM(COALESCE("usage".provider_id, ''))) IN ('unknown', 'unknow', 'pending')
      THEN BTRIM("usage".provider_name)
      ELSE BTRIM("usage".provider_id)
    END"#;
pub(in crate::usage) const USAGE_RAW_PROVIDER_DISPLAY_NAME_SQL: &str = r#"CASE
      WHEN BTRIM(COALESCE("usage".provider_name, '')) = ''
        OR lower(BTRIM(COALESCE("usage".provider_name, ''))) IN ('unknown', 'unknow', 'pending')
      THEN NULL
      ELSE BTRIM("usage".provider_name)
    END"#;
pub(in crate::usage) const USAGE_PROVIDER_IDENTITY_SOURCE_SQL: &str = r#"CASE
      WHEN BTRIM(COALESCE("usage".provider_id, '')) <> ''
        AND lower(BTRIM(COALESCE("usage".provider_id, ''))) NOT IN ('unknown', 'unknow', 'pending')
      THEN 'provider_id'
      WHEN BTRIM(COALESCE("usage".provider_name, '')) <> ''
        AND lower(BTRIM(COALESCE("usage".provider_name, ''))) NOT IN ('unknown', 'unknow', 'pending')
      THEN 'legacy_name'
      ELSE NULL
    END"#;
pub(in crate::usage) const USAGE_PROVIDER_IDENTITY_JOIN_SQL: &str = r#"  LEFT JOIN providers AS provider_by_id
    ON BTRIM(COALESCE("usage".provider_id, '')) <> ''
   AND lower(BTRIM(COALESCE("usage".provider_id, ''))) NOT IN ('unknown', 'unknow', 'pending')
   AND provider_by_id.id = BTRIM("usage".provider_id)"#;
pub(in crate::usage) const USAGE_RESOLVED_PROVIDER_GROUP_KEY_SQL: &str = r#"COALESCE(
      provider_by_id.id,
      CASE
        WHEN BTRIM(COALESCE("usage".provider_id, '')) = ''
          OR lower(BTRIM(COALESCE("usage".provider_id, ''))) IN ('unknown', 'unknow', 'pending')
        THEN NULL
        ELSE BTRIM("usage".provider_id)
      END,
      CASE
        WHEN BTRIM(COALESCE("usage".provider_name, '')) = ''
          OR lower(BTRIM(COALESCE("usage".provider_name, ''))) IN ('unknown', 'unknow', 'pending')
        THEN NULL
        ELSE BTRIM("usage".provider_name)
      END
    )"#;
pub(in crate::usage) const USAGE_RESOLVED_PROVIDER_DISPLAY_NAME_SQL: &str = r#"COALESCE(
      provider_by_id.name,
      CASE
        WHEN BTRIM(COALESCE("usage".provider_name, '')) = ''
          OR lower(BTRIM(COALESCE("usage".provider_name, ''))) IN ('unknown', 'unknow', 'pending')
        THEN NULL
        ELSE BTRIM("usage".provider_name)
      END
    )"#;
