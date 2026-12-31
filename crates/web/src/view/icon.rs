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
pub(super) const SHARES: Icon = icon(
    "M4 6a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM12 2a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM12 10a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM5.8 7.1l4.4-2.2M5.8 8.9l4.4 2.2",
);
pub(super) const PEOPLE: Icon = icon(
    "M6 2.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM1.5 13.5c0-5.3 9-5.3 9 0M10.5 2.8a2.5 2.5 0 0 1 0 4.4M12 9.8c1.7.6 2.5 1.8 2.5 3.7",
);
pub(super) const CLOCK: Icon = icon("M14.5 8a6.5 6.5 0 1 1-13 0 6.5 6.5 0 0 1 13 0zM8 4v4l2.5 2");
pub(super) const LIST: Icon = icon("M2.5 4h1M2.5 8h1M2.5 12h1M6 4h7.5M6 8h7.5M6 12h7.5");
pub(super) const HOST: Icon = icon("M2 2.5h12V7H2zM2 9h12v4.5H2zM4.5 4.75h1M4.5 11.25h1");
pub(super) const PLUS: Icon = icon("M8 2.5v11M2.5 8h11");
pub(super) const CAMERA: Icon =
    icon("M1.5 5h3l1.3-2h4.4l1.3 2h3v8.5h-13zM10.5 9a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z");
pub(super) const SLIDERS: Icon =
    icon("M1.5 4.5h7M12.5 4.5h2M1.5 11.5h2M7.5 11.5h7M8.5 2.5v4h4v-4zM3.5 9.5v4h4v-4z");
pub(super) const LOCK: Icon = icon("M3 7.5h10v6.5H3zM5 7.5V5a3 3 0 0 1 6 0v2.5");
pub(super) const TRASH: Icon = icon("M2 4h12M6 4V2h4v2M3.5 4l.8 10h7.4l.8-10M6.5 7v4.5M9.5 7v4.5");
pub(super) const REWRITE: Icon =
    icon("M13 6A5.4 5.4 0 0 0 3 6M3 10a5.4 5.4 0 0 0 10 0M13 2.5V6H9.5M3 13.5V10h3.5");
pub(super) const START: Icon = icon("M4.5 2.5l8.5 5.5-8.5 5.5z");
pub(super) const PAUSE: Icon = icon("M5 3v10M11 3v10");
pub(super) const STOP: Icon = icon("M3.5 3.5h9v9h-9z");

/// A disk by its shape, on a 24 pixel grid.
#[derive(Debug, Clone, Copy, Template)]
#[template(
    source = r#"<svg class="disk-icon" viewBox="0 0 24 24" aria-hidden="true"><path d="{{ path }}"/></svg>"#,
    ext = "html"
)]
pub(super) struct DiskIcon {
    path: &'static str,
}

/// Platters and arm.
pub(super) const HDD: DiskIcon = DiskIcon {
    path: "M5 1.5h14v21H5zM17.5 9a5.5 5.5 0 1 1-11 0 5.5 5.5 0 0 1 11 0zM13.3 9a1.3 1.3 0 1 1-2.6 0 1.3 1.3 0 0 1 2.6 0zM16.5 19.5l-3-7M7 19.5h5",
};
/// A flat case with a label and the connector.
pub(super) const SSD: DiskIcon = DiskIcon {
    path: "M5 3h14v18H5zM8 6.5h8v6H8zM8 15.5h5M9 21v-1.5h6V21",
};
/// Chips on a module with its notch; the kernel does not tell M.2, U.2 and cards apart.
pub(super) const NVME: DiskIcon = DiskIcon {
    path: "M2 8h20v2.5h-2v1.5h2v4H2v-2.5a1.5 1.5 0 0 0 0-3zM5.5 10h4v4h-4zM11.5 10h6v4h-6z",
};
/// Medium unknown.
pub(super) const DISK: DiskIcon = DiskIcon {
    path: "M5 1.5h14v21H5zM7.5 19.5h5M16 19.5h.5",
};
