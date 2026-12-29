use chrono::{DateTime, Utc};
use feed_rs::model::{Entry, Feed, FeedType, Text};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Normalized feed — the stable output contract for consumers (see README).
#[derive(Serialize)]
pub struct FeedOut {
    pub format: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    pub items: Vec<ItemOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheOut>,
}

#[derive(Serialize)]
pub struct ItemOut {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    /// RFC3339, resolved from the best available source date
    /// (RSS: pubDate with dc:date fallback — handled by the parser).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub enclosures: Vec<EnclosureOut>,
}

#[derive(Serialize)]
pub struct EnclosureOut {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
}

#[derive(Serialize)]
pub struct CacheOut {
    pub status: String, // "updated" | "not-modified" | "cache" | "direct"
    pub fetched_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,
}

fn text_of(t: &Option<Text>) -> Option<String> {
    let c = t.as_ref().map(|t| t.content.clone())?;
    if c.trim().is_empty() {
        None
    } else {
        Some(c)
    }
}

fn feed_type_str(ft: FeedType) -> String {
    match ft {
        FeedType::Atom => "atom",
        FeedType::JSON => "json",
        FeedType::RSS0 => "rss0",
        FeedType::RSS1 => "rdf",
        FeedType::RSS2 => "rss2",
    }
    .to_string()
}

fn link_of(links: &[feed_rs::model::Link]) -> Option<String> {
    let mut alternates = links
        .iter()
        .filter(|l| l.rel.as_deref().unwrap_or("alternate") == "alternate");
    alternates
        .find(|l| {
            l.media_type
                .as_ref()
                .map(|m| m.to_string() == "text/html")
                .unwrap_or(true)
        })
        .or_else(|| alternates.next())
        .or_else(|| links.first())
        .map(|l| l.href.clone())
}

/// Stable item key for diffing: id → link → content hash.
pub fn item_key(item: &ItemOut) -> String {
    if !item.id.is_empty() {
        return format!("id:{}", item.id);
    }
    if let Some(link) = &item.link {
        return format!("link:{link}");
    }
    let basis = format!(
        "{}|{}",
        item.title.as_deref().unwrap_or(""),
        item.published.map(|d| d.to_rfc3339()).unwrap_or_default()
    );
    format!("hash:{:x}", Sha256::digest(basis))
}

impl FeedOut {
    pub fn from_feed(feed: Feed, cache: Option<CacheOut>) -> Self {
        FeedOut {
            format: feed_type_str(feed.feed_type),
            id: if feed.id.is_empty() { None } else { Some(feed.id) },
            title: text_of(&feed.title),
            description: text_of(&feed.description),
            link: link_of(&feed.links),
            language: feed.language.clone(),
            updated: feed.updated,
            published: feed.published,
            generator: feed.generator.map(|g| g.content),
            image: feed.logo.as_ref().map(|i| i.uri.clone()),
            authors: feed.authors.iter().map(|p| p.name.clone()).collect(),
            categories: feed.categories.iter().map(|c| c.term.clone()).collect(),
            items: feed.entries.into_iter().map(ItemOut::from_entry).collect(),
            cache,
        }
    }
}

impl ItemOut {
    pub fn from_entry(entry: Entry) -> Self {
        ItemOut {
            id: entry.id.clone(),
            title: text_of(&entry.title),
            link: link_of(&entry.links),
            description: text_of(&entry.summary),
            content: entry.content.and_then(|c| c.body),
            authors: entry.authors.iter().map(|p| p.name.clone()).collect(),
            categories: entry.categories.iter().map(|c| c.term.clone()).collect(),
            published: entry.published,
            updated: entry.updated,
            enclosures: entry
                .media
                .iter()
                .flat_map(|m| m.content.iter())
                .filter_map(|c| {
                    c.url.as_ref().map(|u| EnclosureOut {
                        url: u.to_string(),
                        mime_type: c.content_type.as_ref().map(|t| t.to_string()),
                        length: c.size,
                    })
                })
                .collect(),
        }
    }
}

/// Subset of fields applied to items (global --fields).
pub fn apply_fields(feed: &mut FeedOut, fields: &str) {
    let keep: Vec<&str> = fields.split(',').map(|f| f.trim()).collect();
    let keep = |name: &str| keep.iter().any(|k| *k == "*" || *k == name);
    for item in &mut feed.items {
        if !keep("title") {
            item.title = None;
        }
        if !keep("link") {
            item.link = None;
        }
        if !keep("description") {
            item.description = None;
        }
        if !keep("content") {
            item.content = None;
        }
        if !keep("authors") {
            item.authors.clear();
        }
        if !keep("categories") {
            item.categories.clear();
        }
        if !keep("published") {
            item.published = None;
        }
        if !keep("updated") {
            item.updated = None;
        }
        if !keep("enclosures") {
            item.enclosures.clear();
        }
    }
}
