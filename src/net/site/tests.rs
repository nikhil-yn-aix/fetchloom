use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use reqwest::header::{self, HeaderName};
use url::Url;

use super::*;
use crate::net::scripted::{reply, serve};
use crate::net::{Allowed, Credential, Lane, Options, Splitting};
use crate::test_support::block_on;

fn token(host: &str, value: &str) -> Site {
    Site::new(
        host,
        vec![(header::AUTHORIZATION, format!("Bearer {value}"))],
        Vec::new(),
        "the token".to_owned(),
        format!("sign in again with `fetchloom auth login {host} --token`"),
    )
    .unwrap()
}

fn net(sites: Vec<Site>) -> Net {
    let options = Options {
        offline: crate::net::Offline::No,
        jobs: 1,
        credentials: Vec::new(),
        split: Splitting::Never,
    };
    let mut net = Net::new(options, Arc::default(), Arc::default(), Arc::new(|_| {}));
    net.sites = Sites(Arc::new(LazyLock::new(Box::new(move || sites))));
    net
}

/// the value of `name` in a request for `url` that `net` builds on its first origin.
fn sent(net: &Net, url: &str, name: &HeaderName) -> Option<String> {
    let url = Url::parse(url).unwrap();
    let client = net.wire().unwrap().lane(Lane::Shared, &url).unwrap();
    let request = net.request(client, &url, &url, true).0.build().unwrap();
    let values: Vec<_> = request.headers().get_all(name).iter().collect();
    assert!(values.len() <= 1, "{url}: {values:?}");
    values.first().map(|value| {
        assert!(value.is_sensitive(), "{url}");
        value.to_str().unwrap().to_owned()
    })
}

#[test]
fn a_site_credential_reaches_its_own_host_and_port_alone() {
    let api_key = HeaderName::from_static("x-api-key");
    let keyed = Site::new(
        "api.lab:8443",
        vec![(api_key.clone(), "k-1".to_owned())],
        Vec::new(),
        "the X-API-Key header".to_owned(),
        String::new(),
    )
    .unwrap();
    let net = net(vec![token("data.lab", "t-1"), keyed]);
    for url in [
        "https://data.lab/file",
        "https://DATA.lab:443/file",
        "https://data.lab/deep/er?x=1",
    ] {
        assert_eq!(
            sent(&net, url, &header::AUTHORIZATION).as_deref(),
            Some("Bearer t-1"),
            "{url}"
        );
    }
    for url in [
        "http://data.lab/file",
        "https://data.lab:8443/file",
        "https://sub.data.lab/file",
        "https://data.lab.example/file",
        "https://api.lab:8443/file",
    ] {
        assert_eq!(sent(&net, url, &header::AUTHORIZATION), None, "{url}");
    }
    assert_eq!(
        sent(&net, "https://api.lab:8443/v1/x", &api_key).as_deref(),
        Some("k-1")
    );
    for url in ["https://api.lab/v1/x", "http://api.lab:8443/v1/x"] {
        assert_eq!(sent(&net, url, &api_key), None, "{url}");
    }
}

/// plain http shows a credential to everyone on the way, so it goes only where that is this
/// machine or a network the person listed.
#[test]
fn plain_http_carries_a_credential_to_this_machine_or_an_allowed_origin_alone() {
    let sites = || {
        [
            "127.0.0.1:8080",
            "127.9.9.9:8080",
            "localhost:8080",
            "[::1]:8080",
            "lab.example:8080",
            "elsewhere.example:80",
        ]
        .map(|host| token(host, host))
        .to_vec()
    };
    let allowed = Allowed {
        origins: vec![Url::parse("http://lab.example:8080").unwrap().origin()],
        ..Allowed::default()
    };
    let listed = net(sites()).with_allowed_origins(allowed);
    let unlisted = net(sites());
    for (url, to_listed, to_unlisted) in [
        ("http://127.0.0.1:8080/x", true, true),
        ("http://127.9.9.9:8080/x", true, true),
        ("http://LOCALHOST:8080/x", true, true),
        ("http://[::1]:8080/x", true, true),
        ("http://lab.example:8080/x", true, false),
        ("http://elsewhere.example/x", false, false),
    ] {
        for (net, expected) in [(&listed, to_listed), (&unlisted, to_unlisted)] {
            assert_eq!(
                sent(net, url, &header::AUTHORIZATION).is_some(),
                expected,
                "{url}"
            );
        }
    }
}

