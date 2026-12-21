use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

struct Server {
    origin: String,
    stop: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<String>>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Server {
    fn new(
        mut respond: impl FnMut(&str, &str) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (stop_thread, recorded, base) = (stop.clone(), requests.clone(), origin.clone());
        let thread = thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                let (mut stream, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(_) => break,
                };
                stream.set_nonblocking(false).unwrap();
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut request = Vec::new();
                let mut byte = [0];
                while request.len() < 16384 && !request.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut byte) {
                        Ok(1) => request.push(byte[0]),
                        _ => break,
                    }
                }
                let request = String::from_utf8_lossy(&request).into_owned();
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let (status, headers, body) = respond(path, &base);
                recorded.lock().unwrap().push(request);
                let mut head = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                for (key, value) in headers {
                    head.push_str(&format!("{key}: {value}\r\n"));
                }
                head.push_str("\r\n");
                let _ = stream
                    .write_all(head.as_bytes())
                    .and_then(|_| stream.write_all(&body));
            }
        });
        Self {
            origin,
            stop,
            requests,
            thread: Some(thread),
        }
    }
    fn client(&self, token: bool) -> Client {
        let mut client = Client::build(
            Url::parse(&self.origin).unwrap(),
            token.then(|| Token("test-only-token".into())),
        )
        .unwrap();
        client.no_wait = true;
        client
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
fn json(body: &str) -> (u16, Vec<(String, String)>, Vec<u8>) {
    (200, vec![], body.as_bytes().to_vec())
}
fn status(code: u16) -> (u16, Vec<(String, String)>, Vec<u8>) {
    (code, vec![], b"{}".to_vec())
}
fn repo() -> &'static str {
    r#"{"id":42,"name":"repo","full_name":"owner/repo","owner":{"login":"owner"},"visibility":"private","default_branch":"main","archived":false,"fork":false,"size":12,"future":{"x":1}}"#
}

