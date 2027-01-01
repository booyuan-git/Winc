//! 底栏显示行与原始命中分离。折叠、换行和同一行内的多处匹配均不改变跳转、复制或替换的索引。
use super::*;
use std::{
    collections::HashSet,
    ops::Range,
    sync::{Arc, OnceLock},
};
use winc_core::text;

type Source = Arc<OnceLock<Vec<Option<String>>>>;

#[derive(Default)]
pub(crate) struct DisplayRows {
    pub compact: bool,
    pub nowrap: bool,
    pub tree: bool,
    pub hide_preview: bool,
    pub share: Option<f32>,
    pub x: f32,
    pub max_x: f32,
    pub collapsed: HashSet<PathBuf>,
    pub restore: Option<(PathBuf, Option<usize>)>,
    pub source: Option<Source>,
    pub rows: Vec<DisplayRow>,
    pub lines: usize,
    pub key: Option<(usize, bool, bool, bool)>,
    pub reveal_pending: bool,
    pub clicks: Vec<(Rect, usize)>,
}

pub(crate) enum DisplayRow {
    Header(usize, usize),
    Summary(usize),
    Line {
        hits: Range<usize>,
        line: usize,
        bytes: Range<usize>,
        col: usize,
    },
}

impl DisplayRows {
    pub(super) fn invalidate(&mut self, reset: bool) {
        self.source = None;
        self.key = None;
        self.rows.clear();
        self.clicks.clear();
        if reset {
            self.x = 0.;
            self.collapsed.clear();
        }
    }

    pub fn originals(&self) -> Option<&[Option<String>]> {
        Some(self.source.as_ref()?.get()?.as_slice())
    }

    pub fn reveal(&mut self, index: usize, place: &Place) -> usize {
        if self.key.is_some_and(|(_, tree, _, _)| tree) && self.collapsed.remove(&place.path) {
            self.key = None;
            self.reveal_pending = true;
        }
        let at = self.rows.partition_point(|row| match row {
            DisplayRow::Header(start, _) => *start <= index,
            DisplayRow::Summary(i) => *i < index,
            DisplayRow::Line { hits, .. } => hits.end <= index,
        });
        let mut target = at;
        for (i, row) in self.rows.iter().enumerate().skip(at) {
            match row {
                DisplayRow::Line { hits, col, .. }
                    if hits.contains(&index) && *col <= place.col.unwrap_or(0) =>
                {
                    target = i
                }
                _ => break,
            }
        }
        target
    }
}

impl SearchDialog {
    pub(crate) fn display_active(&self) -> bool {
        !self.open && self.pinned.is_none() && self.docked && !self.display.rows.is_empty()
    }
    pub(crate) fn row_count(&self) -> usize {
        if self.display_active() {
            self.display.rows.len()
        } else {
            self.hits.len()
        }
    }
    pub(crate) fn grouped(&self) -> bool {
        self.scope != SearchScope::File && self.display.tree
    }
    pub(crate) fn label_width(&self, width: f32) -> f32 {
        if self.grouped() || self.scope == SearchScope::File {
            0.
        } else {
            (width * 0.28).min(190.)
        }
    }
}

impl App {
    /// 原生滚轮与惯性滚动共用，结果列表和右侧代码各自保留水平位置。
    pub(in crate::app) fn scroll_result_area(
        &mut self,
        (x, y): (f32, f32),
        (dx, dy): (f32, f32),
        shift: bool,
    ) {
        let on_code = self
            .hits
            .search_preview
            .is_some_and(|p| p.area.contains(x, y));
        let on_line = self.search_dialog.display_active()
            && self.search_dialog.display.nowrap
            && !self.search_dialog.display.compact
            && self
                .docked_parts()
                .is_some_and(|d| d.list.list.contains(x, y));
        let (sx, sy) = if shift && (on_line || on_code) {
            (dy, 0.)
        } else {
            (dx, dy)
        };
        if sx.abs() > sy.abs() {
            if on_line {
                let r = &mut self.search_dialog.display;
                r.x = (r.x - sx).clamp(0., r.max_x);
                return self.request_redraw();
            }
            if on_code && self.scroll_search_preview(sx) {
                return;
            }
        }
        self.scroll_search_dialog(-sy);
    }