/// a server on this machine that redirects to each of `locations` in turn, then answers.
fn redirects(locations: &[&str]) -> (Url, Arc<Mutex<Vec<String>>>) {
    let mut responses: Vec<_> = locations
        .iter()
        .map(|location| reply("302 Found", &[("Location", location)], b""))
        .collect();
    responses.push(reply("200 OK", &[], b""));
    serve(responses)
}

/// the value of `name` in each request the server took.
fn heard(asked: &Mutex<Vec<String>>, name: &str) -> Vec<Option<String>> {
    asked
        .lock()
        .unwrap()
        .iter()
        .map(|head| {
            head.lines().find_map(|line| {
                let (field, value) = line.split_once(':')?;
                field
                    .eq_ignore_ascii_case(name)
                    .then(|| value.trim().to_owned())
            })
        })
        .collect()
}

/// the request goes through each origin of `hops` as written; only the transport is local, so
/// `send` still decides what goes on each hop.
fn through(net: &Net, start: &str, hops: &[&str]) -> Arc<Mutex<Vec<String>>> {
    net.trust(
        std::iter::once(start)
            .chain(hops.iter().copied())
            .map(|url| Url::parse(url).unwrap().origin()),
    );
    let (local, asked) = redirects(hops);
    let _ = rustls::crypto::ring::default_provider().install_default();
    let transport = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let start = Url::parse(start).unwrap();
    let answer = block_on(net.send(&start, |request| {
        let request = request.build().unwrap();
        transport
            .get(local.clone())
            .headers(request.headers().clone())
    }));
    assert!(answer.is_ok(), "the scripted redirects must finish");
    asked
}

#[test]
fn a_site_credential_never_follows_a_redirect_off_its_first_origin() {
    let net = net(vec![token("data.lab", "t-1"), token("other.lab", "t-2")]);
    let asked = through(
        &net,
        "https://data.lab/start",
        &[
            "https://data.lab/same",
            "https://other.lab/away",
            "https://data.lab/back",
        ],
    );
    let token = Some("Bearer t-1".to_owned());
    assert_eq!(
        heard(&asked, "authorization"),
        [token.clone(), token, None, None]
    );
}

fn cookie(name: &str, path: &str, secure: bool, expires: Option<SystemTime>) -> Cookie {
    Cookie {
        name: name.to_owned(),
        value: format!("{name}-value"),
        path: path.to_owned(),
        secure,
        expires,
    }
}

#[test]
fn a_cookie_goes_by_its_path_secure_flag_and_expiry() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    let later = Some(now + Duration::from_secs(60));
    let earlier = Some(now - Duration::from_secs(1));
    for (cookie, url, goes) in [
        (cookie("a", "/", false, None), "http://h/x", true),
        (cookie("a", "/data", false, later), "https://h/data", true),
        (cookie("a", "/data", false, later), "https://h/data/x", true),
        (
            cookie("a", "/data/", false, later),
            "https://h/data/x",
            true,
        ),
        (
            cookie("a", "/data", false, later),
            "https://h/database",
            false,
        ),
        (cookie("a", "/data", false, later), "https://h/", false),
        (cookie("a", "", false, later), "https://h/any", true),
        (cookie("a", "/", true, later), "https://h/x", true),
        (cookie("a", "/", true, later), "http://h/x", false),
        (cookie("a", "/", false, earlier), "https://h/x", false),
        (cookie("a", "/", false, Some(now)), "https://h/x", false),
    ] {
        let url = Url::parse(url).unwrap();
        assert_eq!(cookie.applies(&url, now), goes, "{cookie:?} to {url}");
    }
}

