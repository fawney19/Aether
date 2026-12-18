//! Native HTTP plugin identifiers, declared capabilities and binding policy.
//! Kept independent of the host, admin API, execution plans and persistence.
use serde::Deserialize;

pub const BINDING_FIELD: &str = "provider_plugin_id";
pub const GEMINI: &str = "gemini:generate_content";

pub fn supports_provider_type(provider_type: &str) -> bool {
    matches!(provider_type, "custom" | "codex")
}

/// Codex keeps its built-in templates for other operations.
pub fn uses_plugin_endpoint(provider_type: &str, format: &str) -> bool {
    match provider_type {
        "custom" => true,
        "codex" => format == "openai:responses",
        _ => false,
    }
}

pub fn valid_plugin_id(value: &str) -> bool {
    value.len() <= 64
        && value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn valid_version(value: &str) -> bool {
    value.len() <= 64
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn supported_relay_format(format: &str) -> bool {
    matches!(
        format,
        "openai:chat" | "openai:responses" | "claude:messages" | GEMINI
    )
}

#[derive(Deserialize)]
pub struct PluginRelease {
    pub version: String,
    pub formats: Vec<String>,
    kind: Option<String>,
    provider_type: Option<String>,
    #[serde(default)]
    provider_type_inferred: bool,
    auth: Option<PluginAuth>,
    capabilities: Option<PluginCapabilities>,
}

#[derive(Deserialize)]
struct PluginAuth {
    profile: String,
}

#[derive(Deserialize)]
struct PluginCapabilities {
    stream: bool,
    #[serde(default)]
    websocket: bool,
    #[serde(default)]
    model_discovery: bool,
    #[serde(default)]
    quota_query: bool,
}

impl PluginRelease {
    pub fn supports_format(&self, format: &str) -> bool {
        self.formats.iter().any(|f| f == format)
    }

    pub fn check_provider_type(&self, provider_type: &str) -> Result<(), &'static str> {
        if !supports_provider_type(provider_type) {
            return Err("Provider plugins require a custom or Codex provider");
        }
        match (self.kind.as_deref(), self.provider_type.as_deref()) {
            // Old hosts omit both fields. New hosts identify releases signed before
            // the provider type contract so existing custom and Codex bindings still work.
            (None, None) => {}
            (Some("provider"), Some(declared @ ("codex" | "custom")))
                if self.provider_type_inferred || declared == provider_type => {}
            _ => return Err("Plugin does not declare support for this provider type"),
        }
        // Old hosts may omit these fields. An inferred profile preserves legacy bindings.
        let expected = if provider_type == "codex" {
            "codex_oauth"
        } else {
            "api_key"
        };
        if !self.provider_type_inferred && self.auth.as_ref().is_some_and(|a| a.profile != expected)
        {
            return Err("Plugin authentication does not match the provider account");
        }
        if self
            .capabilities
            .as_ref()
            .is_some_and(|c| !c.stream || c.websocket || c.model_discovery || c.quota_query)
        {
            return Err("Provider plugin v1 only supports HTTP and SSE");
        }
        if self.formats.is_empty()
            || self.formats.iter().enumerate().any(|(i, format)| {
                !supported_relay_format(format) || self.formats[..i].contains(format)
            })
        {
            return Err("Plugin must declare distinct supported native formats");
        }
        if provider_type == "codex" && !self.supports_format("openai:responses") {
            return Err("Codex requires a plugin with openai:responses support");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_match_host_contract() {
        assert!(valid_plugin_id(&"a".repeat(64)));
        assert!(!valid_plugin_id(&"a".repeat(65)));
        assert!(valid_plugin_id("gemini-v2"));
        assert!(valid_version("1.2.0-beta_1"));
        assert!(!valid_version(&"1".repeat(65)));
        for invalid in ["", "A/B", "..", "-suffix", " example"] {
            assert!(!valid_plugin_id(invalid));
            assert!(!valid_version(invalid));
        }
    }

    #[test]
    fn plugin_formats_cover_native_http_only() {
        let release = |formats| PluginRelease {
            version: "1".into(),
            formats,
            kind: Some("provider".into()),
            provider_type: Some("custom".into()),
            provider_type_inferred: false,
            auth: None,
            capabilities: None,
        };
        for format in ["openai:chat", "openai:responses", "claude:messages", GEMINI] {
            assert!(release(vec![format.into()])
                .check_provider_type("custom")
                .is_ok());
            assert!(release(vec![format.into(), format.into()])
                .check_provider_type("custom")
                .is_err());
            assert!(uses_plugin_endpoint("custom", format));
            assert_eq!(
                uses_plugin_endpoint("codex", format),
                format == "openai:responses"
            );
        }
        assert!(release(vec!["other".into()])
            .check_provider_type("custom")
            .is_err());
    }
}
