//! Embedded styles, scripts and the icon. The CSP allows no others and nothing inline.

use std::hash::{DefaultHasher, Hash, Hasher};

use axum::Router;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;

const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";

const FILES: [(&str, &str, &str); 12] = [
    (
        "/static/tokens.css",
        CSS,
        include_str!("../../static/tokens.css"),
    ),
    (
        "/static/layout.css",
        CSS,
        include_str!("../../static/layout.css"),
    ),
    (
        "/static/components.css",
        CSS,
        include_str!("../../static/components.css"),
    ),
    (
        "/static/charts.css",
        CSS,
        include_str!("../../static/charts.css"),
    ),
    (
        "/static/units.js",
        JS,
        include_str!("../../static/units.js"),
    ),
    (
        "/static/workspace.js",
        JS,
        include_str!("../../static/workspace.js"),
    ),
    (
        "/static/navigation.js",
        JS,
        include_str!("../../static/navigation.js"),
    ),
    (
        "/static/tables.js",
        JS,
        include_str!("../../static/tables.js"),
    ),
    (
        "/static/tasks.js",
        JS,
        include_str!("../../static/tasks.js"),
    ),
    (
        "/static/metrics.js",
        JS,
        include_str!("../../static/metrics.js"),
    ),
    (
        "/static/icon.svg",
        "image/svg+xml",
        include_str!("../../static/icon.svg"),
    ),
    // Version, source and hash: static/vendor/README.md.
    (
        "/static/htmx.min.js",
        JS,
        include_str!("../../static/vendor/htmx.min.js"),
    ),
];

/// The routes of every file.
pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    FILES
        .into_iter()
        .fold(Router::new(), |routes, (path, kind, body)| {
            // The browser keeps the file and asks whether it is still the same.
            let mut hash = DefaultHasher::new();
            body.hash(&mut hash);
            let tag = format!("\"{:016x}\"", hash.finish());
            let answer = move |headers: HeaderMap| {
                let known = headers.get(header::IF_NONE_MATCH);
                let same = known.is_some_and(|known| known.as_bytes() == tag.as_bytes());
                let caching = [
                    (header::CACHE_CONTROL, "no-cache".to_owned()),
                    (header::ETAG, tag),
                ];
                std::future::ready(match same {
                    true => (StatusCode::NOT_MODIFIED, caching).into_response(),
                    false => (caching, [(header::CONTENT_TYPE, kind)], body).into_response(),
                })
            };
            routes.route(path, get(answer))
        })
}