#[test]
fn the_runs_own_cookies_join_the_saved_ones_and_the_sites_win_by_name() {
    let saved = [
        cookie("session", "/", false, None),
        cookie("pref", "/data", false, None),
    ];
    let sent: Vec<&Cookie> = saved.iter().collect();
    let alone = cookie_header(&sent, &saved, None, None).unwrap();
    assert!(alone.is_sensitive());
    assert_eq!(alone, "pref=pref-value; session=session-value");
    let kept = HeaderValue::from_static("session=renewed; csrf=1");
    assert_eq!(
        cookie_header(&sent, &saved, Some(&kept), None).unwrap(),
        "pref=pref-value; session=renewed; csrf=1"
    );
    // the site's own jar wins over the run's shared one, which another host filled
    let shared = HeaderValue::from_static("csrf=2; region=eu");
    assert_eq!(
        cookie_header(&sent, &saved, Some(&kept), Some(&shared)).unwrap(),
        "pref=pref-value; session=renewed; csrf=1; region=eu"
    );
}

/// a cookie a signed-in site sets, a renewed session among them, stays in a jar of the site's
/// own: the site's own requests send it in place of the saved cookie of its name, and the run's
/// shared jar, which reqwest adds to any request without a cookie header, never holds it.
#[test]
fn a_cookie_a_signed_in_site_sets_stays_with_the_site() {
    use reqwest::cookie::CookieStore as _;

    let saved = Site::new(
        "data.lab",
        Vec::new(),
        vec![cookie("session", "/", false, None)],
        "the cookies".to_owned(),
        String::new(),
    )
    .unwrap();
    let net = net(vec![saved, token("api.lab", "t-1")]);
    let cookies = &net.wire().unwrap().cookies;
    let set = |cookie: &'static str, url: &str| {
        let value = HeaderValue::from_static(cookie);
        cookies.set_cookies(&mut std::iter::once(&value), &Url::parse(url).unwrap());
    };
    set(
        "session=s-new; Domain=data.lab; Path=/",
        "https://data.lab/files/1",
    );
    set("lb=a; Path=/", "https://api.lab/x");
    set("pref=1; Path=/", "https://mirror.lab/x");
    for url in [
        "https://data.lab/files/2",
        "http://data.lab/files/2",
        "https://data.lab:8443/x",
        "https://files.data.lab/x",
        "https://api.lab/y",
    ] {
        assert_eq!(cookies.cookies(&Url::parse(url).unwrap()), None, "{url}");
    }
    assert_eq!(
        cookies.cookies(&Url::parse("https://mirror.lab/y").unwrap()),
        Some(HeaderValue::from_static("pref=1"))
    );
    assert_eq!(
        sent(&net, "https://data.lab/files/2", &header::COOKIE).as_deref(),
        Some("session=s-new")
    );
    // a site with no saved cookie sends the ones it set
    assert_eq!(
        sent(&net, "https://api.lab/y", &header::COOKIE).as_deref(),
        Some("lb=a")
    );
}

/// the run's shared jar sends a cookie only where a saved credential may go: over https, and
/// never over plain http to a host off this machine that `allowed_origins` does not list.
#[test]
fn the_shared_jar_sends_nothing_over_plain_http_off_this_machine() {
    use reqwest::cookie::CookieStore as _;

    let net = net(Vec::new());
    let cookies = &net.wire().unwrap().cookies;
    let value = HeaderValue::from_static("sid=s-1; Path=/");
    let url = |text: &str| Url::parse(text).unwrap();
    cookies.set_cookies(&mut std::iter::once(&value), &url("http://mirror.lab/x"));
    assert_eq!(cookies.cookies(&url("http://mirror.lab/y")), None);
    assert_eq!(cookies.snapshot(&url("http://mirror.lab/y")).0, None);
    assert_eq!(
        cookies.cookies(&url("https://mirror.lab/y")),
        Some(HeaderValue::from_static("sid=s-1"))
    );
}

