use assert_cmd::Command;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

fn fixtures() -> std::path::PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures"].iter().collect()
}

fn cli() -> Command {
    Command::cargo_bin("rss-cli").unwrap()
}

fn json_of(args: &[&str]) -> serde_json::Value {
    let out = cli().args(args).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn parse_rss2_normalizes_dates_enclosures_image() {
    let f = fixtures();
    let v = json_of(&["parse", f.join("rss2.xml").to_str().unwrap()]);
    assert_eq!(v["format"], "rss2");
    assert_eq!(v["image"], "https://example.com/podcast/art.jpg");
    let items = v["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    // dc:date fallback on item 1
    assert_eq!(items[0]["published"], "2026-12-01T10:00:00Z");
    assert_eq!(items[0]["id"], "ep-001");
    assert_eq!(items[0]["enclosures"][0]["url"], "https://example.com/ep1.mp3");
    assert_eq!(items[0]["enclosures"][0]["length"], 12345678);
    // pubDate on item 2
    assert_eq!(items[1]["published"], "2026-12-22T08:30:00Z");
}

#[test]
fn parse_atom_prefers_alternate_link_and_maps_summary_content() {
    let f = fixtures();
    let v = json_of(&["parse", f.join("atom.xml").to_str().unwrap()]);
    let item = &v["items"][0];
    assert_eq!(item["link"], "https://example.org/blog/caching");
    assert_eq!(item["description"], "Short summary");
    assert_eq!(item["content"], "<p>Full text here</p>");
    assert_eq!(item["authors"][0], "Alice");
    // self link must not shadow the alternate link
    assert_eq!(v["link"], "https://example.org/blog");
}

#[test]
fn parse_rdf_dc_date() {
    let f = fixtures();
    let v = json_of(&["parse", f.join("rdf.xml").to_str().unwrap()]);
    assert_eq!(v["format"], "rdf");
    assert_eq!(v["items"][0]["published"], "2026-11-02T18:00:00Z");
}

#[test]
fn parse_filters_since_max_items_and_fields() {
    let f = fixtures();
    let src = f.join("rss2.xml");
    let v = json_of(&[
        "parse", src.to_str().unwrap(),
        "--since", "2026-12-20",
    ]);
    assert_eq!(v["items"].as_array().unwrap().len(), 1);
    let v = json_of(&["parse", src.to_str().unwrap(), "--max-items", "1"]);
    assert_eq!(v["items"].as_array().unwrap().len(), 1);
    let v = json_of(&["parse", src.to_str().unwrap(), "--fields", "id,title"]);
    let it = &v["items"][0];
    assert!(it.get("link").is_none());
    assert_eq!(it["title"], "Episode One");
}

#[test]
fn diff_lists_only_new_items() {
    let f = fixtures();
    let out = cli()
        .args([
            "diff",
            f.join("rss2.xml").to_str().unwrap(),
            f.join("rss2_old.xml").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("id:ep-002"), "{stdout}");
    assert!(!stdout.contains("ep-001"), "{stdout}");
}

#[test]
fn validate_exit_codes() {
    let f = fixtures();
    // good feed
    cli().args(["validate", f.join("rss2.xml").to_str().unwrap()])
        .assert()
        .success();
    // bad feed: missing title is a warning -> strict fails, default passes
    let bad = f.join("bad_no_title.xml");
    std::fs::write(
        &bad,
        std::fs::read_to_string(fixtures().join("rss2.xml")).unwrap().replace("<title>Episode One</title>", ""),
    )
    .unwrap();
    cli().args(["validate", bad.to_str().unwrap()]).assert().success();
    cli().args(["validate", "--strict", bad.to_str().unwrap()])
        .assert()
        .code(1)
        .stdout(predicates::str::contains("missing title"));
}

#[test]
fn discover_finds_rss_and_atom_links() {
    let f = fixtures();
    let v = json_of(&[
        "discover",
        f.join("page.html").to_str().unwrap(),
        "--base",
        "https://example.com/blog/",
    ]);
    let arr = v.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["url"], "https://example.com/feed.xml");
    assert_eq!(arr[1]["url"], "https://cdn.example.org/atom");
}

#[test]
fn offline_without_cache_fails_with_exit_3() {
    let dir = tempfile::tempdir().unwrap();
    cli()
        .arg("--offline")
        .arg("--cache-dir")
        .arg(dir.path())
        .args(["parse", "https://example.invalid/feed.xml"])
        .assert()
        .code(3);
}

// --- conditional GET against a throwaway local server ---

fn serve_once_with_etag(body: &'static str, etag: &'static str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).to_lowercase();
            let resp = if head.contains(&format!("if-none-match: {etag}")) {
                format!("HTTP/1.1 304 Not Modified\r\nETag: {etag}\r\n\r\n")
            } else {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/rss+xml\r\nETag: {etag}\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
            };
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    port
}

#[test]
fn conditional_get_reports_updated_then_not_modified() {
    let f = fixtures();
    let body: String = std::fs::read_to_string(f.join("rss2.xml")).unwrap();
    let body: &'static str = Box::leak(body.into_boxed_str());
    let port = serve_once_with_etag(body, "\"abc123\"");
    let dir = tempfile::tempdir().unwrap();
    let url = format!("http://127.0.0.1:{port}/feed.xml");

    let v = json_of(&[
        "--cache-dir", dir.path().to_str().unwrap(),
        "parse", "--cache", &url,
    ]);
    assert_eq!(v["cache"]["status"], "updated");
    assert_eq!(v["items"].as_array().unwrap().len(), 2);

    let v = json_of(&[
        "--cache-dir", dir.path().to_str().unwrap(),
        "parse", "--cache", &url,
    ]);
    assert_eq!(v["cache"]["status"], "not-modified");
    assert_eq!(v["cache"]["etag"], "\"abc123\"");
    assert_eq!(v["items"].as_array().unwrap().len(), 2);

    // offline now succeeds from cache
    let v = json_of(&[
        "--cache-dir", dir.path().to_str().unwrap(),
        "--offline", "parse", "--cache", &url,
    ]);
    assert_eq!(v["cache"]["status"], "cache");
}

#[test]
fn max_age_min_serves_stale_cache_without_network() {
    let f = fixtures();
    let dir = tempfile::tempdir().unwrap();
    let url = "http://127.0.0.1:1/never.served";
    // pre-seed the cache entries the CLI would use
    let key = {
        use sha2::Digest;
        format!("{:x}", sha2::Sha256::digest(url.as_bytes()))
    };
    std::fs::create_dir_all(dir.path().join("entries")).unwrap();
    std::fs::write(
        dir.path().join("entries").join(format!("{key}.body")),
        std::fs::read(f.join("rss2.xml")).unwrap(),
    )
    .unwrap();
    let meta = format!(
        r#"{{"url":"{url}","etag":null,"last_modified":null,"fetched_at":"{}"}}"#,
        chrono::Utc::now().to_rfc3339()
    );
    std::fs::write(
        dir.path().join("entries").join(format!("{key}.meta.json")),
        meta,
    )
    .unwrap();
    let v = json_of(&[
        "--cache-dir", dir.path().to_str().unwrap(),
        "parse", "--cache", "--max-age-min", "60", url,
    ]);
    assert_eq!(v["cache"]["status"], "cache");
    assert_eq!(v["items"].as_array().unwrap().len(), 2);
}
