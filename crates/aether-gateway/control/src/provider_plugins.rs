//! Shared grammar for provider plugin management. Classification and dispatch
//! must agree on both the operation and the path parameters.
use http::Method;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginRoute<'a> {
    Installed,
    Catalog,
    Repositories,
    Capabilities { id: &'a str },
    Impact { id: &'a str },
    Version { id: &'a str, version: &'a str },
    Register,
    Install,
    Activate { id: &'a str },
    Uninstall { id: &'a str, version: &'a str },
    UninstallAll { id: &'a str },
}

impl<'a> PluginRoute<'a> {
    pub fn parse(method: &Method, path: &'a str) -> Option<Self> {
        let suffix = path.strip_prefix("/api/admin/provider-plugins")?;
        if suffix.is_empty() {
            return (*method == Method::GET).then_some(Self::Installed);
        }
        let mut segments = suffix.strip_prefix('/')?.split('/');
        let first = segments.next().filter(|segment| !segment.is_empty())?;
        let second = segments.next();
        let third = segments.next();
        if segments.next().is_some() || third == Some("") {
            return None;
        }
        Some(match (method, first, second, third) {
            (&Method::GET, "catalog", None, None) => Self::Catalog,
            (&Method::GET, "repositories", None, None) => Self::Repositories,
            (&Method::GET, id, Some("capabilities"), None) => Self::Capabilities { id },
            (&Method::GET, id, Some("impact"), None) => Self::Impact { id },
            (&Method::GET, id, Some("versions"), Some(version)) => Self::Version { id, version },
            (&Method::POST, "repositories", None, None) => Self::Register,
            (&Method::POST, "install", None, None) => Self::Install,
            (&Method::POST, id, Some("activate"), None) => Self::Activate { id },
            (&Method::DELETE, id, None, None) => Self::UninstallAll { id },
            (&Method::DELETE, id, Some("versions"), Some(version)) => {
                Self::Uninstall { id, version }
            }
            _ => return None,
        })
    }

    pub fn kind(self) -> &'static str {
        match self {
            Self::Installed => "list_plugins",
            Self::Catalog => "list_plugin_catalog",
            Self::Repositories => "list_plugin_repositories",
            Self::Capabilities { .. } => "plugin_capabilities",
            Self::Impact { .. } => "plugin_impact",
            Self::Version { .. } => "plugin_version_details",
            Self::Register => "register_plugin_repository",
            Self::Install => "install_plugin",
            Self::Activate { .. } => "activate_plugin",
            Self::Uninstall { .. } => "uninstall_plugin",
            Self::UninstallAll { .. } => "uninstall_plugin_all_versions",
        }
    }

    pub fn requires_binding_lock(self) -> bool {
        matches!(
            self,
            Self::Activate { .. } | Self::Uninstall { .. } | Self::UninstallAll { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_identify_targets_without_reinterpreting_path_segments() {
        for (method, suffix, expected) in [
            (Method::GET, "", PluginRoute::Installed),
            (Method::GET, "/catalog", PluginRoute::Catalog),
            (Method::GET, "/repositories", PluginRoute::Repositories),
            (
                Method::GET,
                "/p/capabilities",
                PluginRoute::Capabilities { id: "p" },
            ),
            (Method::GET, "/p/impact", PluginRoute::Impact { id: "p" }),
            (
                Method::GET,
                "/p/versions/v1",
                PluginRoute::Version {
                    id: "p",
                    version: "v1",
                },
            ),
            (Method::POST, "/repositories", PluginRoute::Register),
            (Method::POST, "/install", PluginRoute::Install),
            (
                Method::POST,
                "/p/activate",
                PluginRoute::Activate { id: "p" },
            ),
            (
                Method::DELETE,
                "/p/versions/v1",
                PluginRoute::Uninstall {
                    id: "p",
                    version: "v1",
                },
            ),
            (Method::DELETE, "/p", PluginRoute::UninstallAll { id: "p" }),
        ] {
            let path = format!("/api/admin/provider-plugins{suffix}");
            assert_eq!(PluginRoute::parse(&method, &path), Some(expected));
            assert_eq!(
                expected.requires_binding_lock(),
                method == Method::DELETE || suffix.ends_with("/activate")
            );
        }
        for suffix in [
            "s",
            "/",
            "//activate",
            "/p/versions/",
            "/p/versions/v1/extra",
            "/p/",
        ] {
            for method in [Method::GET, Method::POST, Method::DELETE] {
                let path = format!("/api/admin/provider-plugins{suffix}");
                assert_eq!(PluginRoute::parse(&method, &path), None);
            }
        }
    }
}
