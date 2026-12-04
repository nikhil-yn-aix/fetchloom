//! a local server for network tests that answers each connection with the next scripted bytes,
//! then hangs up, so a test can send what polite fakes cannot, such as a body cut short.

use std::fmt::Write as _;
use std::io::{Read, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use url::Url;

/// serves `responses`, one connection each, keeping each request's head before its response
/// goes, so every request a finished client made is there.
pub(super) fn serve(responses: Vec<Vec<u8>>) -> (Url, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || {
        // no deadline for the next connection: a busy disk has held a test's client back for
        // 15 s. a test that connects fewer times than scripted leaves the server waiting
        for response in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(30)))
                .unwrap();
            let head = request(&mut stream);
            seen.lock().unwrap().push(head);
            let _ = stream.write_all(&response);
        }
    });
    (url, asked)
}

/// serves every connection with what `answer` makes of its request target, the path and query,
/// for as long as the tests run, and keeps the head of every request it took, as [`serve`] does.
pub(super) fn route(
    answer: impl Fn(&str) -> Vec<u8> + Send + 'static,
) -> (Url, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let head = request(&mut stream);
            let target = head.split(' ').nth(1).unwrap_or_default().to_owned();
            seen.lock().unwrap().push(head);
            let _ = stream.write_all(&answer(&target));
        }
    });
    (url, asked)
}

/// serves every connection, for as long as the tests run, with what `answer` makes of the request
/// `asked` made of its head, lowercase, and its body, and of how many came before it. it keeps
/// every request `asked` made.
pub(super) fn answering<T: Clone + Send + 'static>(
    asked: impl Fn(String, String) -> T + Send + 'static,
    answer: impl Fn(&T, usize) -> Vec<u8> + Send + 'static,
) -> (Url, Arc<Mutex<Vec<T>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let kept = Arc::new(Mutex::new(Vec::new()));
    let seen = kept.clone();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let head = head(&mut stream).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|length| length.trim().parse().ok())
                .unwrap_or(0);
            let mut body = vec![0; length];
            let _ = stream.read_exact(&mut body);
            let request = asked(head, String::from_utf8_lossy(&body).into_owned());
            let count = {
                let mut seen = seen.lock().unwrap();
                seen.push(request.clone());
                seen.len() - 1
            };
            let _ = stream.write_all(&answer(&request, count));
        }
    });
    (url, kept)
}

/// reads the head of a request from `stream`, up to the blank line that ends it, byte by byte so
/// no byte of a body is taken.
pub(super) fn head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) {
        head.push(byte[0]);
    }
    String::from_utf8_lossy(&head).into_owned()
}

/// reads one request from `stream`, its head and then its `Content-Length` body, and returns the
/// head. a connection closed with bytes unread is reset, and windows then drops the unread answer.
fn request(stream: &mut TcpStream) -> String {
    let head = head(stream);
    let length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse().ok())
        .unwrap_or(0);
    let _ = std::io::copy(&mut stream.take(length), &mut std::io::sink());
    head
}

/// the first line of each head [`serve`] kept, such as `GET /start HTTP/1.1`.
pub(super) fn lines(asked: &Mutex<Vec<String>>) -> Vec<String> {
    // a test that failed holding the lock poisons it, and a guard reading it as the test
    // unwinds must not panic again
    asked
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|head| head.lines().next().unwrap_or_default().to_owned())
        .collect()
}

/// a client that carries the requests `send` shapes to a local server. it installs the crypto
/// provider itself, since fetchloom installs it only when it first goes online.
pub(super) fn transport() -> reqwest::Client {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

/// a server on this machine that redirects to each of `locations` in turn, then answers.
pub(super) fn redirects(locations: &[impl AsRef<str>]) -> (Url, Arc<Mutex<Vec<String>>>) {
    let mut responses: Vec<_> = locations
        .iter()
        .map(|location| reply("302 Found", &[("Location", location.as_ref())], b""))
        .collect();
    responses.push(reply("200 OK", &[], b""));
    serve(responses)
}

/// the value of the header `name` in each request the server took.
pub(super) fn heard(asked: &Mutex<Vec<String>>, name: &str) -> Vec<Option<String>> {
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

/// a whole response that closes its connection: the status, `headers` and the length of `body`,
/// then `body`.
pub(super) fn reply(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    head.push_str("\r\n");
    let mut response = head.into_bytes();
    response.extend_from_slice(body);
    response
}

/// the connection ends after the answer rather than with a reset.
#[test]
fn a_request_body_is_read_before_the_answer() {
    let (url, asked) = serve(vec![reply("200 OK", &[], b"token")]);
    let mut stream = TcpStream::connect(&*url.socket_addrs(|| None).unwrap()).unwrap();
    stream
        .write_all(b"POST /token HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\n\r\ngrant")
        .unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    assert!(answer.ends_with(b"\r\n\r\ntoken"));
    assert_eq!(lines(&asked), ["POST /token HTTP/1.1"]);
}