#[test]
fn auth_and_read_only_requests_are_isolated() {
    let server = Server::new(|path, _| {
        if path == "/user" {
            json(r#"{"login":"owner"}"#)
        } else {
            json(repo())
        }
    });
    let client = server.client(true);
    assert!(!format!("{client:?} {:?}", client.token).contains("test-only-token"));
    assert_eq!(client.identity().unwrap().as_deref(), Some("owner"));
    assert_eq!(client.repository("owner/repo").unwrap().id, 42);
    let requests = server.requests.lock().unwrap();
    assert!(requests.iter().all(|r| {
        r.starts_with("GET ")
            && r.to_lowercase()
                .contains("authorization: bearer test-only-token")
            && r.to_lowercase()
                .contains("x-github-api-version: 2026-03-10")
    }));
    drop(requests);
    let anon = server.client(false);
    assert_eq!(anon.identity().unwrap(), None);
    assert!(matches!(anon.repositories(), Err(Error::MissingToken)));
    assert_eq!(anon.repository("owner/repo").unwrap().visibility, "private");
    let requests = server.requests.lock().unwrap();
    assert!(
        !requests
            .last()
            .unwrap()
            .to_lowercase()
            .contains("authorization:")
    );
}

#[test]
fn errors_and_rate_limits_are_distinguished() {
    let server = Server::new(|path, _| match path {
        "/user" => status(401),
        "/repos/a/forbidden" => status(403),
        "/repos/a/missing" => status(404),
        "/repos/a/primary" => (
            403,
            vec![
                ("X-RateLimit-Remaining".into(), "0".into()),
                ("X-RateLimit-Reset".into(), "9999999999".into()),
            ],
            vec![],
        ),
        "/repos/a/secondary" => (403, vec![("Retry-After".into(), "1".into())], vec![]),
        "/repos/a/secondary-body" => (403, vec![], b"secondary rate limit".to_vec()),
        "/repos/a/server" => status(503),
        "/repos/a/invalid" => json("not json"),
        _ => status(429),
    });
    let client = server.client(true);
    assert!(matches!(client.identity(), Err(Error::Unauthorized)));
    assert!(matches!(
        client.repository("a/forbidden"),
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        client.repository("a/missing"),
        Err(Error::NotFound)
    ));
    assert!(matches!(
        client.repository("a/primary"),
        Err(Error::RateLimited { .. })
    ));
    assert!(matches!(
        client.repository("a/secondary"),
        Err(Error::RateLimited { .. })
    ));
    assert!(matches!(
        client.repository("a/secondary-body"),
        Err(Error::RateLimited { .. })
    ));
    assert!(matches!(
        client.repository("a/server"),
        Err(Error::RetryExhausted)
    ));
    assert!(matches!(
        client.repository("a/invalid"),
        Err(Error::InvalidResponse)
    ));
}

#[test]
fn pagination_and_redirects_reject_untrusted_destinations() {
    let server = Server::new(|path, base| {
        match path {
        "/repos/a/renamed" => (
            301,
            vec![("Location".into(), format!("{base}/repositories/42"))],
            vec![],
        ),
        "/repositories/42" => json(repo()),
        "/repos/a/external" => (
            302,
            vec![(
                "Location".into(),
                "https://example.invalid/repos/a/x".into(),
            )],
            vec![],
        ),
        "/repos/a/downgrade" => (
            302,
            vec![("Location".into(), "http://example.invalid/repos/a/x".into())],
            vec![],
        ),
        _ if path.starts_with("/user/repos") => (
            200,
            vec![(
                "Link".into(),
                "<https://example.invalid/user/repos?per_page=100&visibility=all&affiliation=owner,collaborator,organization_member&page=2>; rel=\"next\"".into(),
            )],
            b"[]".to_vec(),
        ),
        _ => status(404),
    }
    });
    let client = server.client(true);
    assert_eq!(client.repository("a/renamed").unwrap().id, 42);
    assert!(matches!(
        client.repository("a/external"),
        Err(Error::UnsafeLink)
    ));
    assert!(matches!(
        client.repository("a/downgrade"),
        Err(Error::UnsafeLink)
    ));
    assert!(matches!(client.repositories(), Err(Error::UnsafeLink)));
    let url = client.url("/user/repos?page=1").unwrap();
    for bad in [
        format!("{}/user/repos?page=1#fragment", server.origin),
        format!("{}/other?page=2", server.origin),
        "https://api.github.com/user/repos?page=2".into(),
        format!("{}/user/repos?page=2&token=x", server.origin),
    ] {
        assert!(
            client
                .validate_page(&Url::parse(&bad).unwrap(), url.path(), None)
                .is_err()
        );
    }
    assert!(
        server
            .requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.starts_with("GET "))
    );
}

