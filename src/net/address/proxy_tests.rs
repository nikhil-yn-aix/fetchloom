use std::ffi::OsString;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;
use crate::source::recorded::block_on;

#[test]
fn proxy_verdicts_are_cached_and_typed_origins_skip_preflight() {
    for private in [false, true] {
        let lookups = Arc::new(AtomicUsize::new(0));
        let seen = lookups.clone();
        let proxies = Proxies::with_lookup("http://127.0.0.1:9", move |name, _| {
            assert_eq!(name, "inward.invalid");
            seen.fetch_add(1, Ordering::SeqCst);
            Box::pin(
                async move { private.then(|| "name resolves to a private address".to_owned()) },
            )
        });
        let typed = Typed::default();
        let url = Url::parse("https://inward.invalid/file").unwrap();
        block_on(async {
            for _ in 0..2 {
                assert_eq!(proxies.check(&url, &typed).await.is_err(), private);
            }
            assert_eq!(lookups.load(Ordering::SeqCst), 1);
            typed.add(&Url::parse("https://INWARD.invalid:8443/typed").unwrap());
            let typed_url = Url::parse("https://inward.invalid:8443/file").unwrap();
            assert!(proxies.check(&typed_url, &typed).await.is_ok());
            assert_eq!(
                lookups.load(Ordering::SeqCst),
                1,
                "a typed origin is not looked up"
            );
            // the host's other origins are not typed, so the verdict on the name still holds
            assert_eq!(proxies.check(&url, &typed).await.is_err(), private);
        });
    }
}

/// a name this machine cannot look up goes to the proxy, as where only the proxy resolves names,
/// a cdn's included, unless it looks like a host of a private network, as
/// metadata.google.internal does; then only the exact origin a person gave goes, and the refusal
/// offers no command that lists it, since only the proxy knows where it leads.
#[test]
fn a_name_only_the_proxy_can_look_up_goes_unless_it_looks_internal() {
    let unknown = || std::io::Error::new(std::io::ErrorKind::NotFound, "Name or service not known");
    let address = |text: &str| -> SocketAddr { text.parse().unwrap() };
    let name = "metadata.google.internal";
    for (found, expected) in [
        (Err(unknown()), Looked::Unknown),
        (Ok(Vec::new()), Looked::Unknown),
        (Ok(vec![address("8.8.8.8:80")]), Looked::Public),
        (
            Ok(vec![address("8.8.8.8:80"), address("169.254.169.254:80")]),
            Looked::Private(
                "metadata.google.internal resolves to the private address 169.254.169.254, and a proxy would reach it"
                    .to_owned(),
                true,
            ),
        ),
    ] {
        assert_eq!(looked(name, found), expected);
    }
    let proxies = Proxies::with_lookup("http://127.0.0.1:9", |_, _| Box::pin(async { None }));
    for unseen in [name, "objects.githubusercontent.example"] {
        proxies.lock().insert(unseen.to_owned(), Looked::Unknown);
    }
    let typed = Typed::default();
    let check = |link: &str| block_on(proxies.check(&Url::parse(link).unwrap(), &typed));
    assert!(check("https://objects.githubusercontent.example/release.csv").is_ok());
    let link = "https://metadata.google.internal/computeMetadata/v1/";
    let refused = check(link).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "this machine cannot look up metadata.google.internal, a name of a private network, so only the proxy knows where it leads"
    );
    assert_eq!(refused.no_command, Some(NoCommand::Unseen));
    let help = crate::net::failure::refused(&Url::parse(link).unwrap(), &refused)
        .help
        .unwrap_or_default();
    assert!(!help.contains("allowed_origins http"), "{help}");
    assert!(!help.contains("FETCHLOOM_ALLOWED_ORIGINS"), "{help}");
    typed.add(&Url::parse("http://metadata.google.internal/").unwrap());
    assert!(check("http://metadata.google.internal/computeMetadata/v1/").is_ok());
    assert!(
        check("https://metadata.google.internal/computeMetadata/v1/").is_err(),
        "another scheme of a typed origin is not that origin"
    );
}

