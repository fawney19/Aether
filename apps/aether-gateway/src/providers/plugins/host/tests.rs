use super::*;

#[test]
fn plugin_host_query_is_scoped_to_each_operation() {
    let query = "summary=true&limit=100&offset=23&source=official&version=2&extra=1&offset=-1";
    for (action, expected) in [
        (
            HostAction::Installed,
            Some("summary=true&limit=100&offset=23"),
        ),
        (
            HostAction::Catalog,
            Some("summary=true&limit=100&offset=23"),
        ),
        (
            HostAction::Version {
                id: "a",
                version: "1",
            },
            Some("source=official"),
        ),
        (
            HostAction::Uninstall {
                id: "a",
                version: "1",
                require_inactive: true,
            },
            None,
        ),
        (HostAction::Repositories, None),
    ] {
        let mut url = url::Url::parse("http://localhost/").unwrap();
        action.append_query(&mut url, query);
        assert_eq!(url.query(), expected);
    }
}

#[tokio::test]
async fn plugin_host_body_limit_accepts_exactly_the_limit_and_rejects_larger_replies() {
    for (size, ok) in [(4, true), (5, false)] {
        let mut reply = reqwest::Response::from(http::Response::new(vec![0u8; size]));
        let result = read_host_body(&mut reply, 4).await;
        assert_eq!(result.is_ok(), ok);
        if let Err(err) = result {
            assert_eq!(err.status, StatusCode::BAD_GATEWAY);
        }
    }
}
