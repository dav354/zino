//! Embedded styles and scripts. The CSP allows no others and nothing inline.

use axum::Router;
use axum::http::header;
use axum::routing::get;

const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";

const FILES: [(&str, &str, &str); 9] = [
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
        "/static/display.js",
        JS,
        include_str!("../../static/display.js"),
    ),
    (
        "/static/workspace.js",
        JS,
        include_str!("../../static/workspace.js"),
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
    // Version, source and hash: static/vendor/README.md.
    (
        "/static/htmx.min.js",
        JS,
        include_str!("../../static/vendor/htmx.min.js"),
    ),
];

/// The routes of every file, shared by `serve` and the demo.
pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    FILES
        .into_iter()
        .fold(Router::new(), |routes, (path, kind, body)| {
            routes.route(
                path,
                get(move || async move { ([(header::CONTENT_TYPE, kind)], body) }),
            )
        })
}
