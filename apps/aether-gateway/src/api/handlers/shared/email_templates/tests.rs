use super::*;
use std::collections::BTreeMap;

#[test]
fn renderer_escapes_values_without_regex_replacement_expansion() {
    let variables = BTreeMap::from([(String::from("app_name"), String::from("$1<&"))]);
    let rendered = render_admin_email_template_html("<p>{{app_name}}</p>", &variables)
        .expect("normal template should render");
    assert_eq!(rendered, "<p>$1&lt;&amp;</p>");
}

#[test]
fn renderer_rejects_control_bytes_and_expansion_bombs() {
    let controls = render_admin_email_template_html("<p>bad\u{0001}</p>", &BTreeMap::new());
    assert!(controls.is_err());

    let template = "{{value}}".repeat(100_000);
    let variables = BTreeMap::from([(String::from("value"), "x".repeat(64))]);
    let error = render_admin_email_template_html(&template, &variables)
        .expect_err("rendered output must remain bounded");
    assert!(format!("{error:?}").contains("exceeds"));
}