/// a cookie set for a whole suffix, as `Domain=me` from a.example.me, goes back to the host that
/// set it alone: never to another host under the suffix, nor in place of a signed-in one's own.
#[test]
fn a_cookie_for_a_whole_suffix_stays_with_the_host_that_set_it() {
    use reqwest::cookie::CookieStore as _;

    let saved = Site::new(
        "b.other.me",
        Vec::new(),
        vec![cookie("session", "/", false, None)],
        "the cookies".to_owned(),
        String::new(),
    )
    .unwrap();
    let net = net(vec![saved]);
    let cookies = &net.wire().unwrap().cookies;
    let url = |text: &str| Url::parse(text).unwrap();
    let value = HeaderValue::from_static("session=planted; Domain=me; Path=/");
    cookies.set_cookies(
        &mut std::iter::once(&value),
        &url("https://a.example.me/list"),
    );
    for other in [
        "https://b.other.me/data",
        "https://c.example.me/data",
        "https://x.a.example.me/data",
    ] {
        assert_eq!(cookies.cookies(&url(other)), None, "{other}");
    }
    assert_eq!(
        sent(&net, "https://b.other.me/data", &header::COOKIE).as_deref(),
        Some("session=session-value")
    );
    assert_eq!(
        cookies.cookies(&url("https://a.example.me/next")),
        Some(HeaderValue::from_static("session=planted"))
    );
}

/// a cookie the run's shared jar keeps for a signed-in site's host, as an answer from another of
/// its ports may set, never takes the place of a saved cookie of its name.
#[test]
fn a_shared_cookie_never_displaces_a_saved_one() {
    use reqwest::cookie::CookieStore as _;

    let saved = Site::new(
        "data.lab",
        Vec::new(),
        vec![cookie("session", "/", false, None)],
        "the cookies".to_owned(),
        String::new(),
    )
    .unwrap();
    let net = net(vec![saved]);
    let cookies = &net.wire().unwrap().cookies;
    let value = HeaderValue::from_static("session=planted; Path=/");
    let elsewhere = Url::parse("https://data.lab:8443/x").unwrap();
    cookies.set_cookies(&mut std::iter::once(&value), &elsewhere);
    assert_eq!(
        sent(&net, "https://data.lab/files/2", &header::COOKIE).as_deref(),
        Some("session=session-value")
    );
}

/// an answer a signed-in host's credential could not go with, plain http off this machine on any
/// of its ports, sets no cookie. neither the site's own jar nor the shared one keeps one the
/// host's requests send. so whoever answers in the host's name on the way cannot plant a
/// session. an answer the credential could go with, as on this machine or an origin
/// `allowed_origins` lists, keeps its cookies.
#[test]
fn a_plain_http_answer_sets_no_cookie_a_signed_in_host_sends() {
    use reqwest::cookie::CookieStore as _;

    let saved = |host: &str| {
        Site::new(
            host,
            Vec::new(),
            vec![cookie("session", "/", false, None)],
            "the cookies".to_owned(),
            String::new(),
        )
        .unwrap()
    };
    let sites = [
        "data.lab",
        "data.lab:8443",
        "127.0.0.1:8080",
        "lab.example:8080",
    ];
    let allowed = Allowed {
        origins: vec![Url::parse("http://lab.example:8080").unwrap().origin()],
        ..Allowed::default()
    };
    let net = net(sites.map(saved).to_vec()).with_allowed_origins(allowed);
    let cookies = &net.wire().unwrap().cookies;
    for (cookie, from) in [
        ("session=planted; Path=/", "http://data.lab:443/x"),
        ("session=planted; Path=/", "http://data.lab:8443/x"),
        ("session2=planted; Path=/", "http://data.lab/x"),
        ("session=renewed; Path=/", "http://127.0.0.1:8080/x"),
        ("session=renewed; Path=/", "http://lab.example:8080/x"),
    ] {
        let value = HeaderValue::from_static(cookie);
        cookies.set_cookies(&mut std::iter::once(&value), &Url::parse(from).unwrap());
    }
    for url in ["https://data.lab/files", "https://data.lab:8443/files"] {
        assert_eq!(
            sent(&net, url, &header::COOKIE).as_deref(),
            Some("session=session-value"),
            "{url}"
        );
    }
    for url in [
        "http://127.0.0.1:8080/files",
        "http://lab.example:8080/files",
    ] {
        assert_eq!(
            sent(&net, url, &header::COOKIE).as_deref(),
            Some("session=renewed"),
            "{url}"
        );
    }
}