/// one label, or an ending kept for local or special use, looks internal; a public name's
/// last label is not mistaken for one when it only ends with the same letters.
#[test]
fn a_name_looks_internal_by_its_ending_or_its_one_label() {
    for (name, internal) in [
        ("intranet", true),
        ("metadata", true),
        ("metadata.google.internal", true),
        ("printer.local", true),
        ("router.home.arpa", true),
        ("files.lab.corp", true),
        ("nas.localdomain", true),
        ("zenodo-mirror.invalid", true),
        ("data.example.test.", true),
        ("zenodo.org", false),
        ("objects.githubusercontent.com", false),
        ("myinternal", true),
        ("data.notinternal", false),
        ("files.data.lab", false),
        ("cdn.localization.example", false),
    ] {
        assert_eq!(looks_internal(name), internal, "{name}");
    }
}

/// a proxy is shown without the login its address holds, which the carrier still knows is sent.
#[test]
fn a_proxy_is_shown_without_its_login() {
    let url = Url::parse("https://data.example.org/iris.csv").unwrap();
    for (value, shown, login) in [
        (
            "http://name:secret@proxy.example.org:8080",
            "http://proxy.example.org:8080",
            true,
        ),
        (
            "http://name@proxy.example.org:8080",
            "http://proxy.example.org:8080",
            true,
        ),
        (
            "socks5://name:secret@proxy.example.org:1080",
            "socks5://proxy.example.org:1080",
            true,
        ),
        (
            "http://proxy.example.org:8080",
            "http://proxy.example.org:8080",
            false,
        ),
    ] {
        let carrier = proxies(&[("HTTPS_PROXY", value)]).carrier(&url).unwrap();
        assert_eq!((carrier.shown.as_str(), carrier.login), (shown, login));
    }
    assert!(proxies(&[]).carrier(&url).is_none());
}

