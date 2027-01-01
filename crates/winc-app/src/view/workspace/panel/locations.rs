//! 侧栏搜索范围。收起时仍可检查正在应用的位置和文件过滤条件。
use super::*;
use PanelButton::*;

pub(super) fn draw(app: &App, frame: &mut Frame<'_>, parts: &PanelParts) {
    let p = &*app.palette;
    let g = &app.panels.global;
    let l = app.search_locations();
    let clip = parts.locations.intersect(app.panel_rect());
    for (r, b) in app.location_buttons(parts) {
        let hover = app.pointer.hover == Hover::Panel(b);
        draw_button(frame, p, r.inset(0., 1.), clip, hover, false);
        let cy = center(r).1;
        let accent = if hover { p.accent } else { p.text_muted };
        let (label, on) = match b {
            AddLocation => {
                icons::add_folder(frame, center(r), accent, clip);
                continue;
            }
            Forget(_) => {
                icons::close(frame, center(r), 7., accent, clip);
                continue;
            }
            Locations => {
                let dir = if g.locations_open {
                    icons::Direction::Down
                } else {
                    icons::Direction::Right
                };
                icons::chevron(frame, (r.x + 12., cy), 7., dir, accent, clip);
                let mut name = l.label();
                if l.shallow && app.has_search_roots() {
                    name.push_str(" · ");
                    name.push_str(t!("workspace-location-shallow"));
                }
                (name, None)
            }
            Project => (t!("workspace-location-project").to_owned(), Some(l.project)),
            Documents => (
                t!("workspace-search-scope-open").to_owned(),
                Some(l.documents),
            ),
            Recursive => (
                t!("workspace-location-recursive").to_owned(),
                Some(!l.shallow),
            ),
            Directory(i) => {
                let (path, on) = &l.folders[i];
                let relative = app
                    .editor
                    .root()
                    .and_then(|root| path.strip_prefix(root).ok());
                let label = match relative {
                    Some(p) if !p.as_os_str().is_empty() => format!("./{}", p.display()),
                    _ => path.display().to_string(),
                };
                (label, Some(*on))
            }
            Filters => (app.location_filter_summary(), None),
            NextLocations => (t!("workspace-location-more").to_owned(), None),
            _ => continue,
        };
        let disabled = b == Project && app.editor.workspace.is_none();
        if let Some(on) = on {
            let rect = Rect::new(r.x + 6., cy - 6.5, 13., 13.);
            let color = if on { p.accent } else { p.separator };
            frame.rect_clipped(rect, 3., color, clip);
            if on {
                icons::check(frame, center(rect), 8., p.sidebar_bg, clip)
            } else {
                frame.rect_clipped(rect.inset(1., 1.), 2., p.sidebar_bg, clip)
            }
        }
        if b == Documents {
            icons::open_files(frame, (r.right() - 13., cy), p.text_muted, clip);
        }
        let color = if disabled {
            p.text_dim
        } else if matches!(b, Filters | NextLocations) {
            p.accent
        } else if on.is_none() {
            p.text_muted
        } else {
            p.text
        };
        let label = ellipsize(frame, &label, app.fonts.ui_small, (r.w - 31.).max(0.));
        ui_text_small(frame, app, r.x + 25., r, &label, color, r.intersect(clip));
    }
}
pub(super) fn tip(app: &App, b: PanelButton) -> Option<(Rect, String)> {
    let (rect, _) = app
        .location_buttons(&app.panel_parts())
        .into_iter()
        .find(|(_, btn)| *btn == b)?;
    let l = app.search_locations();
    let text = match b {
        Locations => {
            let mut names = vec![t!("workspace-location-title").to_string()];
            if l.project {
                names.push(t!("workspace-location-project").into())
            }
            if l.documents {
                names.push(t!("workspace-search-scope-open").into())
            }
            names.extend(
                l.folders
                    .iter()
                    .filter(|(_, on)| *on)
                    .map(|(p, _)| p.display().to_string()),
            );
            names.join(" · ")
        }
        Project => app.editor.root()?.display().to_string(),
        Filters => app.location_filter_summary(),
        AddLocation => t!("workspace-location-add").to_owned(),
        Directory(i) => l.folders.get(i)?.0.display().to_string(),
        Forget(_) => t!("workspace-location-remove").to_owned(),
        _ => return None,
    };
    Some((rect, text))
}
