mod fetch;
mod model;

use clap::{Parser, Subcommand};
use fetch::{AppError, AppResult, Global};
use model::{apply_fields, FeedOut};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "rss-cli", version, about = "Composable RSS/Atom/RDF toolkit")]
struct Cli {
    /// Cache directory for fetched feeds
    #[arg(long, global = true, default_value = "~/.cache/rss-cli")]
    cache_dir: String,
    /// HTTP User-Agent
    #[arg(long, global = true, default_value = "rss-cli/0.1 (+https://github.com/dzimet/rss-cli)")]
    user_agent: String,
    /// HTTP timeout in seconds
    #[arg(long, global = true, default_value_t = 30)]
    timeout: u64,
    /// Never touch the network; fail if not cached
    #[arg(long, global = true)]
    offline: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Parse a feed into normalized JSON or text
    Parse(ParseArgs),
    /// Fetch raw feed bytes (with conditional GET caching)
    Fetch(FetchArgs),
    /// Report structural problems; exit 1 if found
    Validate(ValidateArgs),
    /// List items present in NEW but absent from OLD
    Diff(DiffArgs),
    /// Find feed URLs advertised in an HTML page
    Discover(DiscoverArgs),
}

#[derive(Parser)]
struct ParseArgs {
    /// Feed URL or local file
    source: String,
    #[arg(long, default_value = "json")]
    format: String,
    /// Cache HTTP fetches (conditional GET)
    #[arg(long)]
    cache: bool,
    /// Serve HTTP fetches from cache if fresher than N minutes
    #[arg(long)]
    max_age_min: Option<u64>,
    #[arg(long)]
    max_items: Option<usize>,
    /// Only items published/updated at or after this RFC3339 date
    #[arg(long)]
    since: Option<String>,
    /// Comma-separated item fields to keep (e.g. "id,title,link,published")
    #[arg(long)]
    fields: Option<String>,
}

#[derive(Parser)]
struct FetchArgs {
    url: String,
    /// Write body to this file instead of stdout
    #[arg(long)]
    out: Option<PathBuf>,
    /// Print cache status JSON to stderr and keep body on stdout
    #[arg(long)]
    status_json: bool,
}

#[derive(Parser)]
struct ValidateArgs {
    source: String,
    #[arg(long)]
    cache: bool,
    #[arg(long)]
    max_age_min: Option<u64>,
    /// Treat warnings as errors
    #[arg(long)]
    strict: bool,
}

#[derive(Parser)]
struct DiffArgs {
    /// Feed with the newest state
    new: String,
    /// Baseline feed
    old: String,
    #[arg(long)]
    cache: bool,
    #[arg(long)]
    max_age_min: Option<u64>,
    /// Full item objects as JSON instead of key<TAB>title lines
    #[arg(long)]
    json: bool,
}

#[derive(Parser)]
struct DiscoverArgs {
    /// HTML page URL or file
    source: String,
    /// Resolve relative hrefs against this URL (required for file input)
    #[arg(long)]
    base: Option<String>,
    #[arg(long)]
    cache: bool,
    #[arg(long)]
    max_age_min: Option<u64>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let cache_dir = shellexpand_tilde(&cli.cache_dir);
    let g = Global {
        cache_dir,
        user_agent: cli.user_agent,
        timeout_secs: cli.timeout,
        offline: cli.offline,
    };
    match run(&cli.cmd, &g) {
        Ok(()) => ExitCode::SUCCESS,
        Err(AppError::Fetch(m)) => {
            eprintln!("fetch error: {m}");
            ExitCode::from(3)
        }
        Err(AppError::Parse(m)) => {
            eprintln!("parse error: {m}");
            ExitCode::from(4)
        }
    }
}

fn shellexpand_tilde(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(s)
}

fn run(cmd: &Cmd, g: &Global) -> AppResult<()> {
    match cmd {
        Cmd::Parse(a) => cmd_parse(a, g),
        Cmd::Fetch(a) => cmd_fetch(a, g),
        Cmd::Validate(a) => cmd_validate(a, g),
        Cmd::Diff(a) => cmd_diff(a, g),
        Cmd::Discover(a) => cmd_discover(a, g),
    }
}

fn load(source: &str, g: &Global, cache: bool, max_age_min: Option<u64>) -> AppResult<(FeedOut, Vec<u8>)> {
    let f = fetch::get(source, g, cache, max_age_min)?;
    let feed = fetch::parse_body(&f.body)?;
    let out = FeedOut::from_feed(feed, Some(f.cache));
    Ok((out, f.body))
}

fn cmd_parse(a: &ParseArgs, g: &Global) -> AppResult<()> {
    let (mut out, _body) = load(&a.source, g, a.cache, a.max_age_min)?;
    if let Some(s) = &a.since {
        let cutoff = parse_date(s).ok_or_else(|| {
            AppError::Parse(format!("bad --since {s:?}: use RFC3339 or YYYY-MM-DD"))
        })?;
        out.items.retain(|i| {
            i.published.unwrap_or(i.updated.unwrap_or(chrono::DateTime::<chrono::Utc>::MIN_UTC))
                >= cutoff
        });
    }
    if let Some(n) = a.max_items {
        out.items.truncate(n);
    }
    if let Some(f) = &a.fields {
        apply_fields(&mut out, f);
    }
    match a.format.as_str() {
        "json" => serde_json::to_writer(std::io::stdout().lock(), &out)
            .map_err(|e| AppError::Parse(e.to_string()))?,
        "text" => print_text(&out),
        other => return Err(AppError::Parse(format!("unknown --format {other}"))),
    }
    println!();
    Ok(())
}