/// the environment a test gives: each variable `pairs` names, and no other.
fn env(pairs: &[(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
    let pairs = pairs.to_vec();
    move |name| {
        pairs
            .iter()
            .find(|(set, _)| *set == name)
            .map(|(_, value)| OsString::from(value))
    }
}

/// the matcher would pass such a value over and send requests around the proxy. the refusal names
/// the variable, never its login.
#[test]
fn a_proxy_setting_that_names_no_proxy_is_refused() {
    for (variable, value) in [
        ("HTTPS_PROXY", "htp:/proxy:80"),
        ("https_proxy", "ftp://proxy.lab:21"),
        ("HTTP_PROXY", " http://proxy.lab:8080"),
        ("http_proxy", "http://"),
        ("ALL_PROXY", "proxy lab"),
        ("all_proxy", "htp://name:secret@proxy.lab:80"),
    ] {
        let error = named(&env(&[(variable, value)])).unwrap_err();
        assert_eq!(error.kind, crate::error::Kind::Usage, "{variable}={value}");
        assert!(
            error.message.starts_with(&format!("{variable} is \"")),
            "{}",
            error.message
        );
        assert!(!error.message.contains("secret"), "{}", error.message);
        let help = error.help.as_deref().unwrap_or_default();
        assert!(help.contains(&format!("unset {variable}")), "{help}");
    }
}

/// what the matcher reads is accepted and an empty value is no proxy. of a pair, the variable
/// the matcher reads is the one checked: the uppercase name when it is set.
#[test]
fn a_readable_proxy_setting_is_named_by_its_variable() {
    for value in [
        "http://proxy.lab:8080",
        "proxy.lab:3128",
        "127.0.0.1:18849",
        "https://proxy.lab",
        "socks5://proxy.lab:1080",
        "http://name:secret@proxy.lab:8080",
    ] {
        let found = named(&env(&[("HTTPS_PROXY", value)])).unwrap();
        assert_eq!(found.len(), 1, "{value}");
    }
    assert_eq!(named(&env(&[("HTTPS_PROXY", "")])).unwrap(), Vec::new());
    assert_eq!(named(&env(&[])).unwrap(), Vec::new());
    let both = named(&env(&[
        ("HTTPS_PROXY", "http://upper.lab:1"),
        ("https_proxy", "htp:/lower"),
    ]))
    .unwrap();
    assert_eq!(
        both,
        [("HTTPS_PROXY", http::Uri::from_static("http://upper.lab:1/"))]
    );
}

#[test]
fn a_login_in_a_proxy_setting_is_never_shown() {
    for (value, shown) in [
        ("htp://name:secret@proxy:80", "htp://***@proxy:80"),
        ("name:secret@proxy:80", "***@proxy:80"),
        ("htp:/proxy:80", "htp:/proxy:80"),
        ("http://a@b@proxy", "http://***@proxy"),
    ] {
        assert_eq!(without_login(value), shown);
    }
}

/// the proxies a test environment sets, chosen by a matcher built from the same variables.
fn proxies(pairs: &[(&'static str, &'static str)]) -> Proxies {
    let var = env(pairs);
    let first = |pair: [&str; 2]| {
        pair.iter()
            .find_map(|name| var(name))
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    Proxies {
        matcher: Matcher::builder()
            .https(first(["HTTPS_PROXY", "https_proxy"]))
            .http(first(["HTTP_PROXY", "http_proxy"]))
            .all(first(["ALL_PROXY", "all_proxy"]))
            .no(first(["NO_PROXY", "no_proxy"]))
            .build(),
        direct: false,
        named: named(&var).unwrap(),
        looked_up: Mutex::default(),
        checked: Mutex::default(),
        test_lookup: None,
        test_probe: None,
    }
}

/// the variable is the one for the link's scheme, else `ALL_PROXY`, and the address shows no login.
/// a proxy no variable names came from the system's settings.
#[test]
fn a_proxy_is_named_by_the_variable_that_set_it() {
    let https = Url::parse("https://data.example.org/iris.csv").unwrap();
    let http = Url::parse("http://data.example.org/iris.csv").unwrap();
    let named = |proxies: &Proxies, url: &Url| {
        proxies
            .carrier(url)
            .map(|carrier| (carrier.shown, carrier.variable))
    };
    let both = proxies(&[
        ("HTTPS_PROXY", "http://name:secret@secure.lab:3128"),
        ("http_proxy", "plain.lab:8080"),
    ]);
    assert_eq!(
        named(&both, &https),
        Some(("http://secure.lab:3128".to_owned(), Some("HTTPS_PROXY")))
    );
    assert_eq!(
        named(&both, &http),
        Some(("http://plain.lab:8080".to_owned(), Some("http_proxy")))
    );
    let all = proxies(&[("ALL_PROXY", "http://all.lab:1080")]);
    for url in [&https, &http] {
        assert_eq!(
            named(&all, url),
            Some(("http://all.lab:1080".to_owned(), Some("ALL_PROXY")))
        );
    }
    let passed = proxies(&[
        ("HTTPS_PROXY", "http://secure.lab:3128"),
        ("NO_PROXY", "example.org"),
    ]);
    assert_eq!(named(&passed, &https), None);
    let system = Proxies::with_lookup("http://system.lab:8080", |_, _| Box::pin(async { None }));
    assert_eq!(
        named(&system, &https),
        Some(("http://system.lab:8080".to_owned(), None))
    );
}

/// lookups keep a proxy's private address once a request went through it, so a link to the
/// proxy's host on another port that `NO_PROXY` sends straight there would reach the proxy's
/// machine, as a request through the proxy at the same time lets it. such a link is refused before
/// it goes, whether or not one went through the proxy yet, unless a person trusted its origin.
#[test]
fn a_link_to_the_proxy_host_itself_never_goes_straight_there() {
    let mut proxies = proxies(&[
        ("HTTPS_PROXY", "http://proxy.corp.example:3128"),
        ("HTTP_PROXY", "http://proxy.corp.example:3128"),
        ("NO_PROXY", ".corp.example"),
    ]);
    proxies.test_lookup = Some(Arc::new(|_, _| Box::pin(async { None })));
    let typed = Typed::default();
    let straight = Url::parse("http://proxy.corp.example:9000/admin").unwrap();
    let carried = Url::parse("https://data.example.org/iris.csv").unwrap();
    let before = block_on(proxies.check(&straight, &typed));
    block_on(proxies.check(&carried, &typed)).unwrap();
    let after = block_on(proxies.check(&straight, &typed));
    for checked in [before, after] {
        assert_eq!(
            checked.map_err(|refused| refused.to_string()),
            Err("it asks for the proxy this machine sends requests through".to_owned())
        );
    }
    let other = Url::parse("http://files.corp.example:9000/iris.csv").unwrap();
    assert!(block_on(proxies.check(&other, &typed)).is_ok());
    typed.add(&Url::parse("http://proxy.corp.example:9000/").unwrap());
    assert!(block_on(proxies.check(&straight, &typed)).is_ok());
}

/// the proxy is checked once a request through it has waited three seconds, and the check gives up
/// five later, not after each try's connect timeout. later requests are told at once.
#[tokio::test(start_paused = true)]
async fn a_proxy_that_drops_every_packet_is_found_in_seconds() {
    let proxies = Proxies::with_probe("HTTPS_PROXY", "http://192.0.2.1:8080", |_, _| {
        Box::pin(std::future::pending())
    });
    let url = Url::parse("https://data.example.org/iris.csv").unwrap();
    let carrier = proxies.carrier(&url).unwrap();
    let start = tokio::time::Instant::now();
    let reason = proxies.watch(&carrier).await;
    assert_eq!(reason, "no connection to it opened within 5 s");
    assert_eq!(start.elapsed(), Duration::from_secs(8));
    let again = tokio::time::Instant::now();
    assert_eq!(proxies.watch(&carrier).await, reason);
    assert_eq!(proxies.unreachable(&carrier).await, Some(reason));
    assert_eq!(again.elapsed(), Duration::ZERO);
}

/// a proxy that answers its check, or a request, is left alone: the request goes on however
/// long its answer takes, and the proxy is not checked again this run.
#[tokio::test(start_paused = true)]
async fn a_proxy_that_answers_leaves_its_requests_alone() {
    for answered in [false, true] {
        let checks = Arc::new(AtomicUsize::new(0));
        let counted = checks.clone();
        let proxies = Proxies::with_probe("HTTPS_PROXY", "http://proxy.lab:8080", move |_, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Probe::Opened })
        });
        let url = Url::parse("https://data.example.org/iris.csv").unwrap();
        let carrier = proxies.carrier(&url).unwrap();
        if answered {
            proxies.reached(&carrier);
        }
        let watched = tokio::time::timeout(Duration::from_hours(1), proxies.watch(&carrier));
        assert!(watched.await.is_err(), "the watch never ends");
        assert_eq!(proxies.unreachable(&carrier).await, None);
        assert_eq!(checks.load(Ordering::SeqCst), usize::from(!answered));
    }
}

