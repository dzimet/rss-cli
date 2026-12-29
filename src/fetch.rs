use crate::model::CacheOut;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Global {
    pub cache_dir: PathBuf,
    pub user_agent: String,
    pub timeout_secs: u64,
    pub offline: bool,
}

#[derive(Debug)]
pub enum AppError {
    Fetch(String),
    Parse(String),
}

pub type AppResult<T> = Result<T, AppError>;

pub struct Fetched {
    pub body: Vec<u8>,
    pub cache: CacheOut,
}

#[derive(Serialize, Deserialize)]
struct Meta {
    url: String,
    etag: Option<String>,
    last_modified: Option<String>,
    fetched_at: DateTime<Utc>,
}

fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

fn entry_paths(cache_dir: &Path, url: &str) -> (PathBuf, PathBuf) {
    let key = format!("{:x}", Sha256::digest(url.as_bytes()));
    (
        cache_dir.join("entries").join(format!("{key}.body")),
        cache_dir.join("entries").join(format!("{key}.meta.json")),
    )
}

pub fn get(source: &str, g: &Global, cache_enabled: bool, max_age_min: Option<u64>) -> AppResult<Fetched> {
    if !is_url(source) {
        let body = fs::read(source).map_err(|e| AppError::Fetch(format!("cannot read {source}: {e}")))?;
        return Ok(Fetched {
            body,
            cache: CacheOut {
                status: "direct".into(),
                fetched_at: Utc::now(),
                etag: None,
                last_modified: None,
            },
        });
    }

    let (body_path, meta_path) = entry_paths(&g.cache_dir, source);
    let meta: Option<Meta> = if cache_enabled {
        fs::File::open(&meta_path)
            .ok()
            .and_then(|f| serde_json::from_reader(std::io::BufReader::new(f)).ok())
    } else {
        None
    };

    if g.offline {
        if let Some(m) = &meta {
            if let Ok(body) = fs::read(&body_path) {
                return Ok(Fetched {
                    body,
                    cache: CacheOut {
                        status: "cache".into(),
                        fetched_at: m.fetched_at,
                        etag: m.etag.clone(),
                        last_modified: m.last_modified.clone(),
                    },
                });
            }
        }
        return Err(AppError::Fetch(format!(
            "--offline: no cached copy of {source}"
        )));
    }

    if let Some(m) = &meta {
        if let Some(min) = max_age_min {
            if m.fetched_at + chrono::Duration::minutes(min as i64) > Utc::now() {
                if let Ok(body) = fs::read(&body_path) {
                    return Ok(Fetched {
                        body,
                        cache: CacheOut {
                            status: "cache".into(),
                            fetched_at: m.fetched_at,
                            etag: m.etag.clone(),
                            last_modified: m.last_modified.clone(),
                        },
                    });
                }
            }
        }
    }

    let mut req = ureq::AgentBuilder::new()
        .user_agent(&g.user_agent)
        .timeout(std::time::Duration::from_secs(g.timeout_secs))
        .build()
        .get(source);
    if let Some(m) = &meta {
        if let Some(etag) = &m.etag {
            req = req.set("If-None-Match", etag);
        }
        if let Some(lm) = &m.last_modified {
            req = req.set("If-Modified-Since", lm);
        }
    }

    let now = Utc::now();
    let resp = match req.call() {
        Ok(resp) if resp.status() == 304 => {
            let m = meta.ok_or_else(|| {
                AppError::Fetch(format!("{source}: 304 but no cached body to fall back to"))
            })?;
            let body = fs::read(&body_path)
                .map_err(|e| AppError::Fetch(format!("cache body unreadable: {e}")))?;
            let _ = fs::File::create(&meta_path).map(|f| {
                serde_json::to_writer(
                    f,
                    &Meta {
                        fetched_at: now,
                        ..m.clone_meta(source)
                    },
                )
            });
            return Ok(Fetched {
                body,
                cache: CacheOut {
                    status: "not-modified".into(),
                    fetched_at: now,
                    etag: m.etag.clone(),
                    last_modified: m.last_modified.clone(),
                },
            });
        }
        Ok(resp) => resp,
        Err(e) => return Err(AppError::Fetch(format!("{source}: {e}"))),
    };
    let status = resp.status();
    if !(200..300).contains(&status) {
        return Err(AppError::Fetch(format!("{source}: HTTP {status}")));
    }
    let etag = resp.header("ETag").map(|s| s.to_string());
    let last_modified = resp.header("Last-Modified").map(|s| s.to_string());
    let mut body = Vec::new();
    resp.into_reader()
        .read_to_end(&mut body)
        .map_err(|e| AppError::Fetch(format!("{source}: read failed: {e}")))?;
    if cache_enabled {
        if let Some(parent) = body_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&body_path, &body);
        let _ = fs::File::create(&meta_path).map(|f| {
            serde_json::to_writer(
                f,
                &Meta {
                    url: source.to_string(),
                    etag: etag.clone(),
                    last_modified: last_modified.clone(),
                    fetched_at: now,
                },
            )
        });
    }
    Ok(Fetched {
        body,
        cache: CacheOut {
            status: "updated".into(),
            fetched_at: now,
            etag,
            last_modified,
        },
    })
}

impl Meta {
    fn clone_meta(&self, url: &str) -> Meta {
        Meta {
            url: url.to_string(),
            etag: self.etag.clone(),
            last_modified: self.last_modified.clone(),
            fetched_at: self.fetched_at,
        }
    }
}

pub fn parse_body(body: &[u8]) -> AppResult<feed_rs::model::Feed> {
    feed_rs::parser::parse(std::io::Cursor::new(body))
        .map_err(|e| AppError::Parse(format!("feed parse error: {e}")))
}