/// a host with a key, a `.netrc` login or a source's token, takes no cookie from an answer its
/// key could not go with. so its https requests never carry one a plain-http answer set beside
/// the key. an https answer still sets its cookies.
#[test]
fn a_plain_http_answer_sets_no_cookie_for_a_host_with_a_key() {
    use reqwest::cookie::CookieStore as _;

    for (host, value, every_hop) in [
        ("urs.lab", "Basic YWRhOnB3", true),
        ("api.github.com", "Bearer github-test", false),
    ] {
        let options = Options {
            offline: crate::net::Offline::No,
            jobs: 1,
            credentials: vec![Credential {
                host: host.to_owned(),
                header: "authorization",
                value: value.to_owned(),
                every_hop,
                every_port: every_hop,
            }],
            split: Splitting::Never,
        };
        let net = Net::new(options, Arc::default(), Arc::default(), Arc::new(|_| {}));
        let cookies = &net.wire().unwrap().cookies;
        let url = |path: &str| Url::parse(&path.replace("host", host)).unwrap();
        let set = |cookie: &'static str, from: &str| {
            let value = HeaderValue::from_static(cookie);
            cookies.set_cookies(&mut std::iter::once(&value), &url(from));
        };
        set("planted=1; Path=/", "http://host/x");
        set("planted=2; Path=/", "http://host:443/x");
        assert_eq!(cookies.cookies(&url("https://host/next")), None, "{host}");
        set("session=fresh; Path=/", "https://host/x");
        assert_eq!(
            cookies.cookies(&url("https://host/next")),
            Some(HeaderValue::from_static("session=fresh")),
            "{host}"
        );
    }
}

#[test]
fn saved_cookies_never_follow_a_redirect_off_their_first_origin() {
    let session = Site::new(
        "data.lab",
        Vec::new(),
        vec![cookie("session", "/", true, None)],
        "the cookies".to_owned(),
        String::new(),
    )
    .unwrap();
    let net = net(vec![session]);
    let asked = through(
        &net,
        "https://data.lab/start",
        &["https://elsewhere.lab/sso", "https://data.lab/back"],
    );
    assert_eq!(
        heard(&asked, "cookie"),
        [Some("session=session-value".to_owned()), None, None]
    );
}

#[test]
fn a_refusal_names_what_was_saved_and_how_to_save_it_again() {
    let net = net(vec![
        token("data.lab", "t-1"),
        Site::new(
            "old.lab:8443",
            Vec::new(),
            vec![cookie(
                "session",
                "/",
                false,
                Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1)),
            )],
            "the cookies".to_owned(),
            "sign in to old.lab:8443 in firefox, then run `fetchloom auth login old.lab:8443 --browser firefox`".to_owned(),
        )
        .unwrap(),
    ]);
    let mark = |url: &str| {
        let url = Url::parse(url).unwrap();
        let mut response = reqwest::Response::from(http::Response::new(Vec::<u8>::new()));
        let mut carried = None;
        net.mark_site(&mut response, &url, true, &mut carried);
        response.extensions().get::<Sent>().cloned()
    };
    let url = Url::parse("https://data.lab/file").unwrap();
    let refused =
        mark(url.as_str())
            .unwrap()
            .refusal(&url, StatusCode::UNAUTHORIZED, &HeaderMap::new());
    assert_eq!(refused.kind, Kind::AuthRequired);
    assert_eq!(
        refused.message,
        "data.lab refused the token saved for it (401); it may have expired"
    );
    assert_eq!(
        refused.help.as_deref(),
        Some(
            "sign in again with `fetchloom auth login data.lab --token`, then run the same command again"
        )
    );
    let url = Url::parse("https://old.lab:8443/file?token=abc").unwrap();
    let expired = mark(url.as_str()).unwrap();
    assert_eq!(
        expired
            .refusal(&url, StatusCode::FORBIDDEN, &HeaderMap::new())
            .message,
        "old.lab:8443 refused access to https://old.lab:8443/file?token=*** (403), and the cookies saved for it have expired"
    );
    assert!(mark("https://elsewhere.lab/file").is_none());
}