/// a proxy that answered earlier in the run and went away since, as one stopped partway through
/// a download has, is checked again once a request through it fails, so it is named rather than
/// the site behind it. a request still waiting for its answer does not check it again.
#[tokio::test(start_paused = true)]
async fn a_proxy_gone_since_it_answered_is_checked_again_once_a_request_fails() {
    let proxies = Proxies::with_probe("HTTPS_PROXY", "http://proxy.lab:8080", |_, _| {
        Box::pin(async { Probe::Failed("it refused the connection".to_owned()) })
    });
    let url = Url::parse("https://storage.googleapis.com/arxiv/1706.03762v7.pdf").unwrap();
    let carrier = proxies.carrier(&url).unwrap();
    proxies.reached(&carrier);
    assert_eq!(proxies.unreachable(&carrier).await, None);
    assert_eq!(
        proxies.unreachable_now(&carrier).await.as_deref(),
        Some("it refused the connection")
    );
}

/// a lookup of the proxy's name that failed for now says nothing about the proxy, so the
/// request goes on as before, and the next one checks again.
#[tokio::test(start_paused = true)]
async fn an_unsure_check_is_made_again() {
    let checks = Arc::new(AtomicUsize::new(0));
    let counted = checks.clone();
    let proxies = Proxies::with_probe("HTTPS_PROXY", "http://proxy.lab:8080", move |_, _| {
        counted.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Probe::Unsure })
    });
    let url = Url::parse("https://data.example.org/iris.csv").unwrap();
    let carrier = proxies.carrier(&url).unwrap();
    assert_eq!(proxies.unreachable(&carrier).await, None);
    assert_eq!(proxies.unreachable(&carrier).await, None);
    assert_eq!(checks.load(Ordering::SeqCst), 2);
}

