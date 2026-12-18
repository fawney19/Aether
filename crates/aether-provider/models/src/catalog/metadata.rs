use serde_json::Value;

pub fn merge_upstream_metadata(current: Option<&Value>, incoming: &Value) -> Value {
    let mut merged = current
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let Some(incoming_object) = incoming.as_object() else {
        return Value::Object(merged);
    };

    for (namespace, value) in incoming_object {
        let mut next_value = value.clone();
        if let (Some(next_namespace), Some(old_namespace)) = (
            next_value.as_object_mut(),
            merged.get(namespace).and_then(Value::as_object),
        ) {
            if namespace.eq_ignore_ascii_case("antigravity") {
                for field in ["quota_groups", "quota_groups_updated_at"] {
                    if !next_namespace.contains_key(field) {
                        if let Some(value) = old_namespace.get(field) {
                            next_namespace.insert(field.to_string(), value.clone());
                        }
                    }
                }
            }
            if let (Some(new_quota), Some(old_quota)) = (
                next_namespace
                    .get_mut("quota_by_model")
                    .and_then(Value::as_object_mut),
                old_namespace
                    .get("quota_by_model")
                    .and_then(Value::as_object),
            ) {
                for (model_id, new_info) in new_quota.iter_mut() {
                    let Some(new_info_object) = new_info.as_object_mut() else {
                        continue;
                    };
                    let Some(old_info_object) = old_quota.get(model_id).and_then(Value::as_object)
                    else {
                        continue;
                    };
                    if !new_info_object.contains_key("reset_time") {
                        if let Some(reset_time) = old_info_object.get("reset_time") {
                            new_info_object.insert("reset_time".to_string(), reset_time.clone());
                        }
                    }
                }
            }
        }
        merged.insert(namespace.clone(), next_value);
    }

    Value::Object(merged)
}

pub fn model_catalog_upstream_metadata(
    provider_type: &str,
    cached_models: &[Value],
) -> Option<Value> {
    provider_type.trim().eq_ignore_ascii_case("codex").then(|| {
        let cards = aether_ai_formats::effective_codex_model_cards(cached_models);
        aether_ai_formats::build_codex_model_catalog_metadata(&cards)
    })
}

pub fn upstream_metadata_namespace_updates(
    current: Option<&Value>,
    incoming: &Value,
) -> Vec<(String, Value)> {
    let Some(incoming) = incoming.as_object() else {
        return Vec::new();
    };
    let merged = merge_upstream_metadata(current, &Value::Object(incoming.clone()));
    incoming
        .keys()
        .filter_map(|namespace| {
            merged
                .get(namespace)
                .cloned()
                .map(|value| (namespace.clone(), value))
        })
        .collect()
}
