//! 底部文本搜索专用的显示行。行号和文件列不跟随代码水平滚动。
use super::*;
use crate::app::workspace::search_dialog::display::DisplayRow;
use winc_core::text;

pub(super) fn tools(app: &App, frame: &mut Frame<'_>, dock: &DockParts, clip: Rect) {
    let d = &app.search_dialog;
    let r = &d.display;
    let p = &*app.palette;
    let on = [
        !r.compact,
        !r.nowrap && !r.compact,
        d.grouped(),
        !r.hide_preview,
        false,
    ];
    for (i, &rect) in dock.display.iter().enumerate().filter(|(_, r)| r.w > 0.) {
        let hover = app.pointer.hover == Hover::SearchDock(DialogPart::Display(i));
        draw_toggle(frame, p, rect, clip, hover, on[i]);
        let color = if i == 1 && r.compact {
            p.text_dim
        } else if on[i] {
            p.accent
        } else {
            p.text_muted
        };
        let c = center(rect);
        match i {
            0 => icons::fit_width(frame, c, color, clip),
            1 => icons::code_wrap(frame, c, color, clip),
            2 if d.grouped() => icons::list_view(frame, c, color, clip),
            2 => icons::tree_view(frame, c, color, clip),
            3 => icons::panel(frame, c, true, color, clip),
            _ => icons::fold_all(frame, c, !r.collapsed.is_empty(), color, clip),
        }
    }
}

pub(super) fn draw(
    app: &App,
    frame: &mut Frame<'_>,
    dock: &DockParts,
    clicks: &mut Vec<(Rect, usize)>,
) {
    let d = &app.search_dialog;
    let r = &d.display;
    let Some(places) = &d.places else { return };
    let p = &*app.palette;
    let parts = &dock.list;
    let list = parts.list;
    let scroll = drawn_scroll(d.scroll);
    let label = d.label_width(list.w);
    for i in parts.visible(scroll, r.rows.len()) {
        let row = parts.row(i, scroll);
        let clip = row.intersect(list);
        let data = &r.rows[i];
        let (hits, first) = match data {
            DisplayRow::Header(index, count) => {
                let place = &places.items[*index];
                let open = !r.collapsed.contains(&place.path);
                let hover = app.pointer.hover == Hover::SearchDock(DialogPart::Group(*index));
                frame.rect_clipped(
                    row.inset(5., 1.),
                    4.,
                    if hover { p.hover } else { p.selected_inactive },
                    clip,
                );
                let dir = if open {
                    icons::Direction::Down
                } else {
                    icons::Direction::Right
                };
                icons::chevron(
                    frame,
                    (row.x + 16., center(row).1),
                    7.,
                    dir,
                    p.text_muted,
                    clip,
                );
                let name = ellipsize(frame, &place.relative, app.fonts.ui, (row.w - 100.).max(0.));
                let end = ui_text(frame, app, row.x + 30., row, &name, p.text, clip);
                ui_text_small(
                    frame,
                    app,
                    end + 10.,
                    row,
                    &format!("({count})"),
                    p.text_muted,
                    clip,
                );
                continue;
            }
            DisplayRow::Summary(index) => (*index..*index + 1, true),
            DisplayRow::Line { hits, col, .. } => (hits.clone(), *col == 0),
        };
        let place = &places.items[hits.start];
        let selected = hits.contains(&d.selected);
        if selected
            || matches!(app.pointer.hover,Hover::SearchDock(DialogPart::Row(n)) if hits.contains(&n))
        {
            frame.rect_clipped(
                row.inset(5., 0.),
                3.,
                if selected { p.selected } else { p.hover },
                clip,
            );
        }
        if first {
            let number = (place.line + 1).to_string();
            let w = frame.measure(Font::ui(app.fonts.ui_small), &number);
            ui_text_small(
                frame,
                app,
                row.x + 45. - w,
                row,
                &number,
                p.text_muted,
                clip,
            );
            if label > 0. {
                let name = ellipsize(
                    frame,
                    &place.relative,
                    app.fonts.ui_small,
                    (label - 12.).max(0.),
                );
                ui_text_small(
                    frame,
                    app,
                    row.right() - label,
                    row,
                    &name,
                    p.text_muted,
                    clip,
                );
            }
        }
        let area = Rect::new(row.x + 54., row.y, (row.w - label - 68.).max(0.), row.h);
        if let DisplayRow::Line {
            line, bytes, col, ..
        } = data
        {
            let Some(Some(source)) = r.originals().and_then(|s| s.get(*line)) else {
                continue;
            };
            let scroll = if source.len() > text::MAX_LINE_BYTES {
                0.
            } else {
                r.x
            };
            let mut piece = place.clone();
            piece.preview = source[bytes.clone()].to_owned();
            piece.marks.clear();
            let chars: Vec<_> = piece.preview.chars().collect();
            let widths = crate::view::editor::loose_units(
                &chars,
                text::CellRule::plain(4).with_advance(app.metrics.advance),
            );
            let grid = app.metrics.text_x(area.x - scroll);
            let mut offset = 0;
            let mut units = 0;
            let skip = places.items[hits.clone()]
                .partition_point(|p| p.col.unwrap_or(0) < *col)
                .saturating_sub(1);
            for hit in hits.skip(skip) {
                let start = places.items[hit].col.unwrap_or(0);
                if start >= *col + chars.len() {
                    break;
                }
                let end = start
                    .saturating_add(d.lens[hit])
                    .saturating_sub(*col)
                    .min(chars.len());
                let start = start.saturating_sub(*col);
                if start >= end {
                    continue;
                }
                units += widths[offset..start].iter().sum::<usize>();
                let left = grid.x(units);
                units += widths[start..end].iter().sum::<usize>();
                offset = end;
                let mark = Rect::new(left, row.y, grid.x(units) - left, row.h).intersect(area);
                if mark.w > 0. {
                    clicks.push((mark, hit));
                    if hit == d.selected {
                        frame.rect_clipped(
                            Rect::new(mark.x, row.bottom() - 3., mark.w, 2.),
                            0.,
                            p.accent,
                            clip,
                        );
                    }
                }
                piece.marks.push(start..end);
            }
            draw_code_from(app, frame, &piece, (area, Some(scroll)), 1., &[]);
        } else {
            let mut code = area;
            if !r.compact && r.originals().is_some() {
                let end = ui_text_small(
                    frame,
                    app,
                    area.x,
                    row,
                    t!("workspace-search-snippet"),
                    p.text_dim,
                    clip,
                );
                code.x = end + 6.;
                code.w = (area.right() - code.x).max(0.);
            }
            draw_code_from(app, frame, place, (code, None), 1., &[]);
        }
    }
}