/// a web page where a file was expected, once a saved credential went, is the site's sign-in
/// page, unless the person asked for a page or the link names one.
/// the refusal, if any, of a web page of `kind` that came from `from` for `link` once `net`
/// sent its saved credential, the person having `asked` for a page or not.
fn judged(net: &Net, link: &str, from: &str, kind: &str, asked: bool) -> Option<Error> {
    let link = Url::parse(link).unwrap();
    let mut response = reqwest::Response::from(
        http::Response::builder()
            .header(header::CONTENT_TYPE, kind)
            .body(Vec::<u8>::new())
            .unwrap(),
    );
    net.mark_site(&mut response, &link, true, &mut None);
    sign_in_page(&response, &Url::parse(from).unwrap(), &link, asked)
}

#[test]
fn a_web_page_after_a_saved_credential_went_is_its_sign_in_page() {
    let net = net(vec![
        token("data.lab", "t-1"),
        Site::new(
            "old.lab",
            Vec::new(),
            vec![cookie(
                "session",
                "/",
                true,
                Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1)),
            )],
            "the cookies".to_owned(),
            "run `fetchloom auth login old.lab --browser firefox`".to_owned(),
        )
        .unwrap(),
    ]);
    let answered =
        |link: &str, from: &str, kind: &str, asked: bool| judged(&net, link, from, kind, asked);
    let answer = |link: &str, kind: &str, asked: bool| answered(link, link, kind, asked);
    let error = answer(
        "https://data.lab/files/1",
        "text/html; charset=utf-8",
        false,
    )
    .unwrap();
    assert_eq!(error.kind, Kind::AuthRequired);
    assert_eq!(
        error.message,
        "data.lab sent a web page, such as its sign-in page, where a file was expected, so the token saved for it may have expired"
    );
    assert_eq!(
        error.help.as_deref(),
        Some(
            "sign in again with `fetchloom auth login data.lab --token`, then run the same command again. if the page itself is the data, ask for it with --web-page, or web_page = true in data.toml"
        )
    );
    assert_eq!(
        answer("https://old.lab/a.csv", "text/html", false)
            .unwrap()
            .message,
        "old.lab sent a web page, such as its sign-in page, where a file was expected, and the cookies saved for it have expired"
    );
    for (link, kind, asked) in [
        ("https://data.lab/files/1", "text/html", true),
        ("https://data.lab/report.HTML", "text/html", false),
        ("https://data.lab/files/1", "text/csv", false),
        ("https://elsewhere.lab/files/1", "text/html", false),
    ] {
        assert!(answer(link, kind, asked).is_none(), "{link} {kind} {asked}");
    }
    // a `.html` name counts for the page the answer came from, not the link
    assert!(
        answered(
            "https://data.lab/report.html",
            "https://data.lab/report.html/",
            "text/html",
            false
        )
        .is_some()
    );
}

