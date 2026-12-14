use crate::GatewayError;

mod relay;
pub(crate) use relay::{executor_url, planner_url, supported_relay_format};

pub(crate) const RELAY_ID_HEADER: &str = "x-aether-provider-plugin-id";
pub(crate) const TOKEN_HEADER: &str = "x-aether-plugin-token";

pub(crate) fn valid_plugin_id(value: &str) -> bool {
    value.len() <= 64
        && value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(crate) fn host_base_url() -> Result<url::Url, GatewayError> {
    #[cfg(test)]
    if let Some((host, _)) = TEST_HOST.with_borrow(Clone::clone) {
        return Ok(host);
    }
    std::env::var("AETHER_PROVIDER_PLUGIN_HOST")
        .ok()
        .and_then(|host| url::Url::parse(&host).ok())
        .filter(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.path() == "/"
        })
        .ok_or_else(|| GatewayError::Internal("Provider plugin host is not configured".into()))
}

pub(crate) fn host_token() -> Result<String, GatewayError> {
    #[cfg(test)]
    if let Some((_, token)) = TEST_HOST.with_borrow(Clone::clone) {
        return Ok(token);
    }
    std::env::var("AETHER_PROVIDER_PLUGIN_TOKEN")
        .ok()
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| {
            GatewayError::Internal("Provider plugin host token is not configured".into())
        })
}

#[cfg(test)]
thread_local! {
    static TEST_HOST: std::cell::RefCell<Option<(url::Url,String)>> = const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
pub(crate) struct TestHost(std::marker::PhantomData<std::rc::Rc<()>>);
#[cfg(test)]
pub(crate) async fn test_host(host: &url::Url, token: &str) -> TestHost {
    TEST_HOST.set(Some((host.clone(), token.into())));
    TestHost(Default::default())
}
#[cfg(test)]
impl Drop for TestHost {
    fn drop(&mut self) {
        TEST_HOST.set(None);
    }
}