/// a check this machine could not even send, for want of a route, a network or its own address,
/// says nothing about the proxy: the network may be gone, so the request waits for it as a direct
/// one does. a proxy that refused the check is unreachable.
#[test]
fn a_check_without_a_network_decides_nothing_about_the_proxy() {
    use std::io::{Error, ErrorKind};
    for kind in [
        ErrorKind::NetworkUnreachable,
        ErrorKind::NetworkDown,
        ErrorKind::HostUnreachable,
        ErrorKind::AddrNotAvailable,
    ] {
        assert_eq!(reach::probed(&Error::from(kind)), Probe::Unsure, "{kind:?}");
    }
    assert_eq!(
        reach::probed(&Error::from(ErrorKind::ConnectionRefused)),
        Probe::Failed("it refused the connection".to_owned())
    );
}

#[test]
fn a_failed_connection_says_why_in_the_same_words_everywhere() {
    use std::io::{Error, ErrorKind};
    for (kind, said) in [
        (ErrorKind::ConnectionRefused, "it refused the connection"),
        (
            ErrorKind::HostUnreachable,
            "this machine has no route to it",
        ),
        (
            ErrorKind::NetworkUnreachable,
            "this machine has no route to it",
        ),
        (ErrorKind::TimedOut, "no connection to it opened in time"),
    ] {
        assert_eq!(reach::why(&Error::from(kind)), said, "{kind:?}");
    }
}

/// `*` among `NO_PROXY`'s entries, however spaced, sends every request straight to its host;
/// `no_proxy` counts only when `NO_PROXY` is unset, as the proxy matcher reads them.
#[test]
fn a_star_in_no_proxy_reaches_every_host_directly() {
    for (pairs, direct) in [
        (&[("NO_PROXY", "*")][..], true),
        (&[("NO_PROXY", " * ")], true),
        (&[("NO_PROXY", "example.org,*")], true),
        (&[("no_proxy", "*")], true),
        (&[("NO_PROXY", ""), ("no_proxy", "*")], false),
        (&[("NO_PROXY", "*.example.org")], false),
        (&[("NO_PROXY", "example.org")], false),
        (&[], false),
    ] {
        let var = env(pairs);
        assert_eq!(super::reaches_all(&var), direct, "{pairs:?}");
        let proxies = Proxies::read(&var).unwrap();
        assert_eq!(proxies.direct(), direct, "{pairs:?}");
        if direct {
            let url = Url::parse("http://127.0.0.1:8790/f.bin").unwrap();
            assert!(proxies.carrier(&url).is_none(), "{pairs:?}");
        }
    }
}
