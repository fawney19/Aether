use super::{AdminJsonFieldState, AdminTypedObjectPatch};
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize)]
struct ExamplePatchPayload {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
}

#[test]
fn admin_typed_object_patch_tracks_field_presence() {
    let patch = AdminTypedObjectPatch::<ExamplePatchPayload>::from_object(
        json!({
            "description": null,
            "enabled": true,
        })
        .as_object()
        .cloned()
        .expect("object"),
    )
    .expect("patch");

    assert_eq!(patch.payload.description, None);
    assert_eq!(patch.payload.enabled, Some(true));
    assert!(patch.contains("description"));
    assert!(patch.is_null("description"));
    assert!(patch.contains("enabled"));
    assert!(!patch.is_null("enabled"));
    assert_eq!(
        patch.into_parts().0.state("missing_field"),
        AdminJsonFieldState::Missing
    );
}