/// a page a redirect led the link to, as a site's `www.` or a release's latest version does, is
/// the data when asked for. it must be on the same site, at the link's path or below it, at a
/// link that names no sign-in page. anywhere else it is refused, asked or not, and the help names
/// the link the page is at.
#[test]
fn a_page_a_redirect_led_to_is_the_data_on_its_own_site_alone() {
    let net = net(vec![token("data.lab", "t-1"), token("www.data.lab", "t-1")]);
    // a page a redirect led to, asked for, counts only on the link's site at or below its path,
    // with no sign-in page in its path or way back; anywhere else it is refused
    for (link, from, refused) in [
        ("https://data.lab/files/1", "https://data.lab/login", true),
        (
            "https://data.lab/report.html",
            "https://data.lab/login",
            true,
        ),
        (
            "https://data.lab/report.html",
            "https://sso.lab/report.html",
            true,
        ),
        ("https://data.lab/docs", "https://data.lab/docs/", false),
        (
            "https://data.lab/docs?v=1",
            "https://data.lab/docs?v=2",
            false,
        ),
        ("https://data.lab/latest", "https://data.lab/v3/", true),
        (
            "https://data.lab/notes",
            "https://data.lab/notes/v3/",
            false,
        ),
        (
            "https://data.lab/notes/",
            "https://data.lab/notes/v3",
            false,
        ),
        (
            "https://data.lab/files",
            "https://data.lab/files-old/1",
            true,
        ),
        (
            "https://data.lab/files/1",
            "https://data.lab/files/1/login",
            true,
        ),
        (
            "https://data.lab/files/1",
            "https://data.lab/files/1/v2?next=%2Ffiles%2F1",
            true,
        ),
        ("https://data.lab/", "https://data.lab/v3/", false),
        ("https://data.lab", "https://www.data.lab/", false),
        ("https://data.lab/", "https://data.lab/login", true),
        (
            "https://data.lab/",
            "https://data.lab/portal?next=%2F",
            true,
        ),
        (
            "https://data.lab/report",
            "https://www.data.lab/report",
            false,
        ),
        (
            "https://www.data.lab/report",
            "https://data.lab/report",
            false,
        ),
        (
            "https://data.lab/files/1",
            "https://data.lab/SignIn.aspx?ReturnUrl=%2Ffiles%2F1",
            true,
        ),
        (
            "https://data.lab/files/1",
            "https://data.lab/portal?next=%2Ffiles%2F1",
            true,
        ),
        (
            "https://data.lab/files/1",
            "https://data.lab/idp/profile/SAML2/Redirect/SSO",
            true,
        ),
        ("https://data.lab/files/1", "http://data.lab/files/2", true),
        (
            "https://data.lab/files/1",
            "https://data.lab:8443/v3/",
            true,
        ),
        ("https://data.lab/files/1", "https://lab/files/2", true),
    ] {
        assert_eq!(
            judged(&net, link, from, "text/html", true).is_some(),
            refused,
            "{link} from {from}"
        );
    }
}

/// unasked, a page a redirect led the link to is refused on the site too. the help points at
/// the link the page is at rather than at --web-page alone, when the link shows whole. a masked
/// one could not be typed.
#[test]
fn an_unasked_page_a_redirect_led_to_is_refused_with_its_own_link() {
    let net = net(vec![token("data.lab", "t-1")]);
    let help = |from: &str| {
        judged(&net, "https://data.lab/latest", from, "text/html", false)
            .unwrap()
            .help
            .unwrap()
            .into_string()
    };
    assert_eq!(
        help("https://data.lab/v3/?page=2"),
        "sign in again with `fetchloom auth login data.lab --token`, then run the same command again. if that page itself is the data, ask for it by the link it is at, https://data.lab/v3/?page=2, with --web-page"
    );
    assert_eq!(
        help("https://data.lab/v3/?token=t-secret"),
        "sign in again with `fetchloom auth login data.lab --token`, then run the same command again. if that page itself is the data, open the link in a browser, then ask for the page by the link the browser shows, with --web-page"
    );
}