#[test]
fn pagination_follows_all_link_fields_and_rejects_ambiguous_or_unsafe_links() {
    let server = Server::new(|path, base| {
        if path.contains("page=2") {
            return json(r#"[{"id":2}]"#);
        }
        let links = if path.starts_with("/good?") {
            vec![
                (
                    "Link".into(),
                    "</good?per_page=100&page=1>; rel=prev".into(),
                ),
                (
                    "Link".into(),
                    "</good?per_page=100&page=2>; title=\"a, b\"; rel=\"alternate next\"".into(),
                ),
            ]
        } else if path.starts_with("/duplicate?") {
            vec![
                (
                    "Link".into(),
                    "</duplicate?per_page=100&page=2>; rel=next".into(),
                ),
                (
                    "Link".into(),
                    "</duplicate?per_page=100&page=2>; rel=next".into(),
                ),
            ]
        } else if path.starts_with("/malformed?") {
            vec![(
                "Link".into(),
                "</malformed?per_page=100&page=2>; rel=\"next".into(),
            )]
        } else {
            vec![(
                "Link".into(),
                format!("<{base}/other?per_page=100&page=2>; rel=next"),
            )]
        };
        (200, links, b"[]".to_vec())
    });
    let client = server.client(true);
    let mut budget = Budget::new();
    let mut counts = Vec::new();
    client
        .pages("/good?per_page=100", None, &mut budget, |_, values| {
            counts.push(values.len());
            Ok(())
        })
        .unwrap();
    assert_eq!(counts, [0, 1]);
    for path in [
        "/duplicate?per_page=100",
        "/malformed?per_page=100",
        "/unsafe?per_page=100",
    ] {
        assert!(matches!(
            client.pages(path, None, &mut Budget::new(), |_, _| Ok(())),
            Err(Error::UnsafeLink)
        ));
    }
}

#[test]
fn loops_limits_and_deadlines_are_enforced() {
    let server = Server::new(|path, base| {
        if path.starts_with("/user/repos") {
            return (
                200,
                vec![(
                    "Link".into(),
                    format!(
                        "<{base}/user/repos?per_page=100&visibility=all&affiliation=owner,collaborator,organization_member>; rel=\"next\""
                    ),
                )],
                b"[]".to_vec(),
            );
        }
        if path == "/slow" {
            thread::sleep(Duration::from_millis(150));
            return json("{}");
        }
        if path == "/large" {
            return (200, vec![], vec![b'x'; MAX_RESPONSE + 1]);
        }
        json("{}")
    });
    let client = server.client(true);
    assert!(matches!(client.repositories(), Err(Error::UnsafeLink)));
    let mut budget = Budget::new();
    assert!(matches!(
        client.get(client.url("/large").unwrap(), &mut budget, false, false),
        Err(Error::Limit)
    ));
    let mut budget = Budget::new();
    budget.bytes = MAX_TOTAL - 1;
    assert!(matches!(
        client.get(client.url("/small").unwrap(), &mut budget, false, false),
        Err(Error::Limit)
    ));
    let mut budget = Budget {
        deadline: Instant::now() + Duration::from_millis(30),
        bytes: 0,
        records: 0,
    };
    assert!(matches!(
        client.get(client.url("/slow").unwrap(), &mut budget, false, false),
        Err(Error::Timeout)
    ));
    let mut expired = Budget {
        deadline: Instant::now(),
        bytes: 0,
        records: 0,
    };
    assert!(matches!(
        client.get(client.url("/small").unwrap(), &mut expired, false, false),
        Err(Error::Timeout)
    ));
}

#[test]
fn export_preserves_pages_and_verifies_offline() {
    let server = Server::new(|path, base| {
        if path == "/repos/owner/repo" {
            return json(repo());
        }
        if path.starts_with("/repos/owner/repo/issues?") {
            return (200, vec![("Link".into(), format!("<{base}/repositories/42/issues?state=all&per_page=100&page=2>; rel=\"next\""))],
                br#"[{"id":1,"number":1,"title":"open","future":true},{"id":3,"number":3,"pull_request":{}}]"#.to_vec());
        }
        if path.starts_with("/repositories/42/issues?") {
            return json(r#"[{"id":2,"number":2,"state":"closed"}]"#);
        }
        if path.starts_with("/repos/owner/repo/issues/comments") {
            return json(
                r#"[{"id":8,"issue_url":"https://api.github.com/repos/owner/repo/issues/3","body":"PR comment"}]"#,
            );
        }
        if path.starts_with("/repos/owner/repo/pulls") {
            return json(r#"[{"id":30,"number":3,"state":"closed"}]"#);
        }
        if path.starts_with("/repos/owner/repo/releases/7/assets") {
            return json(r#"[{"id":9,"name":"asset"}]"#);
        }
        if path.starts_with("/repos/owner/repo/releases?") {
            return json(r#"[{"id":7,"name":"v1"}]"#);
        }
        json("[]")
    });
    let export = server.client(true).export("owner/repo").unwrap();
    assert_eq!(
        export
            .document
            .records
            .iter()
            .filter(|r| r.resource == Resource::Issues)
            .count(),
        2
    );
    assert_eq!(
        export
            .document
            .records
            .iter()
            .filter(|r| r.resource == Resource::PullRequests)
            .count(),
        1
    );
    assert!(
        export
            .document
            .records
            .iter()
            .any(|r| r.resource == Resource::IssueComments && r.issue_number == Some(3))
    );
    assert!(
        export
            .document
            .records
            .iter()
            .any(|r| r.resource == Resource::ReleaseAssets && r.release_id == Some(7))
    );
    let temp = tempfile::tempdir().unwrap();
    let vault = temp.path().join("vault");
    git_vault_storage::init_vault(&vault).unwrap();
    let creation = git_vault_storage::create_github_snapshot(
        &vault,
        &export.document,
        &export.pages,
        &export.started_at,
        &export.completed_at,
    )
    .unwrap();
    let raw = std::fs::read(
        vault
            .join("snapshots")
            .join(&creation.id)
            .join("data/github/raw/repository-000001.json"),
    )
    .unwrap();
    assert_eq!(raw, repo().as_bytes());
    let snapshot_dir = vault.join("snapshots").join(&creation.id);
    let manifest = std::fs::read_to_string(snapshot_dir.join("manifest.json")).unwrap();
    let normalized =
        std::fs::read_to_string(snapshot_dir.join("data/github/records.json")).unwrap();
    assert!(!manifest.contains("test-only-token") && !normalized.contains("test-only-token"));
    assert!(!String::from_utf8_lossy(&raw).contains("test-only-token"));
    #[cfg(windows)]
    assert_eq!(
        creation.state,
        git_vault_storage::PublicationState::PublishedWithUncertainDurability
    );
    assert!(
        git_vault_storage::verify(&vault, Some(&creation.id)).unwrap()[0]
            .1
            .is_clean()
    );
    let restored = temp.path().join("restored");
    git_vault_storage::restore_snapshot(&vault, &creation.id, &restored, false).unwrap();
    assert_eq!(
        std::fs::read(restored.join("github/raw/repository-000001.json")).unwrap(),
        raw
    );
    let incomplete = &export.pages[..1];
    assert!(
        git_vault_storage::create_github_snapshot(
            &vault,
            &export.document,
            incomplete,
            &export.started_at,
            &export.completed_at
        )
        .is_err()
    );
    assert_eq!(git_vault_storage::list_snapshots(&vault).unwrap().len(), 1);
    let mut altered: Value = serde_json::from_str(&manifest).unwrap();
    altered["github"]["inventory"][0]["completeness"] = "partial".into();
    std::fs::write(
        snapshot_dir.join("manifest.json"),
        serde_json::to_vec(&altered).unwrap(),
    )
    .unwrap();
    assert!(git_vault_storage::verify(&vault, Some(&creation.id)).is_err());
}

#[test]
fn repository_pagination_deduplicates_stable_ids() {
    let server = Server::new(|path, base| {
        if path.contains("page=2") {
            return json(&format!("[{}]", repo()));
        }
        (
            200,
            vec![(
                "Link".into(),
                format!(
                    "<{base}/user/repos?per_page=100&visibility=all&affiliation=owner,collaborator,organization_member&page=2>; rel=\"next\""
                ),
            )],
            format!("[{}]", repo()).into_bytes(),
        )
    });
    assert_eq!(server.client(true).repositories().unwrap().len(), 1);
}

#[test]
fn retry_and_decompressed_limits_are_enforced() {
    use std::{io::Write, sync::atomic::AtomicUsize};
    let mut compressed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    compressed.write_all(&vec![b'x'; MAX_RESPONSE + 1]).unwrap();
    let compressed = compressed.finish().unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let server = Server::new(move |path, _| {
        if path == "/compressed" {
            return (
                200,
                vec![("Content-Encoding".into(), "gzip".into())],
                compressed.clone(),
            );
        }
        if count.fetch_add(1, Ordering::Relaxed) < 2 {
            return status(503);
        }
        json("{}")
    });
    let client = server.client(true);
    let mut budget = Budget::new();
    assert!(
        client
            .get(client.url("/retry").unwrap(), &mut budget, false, false)
            .is_ok()
    );
    assert_eq!(attempts.load(Ordering::Relaxed), 3);
    assert!(matches!(
        client.get(
            client.url("/compressed").unwrap(),
            &mut budget,
            false,
            false
        ),
        Err(Error::Limit)
    ));
}

#[test]
fn failed_resource_and_cross_origin_redirect_never_publish_or_forward() {
    let victim = Server::new(|_, _| json("{}"));
    let destination = format!("{}/repos/other/repo", victim.origin);
    let server = Server::new(move |path, _| {
        if path == "/repos/a/redirect" {
            return (302, vec![("Location".into(), destination.clone())], vec![]);
        }
        if path == "/repos/owner/repo" {
            return json(repo());
        }
        if path.starts_with("/repos/owner/repo/pulls") {
            return status(403);
        }
        json("[]")
    });
    let client = server.client(true);
    assert!(matches!(
        client.repository("a/redirect"),
        Err(Error::UnsafeLink)
    ));
    assert!(victim.requests.lock().unwrap().is_empty());
    assert!(matches!(client.export("owner/repo"), Err(Error::Forbidden)));
}

#[test]
fn pagination_cannot_change_scope_or_skip_pages() {
    for link in [
        "/user/repos?per_page=100&visibility=all&affiliation=owner,collaborator,organization_member&page=3",
        "/user/repos?per_page=100&visibility=public&affiliation=owner,collaborator,organization_member&page=2",
    ] {
        let server = Server::new(move |_, base| {
            (
                200,
                vec![("Link".into(), format!("<{base}{link}>; rel=\"next\""))],
                b"[]".to_vec(),
            )
        });
        assert!(matches!(
            server.client(true).repositories(),
            Err(Error::UnsafeLink)
        ));
    }
}

#[test]
fn release_asset_download_is_bounded_and_redirects_do_not_leak() {
    let server = Server::new(|path, _| match path {
        "/repos/owner/repo/releases/assets/1" => (200, vec![], b"abc".to_vec()),
        "/repos/owner/repo/releases/assets/3" => (200, vec![], b"x".to_vec()),
        "/repos/owner/repo/releases/assets/2" => (
            302,
            vec![("Location".into(), "https://example.invalid/asset".into())],
            vec![],
        ),
        _ => status(404),
    });
    let client = server.client(true);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("asset");
    client.download_asset("owner/repo", 1, 3, &path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"abc");
    assert!(
        client
            .download_asset("owner/repo", 1, 2, &temp.path().join("wrong"))
            .is_err()
    );
    let redirect = client.download_asset("owner/repo", 2, 0, &temp.path().join("redirect"));
    assert!(matches!(redirect, Err(Error::UnsafeLink)));
    assert!(
        !redirect
            .unwrap_err()
            .to_string()
            .contains("test-only-token")
    );
    let malformed = client.download_asset("owner/repo", 3, 3, &temp.path().join("malformed"));
    assert!(matches!(malformed, Err(Error::InvalidResponse)));
    assert!(
        !malformed
            .unwrap_err()
            .to_string()
            .contains("test-only-token")
    );
    assert!(matches!(
        client.download_asset(
            "owner/repo",
            1,
            129 * 1024 * 1024,
            &temp.path().join("large")
        ),
        Err(Error::Limit)
    ));
    let requests = server.requests.lock().unwrap();
    assert!(requests.iter().all(|r| {
        r.starts_with("GET ")
            && r.to_lowercase()
                .contains("accept: application/octet-stream")
    }));
}
