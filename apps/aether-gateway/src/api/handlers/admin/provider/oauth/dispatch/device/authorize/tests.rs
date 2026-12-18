use super::build_windsurf_authorization_url;

#[test]
fn windsurf_authorization_url_includes_login_option() {
    let url = build_windsurf_authorization_url(
        "https://windsurf.com/windsurf/signin?state=session-1",
        "github",
    );

    let parsed = url::Url::parse(&url).expect("url should parse");
    let params = parsed
        .query_pairs()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(params.get("state").map(String::as_str), Some("session-1"));
    assert_eq!(
        params.get("login_option").map(String::as_str),
        Some("github")
    );
}
