use larascraper::{FetchBuilder, Proxy};

#[test]
fn a_plain_address_is_used_as_is() {
    assert_eq!(
        FetchBuilder::normalize_proxy("203.0.113.10:8080"),
        Proxy {
            url: Some("203.0.113.10:8080".to_owned()),
            user: None,
            pass: None,
        }
    );
    assert_eq!(
        FetchBuilder::normalize_proxy("socks5://h:1080").url.as_deref(),
        Some("socks5://h:1080")
    );
}

#[test]
fn inline_credentials_are_split_out_of_the_url() {
    let proxy = FetchBuilder::normalize_proxy("http://user:secret@203.0.113.11:8080");

    assert_eq!(proxy.url.as_deref(), Some("http://203.0.113.11:8080"));
    assert_eq!(proxy.user.as_deref(), Some("user"));
    assert_eq!(proxy.pass.as_deref(), Some("secret"));
}

#[test]
fn a_schemeless_address_does_not_gain_a_scheme() {
    let proxy = FetchBuilder::normalize_proxy("user:secret@203.0.113.11:8080");

    assert_eq!(proxy.url.as_deref(), Some("203.0.113.11:8080"));
    assert_eq!(proxy.user.as_deref(), Some("user"));
    assert_eq!(proxy.pass.as_deref(), Some("secret"));
}

#[test]
fn percent_encoded_credentials_are_decoded() {
    let proxy = FetchBuilder::normalize_proxy("http://us%40er:p%3Aw%2Fd@h:1");

    assert_eq!(proxy.user.as_deref(), Some("us@er"));
    assert_eq!(proxy.pass.as_deref(), Some("p:w/d"));
    assert_eq!(proxy.url.as_deref(), Some("http://h:1"));
}

#[test]
fn a_user_without_a_password_keeps_none() {
    let proxy = FetchBuilder::normalize_proxy("http://only@h:1");

    assert_eq!(proxy.user.as_deref(), Some("only"));
    assert_eq!(proxy.pass, None);
}

#[test]
fn the_array_spelling_is_accepted_untouched() {
    let proxy = FetchBuilder::normalize_proxy(Proxy::new("203.0.113.13:8080").auth("user", "secret"));

    assert_eq!(proxy.url.as_deref(), Some("203.0.113.13:8080"));
    assert_eq!(proxy.user.as_deref(), Some("user"));
    assert_eq!(proxy.pass.as_deref(), Some("secret"));
}