    pub(crate) fn prepare_result_rows(&mut self, list: Rect) {
        let d = &mut self.search_dialog;
        if !d.open
            && d.pinned.is_none()
            && !d.engine.is_running()
            && d.due.is_none()
            && !d.stale
            && let Some((path, m)) = d.display.restore.take()
            && let Some(p) = &d.places
            && let Some((index, _)) = p
                .items
                .iter()
                .enumerate()
                .filter(|(_, p)| p.path == path)
                .nth(m.unwrap_or(0))
        {
            d.selected = index;
            d.picked = true;
            d.display.reveal_pending = true;
            d.display.key = None;
        }
        if d.open || d.pinned.is_some() || d.hits.is_empty() {
            return;
        }
        let Some(places) = d.places.as_ref() else {
            return;
        };
        let items = &places.items;
        let tree = d.grouped();
        let width = (list.w - d.label_width(list.w) - 68.).max(1.);
        let grid = self.metrics.text_x(0.);
        let fit = grid.units(width).max(text::SUB);
        let r = &mut d.display;
        let full = !r.compact && r.originals().is_some();
        let key = (fit, tree, full, r.nowrap);
        if r.key == Some(key) {
            return;
        }
        let follow = std::mem::take(&mut r.reveal_pending) || (r.key.is_some() && d.picked);
        r.key = Some(key);
        r.rows.clear();
        r.max_x = 0.;
        let source = r.source.clone();
        let originals = source.as_ref().and_then(|s| s.get()).filter(|_| full);
        let mut line = 0;
        let mut start = 0;
        let rule = text::CellRule::plain(4).with_advance(self.metrics.advance);
        for file in items.chunk_by(|a, b| a.path == b.path) {
            let path = &file[0].path;
            if tree {
                r.rows.push(DisplayRow::Header(start, file.len()));
            }
            let folded = tree && r.collapsed.contains(path);
            for group in file.chunk_by(|a, b| a.line == b.line) {
                let hits = start..start + group.len();
                start = hits.end;
                let id = line;
                line += 1;
                if folded {
                    continue;
                }
                // 超长单行不在每帧分配整行的字符和宽度数组，改用分段绘制。
                let Some(s) = originals.and_then(|v| v.get(id)).and_then(Option::as_deref) else {
                    r.rows.extend(hits.map(DisplayRow::Summary));
                    continue;
                };
                let mut push = |bytes, col| {
                    r.rows.push(DisplayRow::Line {
                        hits: hits.clone(),
                        line: id,
                        bytes,
                        col,
                    })
                };
                let unwrapped = r.nowrap && s.len() <= text::MAX_LINE_BYTES;
                let used = segments(s, if unwrapped { usize::MAX } else { fit }, rule, &mut push);
                r.max_x = r.max_x.max(grid.x(used) - width);
            }
        }
        r.lines = line;
        r.x = if r.nowrap && full {
            r.x.min(r.max_x)
        } else {
            0.
        };
        if follow
            && let Some(p) = items.get(d.selected)
            && !(tree && r.collapsed.contains(&p.path))
        {
            let top = r.reveal(d.selected, p) as f32 * PICKER_ROW;
            d.scroll = d.scroll.clamp((top + PICKER_ROW - list.h).min(top), top);
        }
        d.scroll = d
            .scroll
            .min((r.rows.len() as f32 * PICKER_ROW - list.h).max(0.));
    }
}

/// 记录切片的字节边界和原文字符列。使用与编辑器相同的格宽，避免按 UTF-8 字节拆分中文。
fn segments(
    s: &str,
    fit: usize,
    rule: text::CellRule,
    mut push: impl FnMut(Range<usize>, usize),
) -> usize {
    let mut behind = text::Behind::default();
    let (mut start, mut col, mut cells) = (0, 0, 0);
    let mut prev = (None, None);
    for (i, (byte, ch)) in s.char_indices().enumerate() {
        let joined = winc_emoji::joined(prev, ch);
        let w = behind.units(ch, cells, rule);
        let mut w = if joined { w } else { w.max(text::SUB) };
        if !joined && cells > 0 && cells + w > fit {
            push(start..byte, col);
            start = byte;
            col = i;
            cells = 0;
            behind = text::Behind::default();
            w = behind.units(ch, 0, rule).max(text::SUB);
        }
        prev = (prev.1, Some(ch));
        cells += w;
    }
    push(start..s.len(), col);
    cells
}