fn parse_date(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&chrono::Utc))
        .ok()
        .or_else(|| {
            chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .map(|d| d.and_hms_opt(0, 0, 0).unwrap().and_utc())
        })
}

fn print_text(f: &FeedOut) {
    println!(
        "{} ({} items, format={}, cache={})",
        f.title.as_deref().unwrap_or("(untitled)"),
        f.items.len(),
        f.format,
        f.cache.as_ref().map(|c| c.status.as_str()).unwrap_or("-")
    );
    for i in &f.items {
        let date = i
            .published
            .or(i.updated)
            .map(|d| d.date_naive().to_string())
            .unwrap_or_default();
        println!("  {date}  {}", i.title.as_deref().unwrap_or("(untitled)"));
        if let Some(l) = &i.link {
            println!("          {l}");
        }
    }
}

fn cmd_fetch(a: &FetchArgs, g: &Global) -> AppResult<()> {
    let f = fetch::get(&a.url, g, true, None)?;
    if a.status_json {
        eprintln!("{}", serde_json::to_string(&f.cache).unwrap_or_default());
    }
    match &a.out {
        Some(p) => std::fs::write(p, &f.body).map_err(|e| AppError::Fetch(e.to_string()))?,
        None => {
            use std::io::Write;
            std::io::stdout()
                .lock()
                .write_all(&f.body)
                .map_err(|e| AppError::Fetch(e.to_string()))?;
        }
    }
    Ok(())
}

fn cmd_validate(a: &ValidateArgs, g: &Global) -> AppResult<()> {
    let (out, _body) = load(&a.source, g, a.cache, a.max_age_min)?;
    let mut issues: Vec<String> = Vec::new();
    if out.title.is_none() {
        issues.push("warn feed missing title".into());
    }
    if out.link.is_none() {
        issues.push("warn feed missing link".into());
    }
    if out.items.is_empty() {
        issues.push("warn feed has no items".into());
    }
    for (n, i) in out.items.iter().enumerate() {
        if i.title.as_deref().unwrap_or("").trim().is_empty() {
            issues.push(format!("warn item[{n}] missing title"));
        }
        if i.id.is_empty() {
            issues.push(format!("warn item[{n}] missing id/guid"));
        }
        match &i.link {
            None => issues.push(format!("warn item[{n}] missing link")),
            Some(l) => {
                if url::Url::parse(l).is_err() {
                    issues.push(format!("error item[{n}] bad link {l:?}"));
                }
            }
        }
        if i.published.is_none() && i.updated.is_none() {
            issues.push(format!("warn item[{n}] no valid date"));
        }
    }
    let failing = issues
        .iter()
        .any(|s| s.starts_with("error") || (a.strict && s.starts_with("warn")));
    for line in &issues {
        println!("{line}");
    }
    println!("{} issue(s)", issues.len());
    if failing {
        std::process::exit(1);
    }
    Ok(())
}

fn cmd_diff(a: &DiffArgs, g: &Global) -> AppResult<()> {
    let (new_out, _) = load(&a.new, g, a.cache, a.max_age_min)?;
    let (old_out, _) = load(&a.old, g, a.cache, a.max_age_min)?;
    let known: std::collections::HashSet<String> = old_out
        .items
        .iter()
        .map(model::item_key)
        .collect();
    let fresh: Vec<_> = new_out
        .items
        .iter()
        .filter(|i| !known.contains(&model::item_key(i)))
        .collect();
    if a.json {
        serde_json::to_writer(std::io::stdout().lock(), &fresh)
            .map_err(|e| AppError::Parse(e.to_string()))?;
        println!();
    } else {
        for i in &fresh {
            println!("{}\t{}", model::item_key(i), i.title.as_deref().unwrap_or(""));
        }
    }
    Ok(())
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let re = regex::Regex::new(&format!("(?i){name}\\s*=\\s*\"([^\"]*)\"|{name}\\s*=\\s*'([^']*)'|{name}\\s*=\\s*([^\\s>]+)")).ok()?;
    re.captures(tag).map(|c| {
        c.get(1)
            .or_else(|| c.get(2))
            .or_else(|| c.get(3))
            .map(|m| m.as_str().to_string())
            .unwrap_or_default()
    })
}

fn cmd_discover(a: &DiscoverArgs, g: &Global) -> AppResult<()> {
    let f = fetch::get(&a.source, g, a.cache, a.max_age_min)?;
    let html = String::from_utf8_lossy(&f.body).into_owned();
    let base = match (&a.base, url::Url::parse(&a.source)) {
        (Some(b), _) => url::Url::parse(b).ok(),
        (None, Ok(u)) => Some(u),
        (None, Err(_)) => None,
    };
    let tag_re = regex::Regex::new(r"(?is)<link\b[^>]*>").unwrap();
    let mut found = Vec::new();
    for m in tag_re.find_iter(&html) {
        let tag = m.as_str();
        let rel = attr(tag, "rel").unwrap_or_default().to_lowercase();
        let typ = attr(tag, "type").unwrap_or_default().to_lowercase();
        if !rel.contains("alternate") {
            continue;
        }
        if typ != "application/rss+xml" && typ != "application/atom+xml" {
            continue;
        }
        let Some(href) = attr(tag, "href") else { continue };
        let abs = match &base {
            Some(b) => b.join(&href).map(|u| u.to_string()).unwrap_or(href),
            None => href,
        };
        found.push(serde_json::json!({
            "url": abs,
            "type": typ,
            "title": attr(tag, "title"),
        }));
    }
    serde_json::to_writer_pretty(std::io::stdout().lock(), &found)
        .map_err(|e| AppError::Parse(e.to_string()))?;
    println!();
    Ok(())
}
