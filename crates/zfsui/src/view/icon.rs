//! Outline icons on a 16 pixel grid, drawn inline because the CSP loads no images.

use askama::Template;

#[derive(Debug, Clone, Copy, Template)]
#[template(
    source = r#"<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path d="{{ path }}"/></svg>"#,
    ext = "html"
)]
pub(super) struct Icon {
    path: &'static str,
}

const fn icon(path: &'static str) -> Icon {
    Icon { path }
}

pub(super) const POOL: Icon =
    icon("M2.5 4c0-2.6 11-2.6 11 0s-11 2.6-11 0v8c0 2.6 11 2.6 11 0V4M2.5 8c0 2.6 11 2.6 11 0");
pub(super) const FILESYSTEM: Icon = icon("M1.5 13V3h4.8l1.5 2h6.7v8z");
pub(super) const VOLUME: Icon = icon("M2 5l6-3 6 3v6l-6 3-6-3zM2 5l6 3 6-3M8 8v6");
pub(super) const DASHBOARD: Icon = icon("M2.5 14V8M6.5 14V3M10.5 14V9M14.5 14V5");
pub(super) const PLUS: Icon = icon("M8 2.5v11M2.5 8h11");
pub(super) const CAMERA: Icon =
    icon("M1.5 5h3l1.3-2h4.4l1.3 2h3v8.5h-13zM10.5 9a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z");
pub(super) const SLIDERS: Icon =
    icon("M1.5 4.5h7M12.5 4.5h2M1.5 11.5h2M7.5 11.5h7M8.5 2.5v4h4v-4zM3.5 9.5v4h4v-4z");
pub(super) const LOCK: Icon = icon("M3 7.5h10v6.5H3zM5 7.5V5a3 3 0 0 1 6 0v2.5");
pub(super) const TRASH: Icon = icon("M2 4h12M6 4V2h4v2M3.5 4l.8 10h7.4l.8-10M6.5 7v4.5M9.5 7v4.5");