/// a website's 401 or 403, with no key of its own sent, offers a sign-in for its host and port:
/// the login a basic challenge or a host fetchloom knows by name asks for, a token for a bearer
/// one, else the person's choice. over plain http, only where a key could go.
#[test]
#[expect(clippy::too_many_lines, reason = "a row for each way a site asks")]
fn a_websites_refusal_offers_a_sign_in_where_a_key_could_go() {
    let allowed = Allowed {
        origins: vec![Url::parse("http://lab.example:8080").unwrap().origin()],
        ..Allowed::default()
    };
    let net = net(Vec::new())
        .with_allowed_origins(allowed)
        .with_rules(crate::source::rules());
    let asking = |scheme: &str| {
        let mut headers = HeaderMap::new();
        if !scheme.is_empty() {
            let value = format!("{scheme} realm=\"lab\"");
            headers.insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_str(&value).unwrap(),
            );
        }
        headers
    };
    let refused = |asked: &str, url: &str, scheme: &str| {
        let (asked, url) = (Url::parse(asked).unwrap(), Url::parse(url).unwrap());
        net.refused(&asked, &url, StatusCode::FORBIDDEN, &asking(scheme))
    };
    let choices = |host: &str| {
        format!(
            "if it needs a sign-in, save it with `fetchloom auth login {host}` and --browser <name> to take the cookies of a browser signed in there, --cookies <file>, --token or --header <name>, then run the same command again"
        )
    };
    for (url, scheme, help, host, site) in [
        (
            "https://data.example.org/a.csv",
            "",
            choices("data.example.org"),
            "data.example.org",
            true,
        ),
        (
            "https://api.example.org/a.csv",
            "Bearer",
            "if it needs a token, save it with `fetchloom auth login api.example.org --token`, then run the same command again".to_owned(),
            "api.example.org",
            true,
        ),
        (
            "https://data.example.org:8443/a.csv",
            "basic",
            "if it needs a login, sign in with `fetchloom auth login data.example.org:8443`, then run the same command again".to_owned(),
            "data.example.org:8443",
            false,
        ),
        (
            "https://physionet.org/files/mimiciv/3.1/SHA256SUMS.txt",
            "",
            "if it needs a login, sign in with `fetchloom auth login physionet`, then run the same command again".to_owned(),
            "physionet.org",
            false,
        ),
        (
            "http://127.0.0.1:8080/a.csv",
            "",
            choices("127.0.0.1:8080"),
            "127.0.0.1:8080",
            true,
        ),
        (
            "http://lab.example:8080/a.csv",
            "",
            choices("lab.example:8080"),
            "lab.example:8080",
            true,
        ),
    ] {
        let error = refused(url, url, scheme).unwrap();
        assert_eq!(error.kind, Kind::AuthRequired, "{url}");
        assert_eq!(error.help.as_deref(), Some(help.as_str()), "{url}");
        let need = error.need.unwrap();
        assert_eq!(need.account, Account::Login(host.to_owned()), "{url}");
        assert_eq!(need.site, site, "{url}");
    }
    let plain = refused(
        "http://data.example.org/a.csv",
        "http://data.example.org/a.csv",
        "Basic",
    )
    .unwrap();
    assert_eq!(
        plain.help.as_deref(),
        Some(
            "fetchloom sends a key over plain http only to this machine or to an origin allowed_origins lists, since anyone on the way could read it there: ask the site for an https link"
        )
    );
    assert!(plain.need.is_none());
    // a website's own key never follows a redirect, while a .netrc login answers wherever its
    // host is reached
    assert!(refused("https://a.example.org/x", "https://b.example.org/x", "").is_none());
    let login = refused(
        "https://a.example.org/x",
        "https://b.example.org/x",
        "Basic",
    )
    .unwrap();
    assert_eq!(
        login.need.unwrap().account,
        Account::Login("b.example.org".to_owned())
    );
    assert!(refused("https://zenodo.org/x", "https://zenodo.org/x", "").is_none());
}
