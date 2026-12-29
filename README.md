# rss-cli

[![CI](https://github.com/dzimet/rss-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/dzimet/rss-cli/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

A composable RSS/Atom/RDF toolkit in Rust. One static binary; every output is
JSON, TSV, or plain text so it composes in pipes and shells.

Designed so feed consumers (e.g. a PHP widget like feed2js, or an RSS library
like onyx-rss) can shell out to it for the parts that are painful in their own
stack: conditional GET caching, format normalization (RSS 2.0 / 0.9x / 1.0 RDF /
Atom / JSON feeds), encoding handling, date normalization, and new-item
detection. No changes to those projects were made or assumed.

## Install

```
cargo build --release      # binary at target/release/rss-cli
```

## Commands

```
rss-cli [--cache-dir DIR] [--user-agent UA] [--timeout SECS] [--offline] <cmd>

parse    <source> [--format json|text] [--cache] [--max-age-min N]
                   [--max-items N] [--since DATE] [--fields f1,f2]
fetch    <url> [--out FILE] [--status-json]
validate <source> [--cache] [--strict]
diff     <new> <old> [--json] [--cache]
discover <html>   [--base URL]
```

`<source>` is an `http(s)://` URL or a local file.

### parse

Normalizes any supported feed format into one JSON shape (see contract below).

```
rss-cli parse --cache --max-age-min 60 --fields id,title,link,published https://…
rss-cli parse --format text https://…          # human summary
rss-cli parse feed.xml --since 2026-12-01 | jq .items
```

### fetch

Raw bytes with the same conditional-GET cache: writes/refreshes the cache entry
and emits the body. `--status-json` prints the cache status to stderr so stdout
stays pure body.

```
rss-cli fetch https://… -o /tmp/feed.xml
rss-cli fetch https://… --status-json > /dev/null   # {"status":"not-modified",…}
```

### validate

Reports structural problems (missing titles/links/dates/guids, non-absolute
links, empty feeds). Exit `0` clean; `1` on errors — with `--strict`, warnings
also fail — so it plugs into CI or a pre-publish check.

### diff

Stable item keys (`id:` guid → `link:` fallback → content `hash:`); prints items
present in `new` but not in `old`. This is the "new episodes" primitive:

```
rss-cli diff --cache https://…/feed.xml state/last.xml | jq -r '.[].title'
```

With `--json` the full normalized item objects are emitted; otherwise
`key<TAB>title` lines you can `cut`/`grep`.

### discover

Extracts `<link rel="alternate" type="application/{rss,atom}+xml">` from an HTML
page (relative hrefs resolved against `--base` or the fetched URL).

## Output contract

`parse` output is stable within a major version; consumers should ignore
unknown fields.

```jsonc
{
  "format": "rss2",                      // rss2 | rss1(rdf)→"rdf" | rss0 | atom | json
  "id": "urn:…",                         // present for atom/rdf
  "title": "Feed title",
  "description": "…",
  "link": "https://site.example",        // rel=alternate preferred
  "language": "en-us",
  "updated": "2026-12-20T12:00:00Z",     // RFC3339 UTC
  "published": "…",
  "generator": "…",
  "image": "https://…/art.jpg",          // feed channel image/logo
  "authors": ["…"],
  "categories": ["tech"],
  "items": [{
    "id": "ep-001",                      // guid / atom id / permalink
    "title": "…",
    "link": "https://…",                 // alternate text/html preferred
    "description": "…",                  // summary / RSS description (raw markup)
    "content": "…",                      // full body when present (atom content / content:encoded)
    "authors": ["…"],
    "categories": ["…"],
    "published": "2026-12-01T10:00:00Z", // pubDate, dc:date, atom published — normalized
    "updated": "…",
    "enclosures": [{"url": "…", "mime_type": "audio/mpeg", "length": 123}]
  }],
  "cache": {"status": "updated", "fetched_at": "…", "etag": "…", "last_modified": "…"}
}
```

Normalization handled for consumers (the historically annoying parts):
RSS2 `pubDate` vs RDF/Atom `dc:date` fallbacks; Atom `link rel=alternate`
preferred over `self`/`edit-media`; `guid isPermaLink` variants; RFC3339 UTC
dates everywhere; enclosures surfaced from `<enclosure>` *and* MediaRSS;
XML encoding declarations honored and converted to UTF-8 output.

## Cache / conditional GET

`--cache` on `parse`/`validate`/`diff`/`discover`, always on for `fetch`.
Entries live in `--cache-dir` (default `~/.cache/rss-cli`) keyed by URL hash,
body + `.meta.json` (ETag, Last-Modified, fetched_at). Behavior mirrors the
on-disk semantics both PHP ancestors use: 304 refreshes the entry and serves
the cached body (`status: "not-modified"`); `--max-age-min N` serves the cache
without any network call (`status: "cache"`); `--offline` uses cache only and
fails with exit 3 if absent.

## Exit codes

| code | meaning                                |
|------|----------------------------------------|
| 0    | success / no validation errors         |
| 1    | validation errors (strict: warnings)   |
| 2    | usage error                            |
| 3    | fetch / network / offline miss         |
| 4    | not a well-formed, recognized feed     |

## Why this exists (mapping to the projects that might use it)

- **onyx-rss** hand-rolls exactly the pipeline this replaces at the shell
  boundary: fetch modes, cached validators peeked for conditional GET, 304
  fallback to cache, cache expiry, encoding conversion, RSS/RDF/Atom handler
  dispatch, meta/items/image data keys, and per-item exception handling.
  `parse --cache`, `fetch --status-json`, and `validate` are that feature set,
  callable from any language as one subprocess.
- **feed2js** needs fetch-with-cache (user-agent, cache expiry), RSS+Atom
  dispatch, `dc:date`→`pubDate` fallback timestamps, and item title/link/date —
  i.e. `parse --fields id,title,link,published` piped into whatever emits the
  JS blob; `discover` covers "point me at a site, find the feed".
- **spiritwriter/ibis-style schedulers**: `diff` gives cron-driven "new items
  since last run" without any library integration at all.

## Development

```
cargo test        # 10 integration tests; network-free (local mini-server for 304)
```
