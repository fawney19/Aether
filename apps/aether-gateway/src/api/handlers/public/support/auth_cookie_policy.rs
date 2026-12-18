use super::auth::{auth_refresh_cookie_name, auth_refresh_cookie_secure};
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Response};
use std::net::SocketAddr;
use url::Url;

pub(super) fn finalize_refresh_cookie(
    mut response: Response<Body>,
    headers: &HeaderMap,
    host_header: Option<&str>,
    remote_addr: &SocketAddr,
) -> Response<Body> {
    if !response.headers().contains_key(header::SET_COOKIE) {
        return response;
    }
    let cookie_name = auth_refresh_cookie_name();
    let explicit_secure = std::env::var("AUTH_REFRESH_COOKIE_SECURE").ok();
    let public_base_url = std::env::var("AETHER_PUBLIC_BASE_URL")
        .ok()
        .or_else(|| std::env::var("PUBLIC_BASE_URL").ok());
    let secure = refresh_cookie_secure_for_request(
        headers,
        host_header,
        crate::api::headers::trusted_proxy_ip(remote_addr.ip()),
        explicit_secure.as_deref(),
        public_base_url.as_deref(),
        auth_refresh_cookie_secure(),
    );
    let cookies = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|cookie| rewrite_refresh_cookie(cookie, &cookie_name, secure))
        .collect::<Vec<_>>();
    response.headers_mut().remove(header::SET_COOKIE);
    for cookie in cookies {
        response.headers_mut().append(header::SET_COOKIE, cookie);
    }
    response
}

fn refresh_cookie_secure_for_request(
    headers: &HeaderMap,
    host_header: Option<&str>,
    trusted_proxy: bool,
    explicit_secure: Option<&str>,
    public_base_url: Option<&str>,
    fallback_secure: bool,
) -> bool {
    if let Some(value) = explicit_secure {
        return !value.trim().eq_ignore_ascii_case("false");
    }

    let origin = single_header(headers, header::ORIGIN.as_str()).and_then(parse_origin);
    let public_url = public_base_url.and_then(parse_http_url);
    let forwarded_proto = trusted_proxy.then(|| forwarded_proto(headers)).flatten();
    if origin.as_ref().is_some_and(|url| url.scheme() == "https")
        || public_url
            .as_ref()
            .is_some_and(|url| url.scheme() == "https")
        || forwarded_proto == Some("https")
    {
        return true;
    }
    if trusted_proxy && headers.contains_key("x-forwarded-proto") {
        return forwarded_proto != Some("http");
    }
    if public_url
        .as_ref()
        .is_some_and(|url| url.scheme() == "http")
    {
        return false;
    }
    if let (Some(origin), Some(host)) = (origin, host_header) {
        let request_origin = parse_origin(&format!("{}://{host}", origin.scheme()));
        if request_origin.is_some_and(|url| url.origin() == origin.origin()) {
            return false;
        }
    }
    fallback_secure
}

fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?.trim();
    (values.next().is_none() && !value.is_empty()).then_some(value)
}

fn parse_origin(value: &str) -> Option<Url> {
    let url = parse_http_url(value)?;
    (url.path() == "/").then_some(url)
}

fn parse_http_url(value: &str) -> Option<Url> {
    let url = Url::parse(value.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn forwarded_proto(headers: &HeaderMap) -> Option<&'static str> {
    let value = headers
        .get_all("x-forwarded-proto")
        .iter()
        .next_back()?
        .to_str()
        .ok()?
        .rsplit(',')
        .next()?
        .trim();
    if value.eq_ignore_ascii_case("https") {
        Some("https")
    } else if value.eq_ignore_ascii_case("http") {
        Some("http")
    } else {
        None
    }
}

fn rewrite_refresh_cookie(cookie: &HeaderValue, cookie_name: &str, secure: bool) -> HeaderValue {
    let Ok(value) = cookie.to_str() else {
        return cookie.clone();
    };
    let mut attributes = value.split(';').map(str::trim);
    let Some(pair) = attributes.next() else {
        return cookie.clone();
    };
    if pair.split_once('=').map(|(name, _)| name) != Some(cookie_name) {
        return cookie.clone();
    }
    let secure =
        secure || cookie_name.starts_with("__Secure-") || cookie_name.starts_with("__Host-");
    let mut parts = vec![pair.to_string()];
    for attribute in attributes {
        if attribute.eq_ignore_ascii_case("Secure") {
            continue;
        }
        if !secure
            && attribute.split_once('=').is_some_and(|(name, value)| {
                name.trim().eq_ignore_ascii_case("SameSite")
                    && value.trim().eq_ignore_ascii_case("None")
            })
        {
            parts.push("SameSite=Lax".to_string());
        } else {
            parts.push(attribute.to_string());
        }
    }
    if secure {
        parts.push("Secure".to_string());
    }
    let Ok(mut rewritten) = HeaderValue::from_str(&parts.join("; ")) else {
        return cookie.clone();
    };
    rewritten.set_sensitive(cookie.is_sensitive());
    rewritten
}

#[cfg(test)]
mod tests;
