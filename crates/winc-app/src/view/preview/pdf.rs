//! PDF preview rendering: single/two-page layout, fit-width/fit-page scaling, dark-mode recoloring,
//! and a collapsible left navigation strip with Pages / Chapters tabs.
//!
//! Page rects are laid out by `PdfPreview::lay_out`. Only pages in the viewport (and a half-screen
//! buffer above/below in continuous mode) are requested, ordered by distance from the viewport center
//! (see `App::request_pdf_pages`). Unrendered pages show a scaled thumbnail or blank paper background;
//! failed pages display the error reason centered. On zoom or file changes, stale bitmaps stay scaled
//! until replacements finish rendering. On the left is the thumbnail / outline navigation strip;
//! an auto-hiding toolbar sits in the bottom-right corner.

use cpui_render::{Font, Frame, Rect};

use crate::app::preview::pdf::{GAP, PdfTool, TWO_PAGE_MIN_WIDTH, ZOOM_RANGE, spread_of};
use crate::app::{App, Hover};
use winc_theme::{Palette, RADIUS_POPUP};

/// 页面与缩略图的占位底色：启用页面深色重着色时贴合编辑器底色，保持原色或浅色主题时保持纸张纯白。
fn page_bg(p: &Palette, dark_pages: bool) -> cpui_render::Color {
    if dark_pages {
        p.editor_bg
    } else {
        cpui_render::Color::hex(0xffffff)
    }
}

/// Height of the Pages / Chapters tab header at the top of the left strip (logical pixels).
const STRIP_HEADER: f32 = 30.0;
/// Row height for each outline entry in the chapters list (logical pixels).
const OUTLINE_ROW: f32 = 24.0;
/// 缩略图的宽度（逻辑像素）：A4 页在该宽度下高约 136，一屏可显示五六页。
const THUMB_WIDTH: f32 = 96.0;
/// 缩略图下方页码一行的高度（逻辑像素）。
const THUMB_LABEL: f32 = 20.0;
/// 相邻两项之间、以及首尾与栏边缘之间的间距（逻辑像素）。
const THUMB_GAP: f32 = 12.0;
/// Minimum preview area width required to show the left navigation strip (logical pixels).
const STRIP_MIN_AREA: f32 = 560.0;

/// 在 `area`（窗口坐标）里画当前标签的 PDF。
pub(in crate::view) fn draw(app: &mut App, frame: &mut Frame<'_>, area: Rect) {
    let p = &*app.palette;
    frame.surface(area, p.editor_bg);
    app.preview.pdf.area = area;
    // 终端最大化后编辑区零宽：不按零宽重排页面，也不据此改变阅读位置。
    if area.w <= 0.0 || area.h <= 0.0 {
        return;
    }
    let Some(Ok(pages)) = app.preview.pdf.pages.clone() else {
        return;
    };
    let is_pptx = app
        .editor
        .active()
        .is_some_and(|d| d.unsupported == Some(winc_editor::Unsupported::Pptx));
    let dark_pages = p.dark && !app.state.pdf_original_colors && !is_pptx;
    let fit_page = app.state.pdf_fit_page;
    let two_page = app.state.pdf_two_page && !is_pptx;
    let outline_tab = app.state.pdf_outline_tab;
    let paged = app.state.pdf_paged;
    let has_outline = app
        .preview
        .pdf
        .outline
        .as_deref()
        .is_some_and(|items| !items.is_empty());
    let (border, bg) = (p.border, page_bg(p, dark_pages));
    app.preview
        .pdf
        .sync_dark_theme(dark_pages.then_some((p.editor_bg, p.text)));
    app.preview
        .pdf
        .sync_view_mode(fit_page, two_page, outline_tab, paged);
    let scale = frame.scale();
    // 位图按物理像素对齐：位置和大小都取整到物理像素，绘制时不经插值，线条和文字保持清晰。
    let snap = |v: f32| (v * scale).round() / scale;

    // Hide the strip for single-page documents without an outline or when the preview is too narrow.
    // Both tabs share one resizable width so switching does not jump; slide animations update `shown`.
    let target_width = app.pdf_strip_width(area.w);
    let strip_fits = (pages.len() > 1 || has_outline) && area.w >= STRIP_MIN_AREA;
    let open = strip_fits && !app.state.pdf_thumbnails_hidden;
    let shown = match app.preview.pdf.strip_motion.filter(|_| strip_fits) {
        Some((true, clock)) => clock.between(0.0, target_width),
        Some((false, clock)) => clock.between(target_width, 0.0),
        None if open => target_width,
        None => 0.0,
    };
    let shown = snap(shown);
    let body = Rect::new(area.x + shown, area.y, area.w - shown, area.h);
    let fixed = if open { target_width } else { 0.0 };
    let (rects, ratio) = app.preview.pdf.lay_out(&pages, area.w - fixed);
    let spread_active = two_page && (area.w - fixed) >= TWO_PAGE_MIN_WIDTH;
    let (scroll, scroll_x, height) = (
        app.preview.pdf.scroll,
        app.preview.pdf.scroll_x,
        app.preview.pdf.height,
    );
    // 放大后每页的位图更大，只请求视口内的页；否则视口上下各半屏范围内的页也提前请求。
    let reach = if paged || app.preview.pdf.zoom > 1.0 {
        0.0
    } else {
        body.h / 2.0
    };

    // Paged mode renders only the active row (single page or spread), vertically centered so no neighbor peeks.
    let active_row = spread_of(&pages, app.preview.pdf.current, spread_active);
    let row_h = match active_row.1 {
        Some(b) => rects[active_row.0].h.max(rects[b].h),
        None => rects[active_row.0].h,
    };
    let paged_top = body.y + ((body.h - row_h) / 2.0).max(GAP);

    // 要渲染的页和它离视口中线的距离（逻辑像素，页面跨过中线时为 0）：停下滚动时先渲染看得见的
    // 页，视口外预取的页随后。
    let middle = body.y + body.h / 2.0;
    let mut wanted = Vec::new();
    let mut current = if paged { active_row.0 } else { 0 };
    let mut current_seen = false;
    for (i, rect) in rects.iter().enumerate() {
        let top = if paged {
            if i != active_row.0 && active_row.1 != Some(i) {
                continue;
            }
            paged_top
        } else {
            body.y + rect.y - scroll
        };
        if !paged && (top + rect.h < body.y - reach || top > body.bottom() + reach) {
            continue;
        }
        let px = |v: f32| (v * scale).round().max(1.0) as u32;
        // 请求的是最终倍数下的大小；缩放过渡期间本帧显示的大小与它不同。
        let (w, h) = (px(rect.w * ratio), px(rect.h * ratio));
        let distance = (top - middle).max(middle - (top + rect.h)).max(0.0);
        wanted.push((distance, (i, w, h)));
        if !paged
            && top <= middle
            && (!current_seen || top > body.y + rects[current].y - scroll + 0.5)
        {
            current = i;
            current_seen = true;
        }
        if !paged && (top + rect.h < body.y || top > body.bottom()) {
            continue;
        }
        let (dw, dh) = (px(rect.w), px(rect.h));
        let page = Rect::new(
            snap(body.x + rect.x - scroll_x),
            snap(top),
            dw as f32 / scale,
            dh as f32 / scale,
        );
        // 页面四周一圈细边框与背景区分，裁剪到正文区域内：滚出顶部的页不画到标签栏上。
        frame.rect_clipped(page.inset(-1.0, -1.0), 0.0, border, body);
        frame.rect_clipped(page, 0.0, bg, body);
        let pdf = &app.preview.pdf;
        match (pdf.rendered.get(&i)).or_else(|| pdf.previous.get(&(i, false))) {
            Some(pixels) if (pixels.width, pixels.height) == (dw, dh) => {
                frame.pixels((page.x, page.y), dw, dh, &pixels.rgba, body);
            }
            Some(pixels) => {
                frame.pixels_scaled(page, pixels.width, pixels.height, &pixels.rgba, body);
            }
            None => {
                if let Some(reason) = app.preview.pdf.failed.get(&(i, w)) {
                    draw_failure(app, frame, page.intersect(body), reason, dark_pages);
                } else if let Some(thumb) = app.preview.pdf.thumbs.get(&i) {
                    // 缩略图栏已有这一页：渲染完成前先放大显示，不显示空白底。
                    frame.pixels_scaled(page, thumb.width, thumb.height, &thumb.rgba, body);
                }
            }
        }
    }
    wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let wanted: Vec<(usize, u32, u32)> = wanted.into_iter().map(|(_, page)| page).collect();
    let thumbs = if shown > 0.0 {
        let strip = Rect::new(body.x - target_width, area.y, target_width, area.h);
        let visible = Rect::new(area.x, area.y, shown, area.h);
        draw_strip(
            app,
            frame,
            (strip, visible),
            &pages,
            &rects,
            current,
            dark_pages,
            outline_tab,
            spread_active,
        )
    } else {
        Vec::new()
    };
    app.request_pdf_pages(&wanted, &thumbs);
    app.preview.pdf.page = Some((current, pages.len()));
    draw_toolbar(
        app,
        frame,
        body,
        (app.palette.dark && !is_pptx).then_some(dark_pages),
    );
    if !paged {
        let owner = app.editor.active().map_or(0, |doc| doc.id.0);
        let bar = crate::view::ScrollArea::Pdf;
        crate::view::draw_scrollbar(app, frame, bar, owner, area, scroll, height);
    }
}

/// Draws the left navigation strip with Pages / Chapters tabs and either thumbnails or the outline.
/// Returns the thumbnails requested for this frame as `(page_index, pixel_width, pixel_height)`.
#[allow(clippy::too_many_arguments)]
fn draw_strip(
    app: &mut App,
    frame: &mut Frame<'_>,
    (strip, visible): (Rect, Rect),
    pages: &[winc_preview::pdf::PageSize],
    rects: &[Rect],
    current: usize,
    dark_pages: bool,
    outline_tab: bool,
    spread_active: bool,
) -> Vec<(usize, u32, u32)> {
    let (sidebar_bg, border, hover_bg, accent, text_color, text_muted, thumb_bg) = {
        let p = &*app.palette;
        (
            p.sidebar_bg,
            p.border,
            p.hover,
            p.accent,
            p.text,
            p.text_muted,
            page_bg(p, dark_pages),
        )
    };
    frame.surface_clipped(strip, 0.0, sidebar_bg, visible);
    let dragging = app.dragging_pdf_strip();
    let edge_hover = dragging || app.pointer.hover == Hover::PdfStripDivider;
    let edge_w = if edge_hover { 2.0 } else { 1.0 };
    let edge_color = if edge_hover {
        accent.alpha(if dragging { 0.8 } else { 0.45 })
    } else {
        border
    };
    let edge = Rect::new(strip.right() - edge_w, strip.y, edge_w, strip.h);
    frame.rect_clipped(edge, 0.0, edge_color, visible);

    // Top Pages / Chapters tab header (toggled from the top-bar outline button).
    let header = Rect::new(strip.x, strip.y, strip.w - 1.0, STRIP_HEADER);
    let header_line = Rect::new(header.x, header.bottom() - 1.0, header.w, 1.0);
    frame.rect_clipped(header_line, 0.0, border, visible);
    let tab_w = header.w / 2.0;
    let size = app.fonts.ui_small;
    for (idx, (chapters, label)) in [
        (false, winc_i18n::t!("preview-pdf-pages")),
        (true, winc_i18n::t!("preview-pdf-chapters")),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Rect::new(
            header.x + idx as f32 * tab_w,
            header.y,
            tab_w,
            header.h - 1.0,
        );
        let active = outline_tab == chapters;
        let hovered = app.pointer.hover == Hover::PdfStripTab(chapters);
        if hovered && !active {
            frame.rect_clipped(r.inset(3.0, 3.0), 4.0, hover_bg, visible);
        }
        let tw = frame.measure(Font::ui(size), label);
        let baseline = crate::view::ui_baseline(app, r, size);
        let at = (r.x + (r.w - tw) / 2.0).round();
        let fg = if active { text_color } else { text_muted };
        frame.text(Font::ui(size), (at, baseline), label, fg, visible);
        if active {
            let line_w = (tw + 8.0).min(r.w - 12.0).max(16.0);
            let indicator = Rect::new(
                (r.x + (r.w - line_w) / 2.0).round(),
                header.bottom() - 2.0,
                line_w,
                2.0,
            );
            frame.rect_clipped(indicator, 1.0, accent, visible);
        }
        if visible.w >= strip.w {
            app.hits
                .pdf_strip_tabs
                .push((r.intersect(visible), chapters));
        }
    }

    let list_area = Rect::new(
        strip.x,
        header.bottom(),
        strip.w - 1.0,
        (strip.h - STRIP_HEADER).max(0.0),
    );
    app.preview.pdf.strip = visible;

    if outline_tab {
        draw_outline_list(app, frame, (list_area, visible));
        return Vec::new();
    }

    // Thumbnails tab: in two-page mode, highlight both pages of the active spread.
    let active_pair = spread_of(pages, current, spread_active);
    let is_active = |i: usize| i == active_pair.0 || active_pair.1 == Some(i);

    let mut y = THUMB_GAP;
    let items: Vec<(f32, f32)> = (pages.iter())
        .map(|page| {
            let h = (f64::from(THUMB_WIDTH) * page.height / page.width.max(1.0)) as f32;
            let item = (y, h);
            y += h + THUMB_LABEL + THUMB_GAP;
            item
        })
        .collect();
    let pdf = &mut app.preview.pdf;
    pdf.strip_height = y;
    if pdf.current != current
        && let Some(&(top, h)) = items.get(current)
    {
        pdf.current = current;
        let below = top + h + THUMB_LABEL + THUMB_GAP - list_area.h;
        pdf.strip_scroll = pdf.strip_scroll.max(below).min(top - THUMB_GAP);
    }
    pdf.strip_scroll = pdf.strip_scroll.clamp(0.0, (y - list_area.h).max(0.0));
    let scroll = pdf.strip_scroll;

    let scale = frame.scale();
    let snap = |v: f32| (v * scale).round() / scale;
    let x = list_area.x + (list_area.w - THUMB_WIDTH) / 2.0;
    let clip = visible.intersect(list_area);
    let mut wanted = Vec::new();
    for (i, &(top, h)) in items.iter().enumerate() {
        let top = list_area.y + top - scroll;
        // 栏外上下各一项的缩略图也提前请求；更远的不保留，缩略图渲染得快。
        let item = h + THUMB_LABEL + THUMB_GAP;
        if top + item < list_area.y - item || top > list_area.bottom() + item {
            continue;
        }
        let (w, h) = (
            (THUMB_WIDTH * scale).round().max(1.0) as u32,
            (h * scale).round().max(1.0) as u32,
        );
        wanted.push((i, w, h));
        let thumb = Rect::new(snap(x), snap(top), w as f32 / scale, h as f32 / scale);
        if thumb.bottom() + THUMB_LABEL < list_area.y || thumb.y > list_area.bottom() {
            continue;
        }
        let (line, color, label) = match is_active(i) {
            true => (2.0, accent, text_color),
            false => (1.0, border, text_muted),
        };
        frame.rect_clipped(thumb.inset(-line, -line), 0.0, color, clip);
        frame.rect_clipped(thumb, 0.0, thumb_bg, clip);
        let ready =
            |px: &&std::sync::Arc<winc_preview::image::Pixels>| px.width == w && px.height == h;
        let pdf = &app.preview.pdf;
        let pixels = (pdf.thumbs.get(&i).filter(ready))
            .or_else(|| pdf.previous.get(&(i, true)).filter(ready));
        if let Some(pixels) = pixels {
            frame.pixels((thumb.x, thumb.y), w, h, &pixels.rgba, clip);
        }
        let text = (i + 1).to_string();
        let tw = frame.measure(Font::ui(size), &text);
        let row = Rect::new(list_area.x, thumb.bottom(), list_area.w, THUMB_LABEL);
        let baseline = crate::view::ui_baseline(app, row, size);
        let at = (list_area.x + (list_area.w - tw) / 2.0).round();
        frame.text(Font::ui(size), (at, baseline), &text, label, clip);
        let hit = Rect::new(thumb.x, thumb.y, thumb.w, thumb.h + THUMB_LABEL).intersect(clip);
        let to = rects.get(i).map_or(0.0, |rect| (rect.y - GAP).max(0.0));
        app.hits.pdf_thumbs.push((hit, i, to));
    }
    // 滑入、滑出期间不画滚动条。
    if visible.w >= strip.w {
        let owner = app.editor.active().map_or(0, |doc| doc.id.0);
        let bar = crate::view::ScrollArea::PdfStrip;
        crate::view::draw_scrollbar(app, frame, bar, owner, list_area, scroll, y);
    }
    wanted
}

/// Draws the PDF outline list in the left strip, highlighting the active chapter and supporting click navigation.
fn draw_outline_list(app: &mut App, frame: &mut Frame<'_>, (area, visible): (Rect, Rect)) {
    let clip = visible.intersect(area);
    if clip.w <= 0.0 || clip.h <= 0.0 {
        return;
    }
    let outline = app.preview.pdf.outline.clone();
    let size = app.fonts.ui_small;
    let (hover_bg, accent, text_color, text_muted) = {
        let p = &*app.palette;
        (p.hover, p.accent, p.text, p.text_muted)
    };
    let Some(items) = outline else {
        app.preview.pdf.outline_height = 0.0;
        let msg = winc_i18n::t!("preview-pdf-reading-chapters");
        draw_empty_notice(app, frame, area, msg, size, text_muted, clip);
        return;
    };
    if items.is_empty() {
        app.preview.pdf.outline_height = 0.0;
        let msg = winc_i18n::t!("preview-pdf-no-chapters");
        draw_empty_notice(app, frame, area, msg, size, text_muted, clip);
        return;
    }
    let marks = items
        .iter()
        .map(|item| (item.page.unwrap_or(usize::MAX), item.top.unwrap_or(0.0)));
    let current = app.pdf_reached(marks);
    let total_h = items.len() as f32 * OUTLINE_ROW + 12.0;
    let pdf = &mut app.preview.pdf;
    pdf.outline_height = total_h;
    pdf.outline_scroll = pdf.outline_scroll.clamp(0.0, (total_h - area.h).max(0.0));
    let scroll = pdf.outline_scroll;

    for (i, item) in items.iter().enumerate() {
        let y = area.y + 6.0 + i as f32 * OUTLINE_ROW - scroll;
        if y + OUTLINE_ROW < area.y || y > area.bottom() {
            continue;
        }
        let row = Rect::new(area.x, y, area.w, OUTLINE_ROW);
        let active = current == Some(i);
        let hovered = app.pointer.hover == Hover::PdfOutlineItem(i);
        if active {
            frame.rect_clipped(
                row.inset(6.0, 1.0),
                4.0,
                accent.alpha(accent.a * if hovered { 0.22 } else { 0.14 }),
                clip,
            );
        } else if hovered {
            frame.rect_clipped(row.inset(6.0, 1.0), 4.0, hover_bg, clip);
        }
        let indent = 12.0 + item.level.min(6) as f32 * 12.0;
        let page_label = item.page.map(|p| (p + 1).to_string());
        let page_w = page_label
            .as_deref()
            .map_or(0.0, |s| frame.measure(Font::ui(size), s) + 10.0);
        let room = (row.w - indent - 12.0 - page_w).max(0.0);
        let title = crate::view::ellipsize(frame, &item.title, size, room);
        let baseline = crate::view::ui_baseline(app, row, size);
        let title_color = if active { accent } else { text_color };
        frame.text(
            Font::ui(size),
            ((row.x + indent).round(), baseline),
            &title,
            title_color,
            clip,
        );
        if let Some(label) = page_label {
            let tw = frame.measure(Font::ui(size), &label);
            let px = (row.right() - 12.0 - tw).round();
            frame.text(Font::ui(size), (px, baseline), &label, text_muted, clip);
        }
        if let Some(page) = item.page {
            let top = item.top.unwrap_or(0.0);
            app.hits
                .pdf_outline_items
                .push((row.intersect(clip), i, page, top));
        }
    }
    if visible.w >= area.w {
        let owner = app.editor.active().map_or(0, |doc| doc.id.0);
        let bar = crate::view::ScrollArea::PdfStrip;
        crate::view::draw_scrollbar(app, frame, bar, owner, area, scroll, total_h);
    }
}

/// Draws centered placeholder text for empty states in the left navigation strip.
fn draw_empty_notice(
    app: &App,
    frame: &mut Frame<'_>,
    area: Rect,
    text: &str,
    size: f32,
    color: cpui_render::Color,
    clip: Rect,
) {
    let text = crate::view::ellipsize(frame, text, size, (area.w - 24.0).max(0.0));
    let tw = frame.measure(Font::ui(size), &text);
    let row = Rect::new(area.x, area.y + (area.h - 24.0) / 2.0, area.w, 24.0);
    let baseline = crate::view::ui_baseline(app, row, size);
    frame.text(
        Font::ui(size),
        ((area.x + (area.w - tw) / 2.0).round(), baseline),
        &text,
        color,
        clip,
    );
}

/// 页面背景固定为白色，失败原因用固定的中灰色，在浅色和深色主题下都清晰可读。
const FAILURE_TEXT: u32 = 0x6e6e73;

/// 在渲染失败的页面 `page`（窗口坐标，已裁剪到预览区域）中央画失败的原因，过长时截短。
fn draw_failure(app: &App, frame: &mut Frame<'_>, page: Rect, reason: &str, dark_pages: bool) {
    if page.w <= 0.0 || page.h <= 0.0 {
        return;
    }
    let size = app.fonts.ui_small;
    let room = (page.w - 32.0).max(0.0);
    let text = crate::view::ellipsize(frame, reason, size, room);
    let tw = frame.measure(Font::ui(size), &text);
    let row = Rect::new(page.x, page.y + page.h / 2.0 - 12.0, page.w, 24.0);
    let baseline = crate::view::ui_baseline(app, row, size);
    let color = if dark_pages {
        app.palette.text_muted
    } else {
        cpui_render::Color::hex(FAILURE_TEXT)
    };
    frame.text(
        Font::ui(size),
        ((page.x + (page.w - tw) / 2.0).round(), baseline),
        &text,
        color,
        page,
    );
}

/// 工具栏按钮的边长（逻辑像素），与 Markdown 预览中查看图表的工具栏相同。
const BUTTON: f32 = 28.0;
/// 工具栏中显示倍数的按钮的宽度（逻辑像素）：界面小字号下可容纳「200%」。
const PERCENT: f32 = 48.0;
/// 工具栏与正文区域右边、下边的距离（逻辑像素）。
const INSET: f32 = 16.0;
/// 工具栏按钮与工具栏边缘、按钮与分隔线之间的间距（逻辑像素）。
const TOOL_PAD: f32 = 4.0;

/// Draws the floating bottom-right toolbar in `body`: zoom out, zoom percentage (resets zoom),
/// zoom in, and the dark-mode color toggle. Outline, fit, two-page, and continuous/paged buttons
/// live at the trailing end of the tab bar.
fn draw_toolbar(app: &mut App, frame: &mut Frame<'_>, body: Rect, colors: Option<bool>) {
    let gap = TOOL_PAD * 2.0 + 1.0;
    let color_toggle = if colors.is_some() { gap + BUTTON } else { 0.0 };
    let inner = BUTTON * 2.0 + PERCENT + color_toggle;
    let (w, h) = (inner + TOOL_PAD * 2.0, BUTTON + TOOL_PAD * 2.0);
    // 位置取整：图标和文字各自对齐到整像素，外框不在整像素上时两者会上下错开。
    let (x, y) = (body.right() - INSET - w, body.bottom() - INSET - h);
    let bar = Rect::new(x.round(), y.round(), w, h);
    app.preview.pdf.tools.rect = bar;
    let opacity = app.preview.pdf.tools.opacity();
    if opacity > 0.0 {
        let shown = app.preview.pdf.tools.shown;
        frame.with_opacity(opacity, |frame| {
            paint_toolbar(app, frame, (body, bar), colors, shown);
        });
    }
}

/// 画工具栏 `bar` 的内容（见 [`draw_toolbar`]）；`shown` 为假时不记入按钮的位置。
fn paint_toolbar(
    app: &mut App,
    frame: &mut Frame<'_>,
    (body, bar): (Rect, Rect),
    colors: Option<bool>,
    shown: bool,
) {
    let p = &*app.palette;
    let size = app.fonts.ui_small;
    let gap = TOOL_PAD * 2.0 + 1.0;
    crate::view::draw_floating_bar(frame, p, bar, body);

    let mut x = bar.x + TOOL_PAD;
    let separator = |frame: &mut Frame<'_>, x: f32| {
        let line = Rect::new(
            x + TOOL_PAD,
            bar.y + TOOL_PAD * 2.0,
            1.0,
            bar.h - TOOL_PAD * 4.0,
        );
        frame.rect_clipped(line, 0.0, p.separator, body);
    };
    let zoom = app.preview.pdf.zoom;
    let tools = [
        (PdfTool::ZoomOut, BUTTON, true),
        (PdfTool::ZoomReset, PERCENT, true),
        (PdfTool::ZoomIn, BUTTON, true),
        (PdfTool::Colors, BUTTON, colors.is_some()),
    ];
    for (tool, w, present) in tools {
        if !present {
            continue;
        }
        if tool == PdfTool::Colors {
            separator(frame, x);
            x += gap;
        }
        let r = Rect::new(x, bar.y + TOOL_PAD, w, BUTTON);
        let hovered = app.pointer.hover == Hover::PdfTool(tool);
        let active = tool == PdfTool::Colors && colors == Some(true);
        if active {
            frame.rect_clipped(
                r,
                RADIUS_POPUP - TOOL_PAD,
                p.accent
                    .alpha(p.accent.a * if hovered { 0.22 } else { 0.14 }),
                body,
            );
        } else if hovered {
            frame.rect_clipped(r, RADIUS_POPUP - TOOL_PAD, p.hover, body);
        }
        let center = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        // 已到最小、最大倍数的按钮变淡。
        let faded = |end: f32| {
            if zoom == end {
                p.text_muted.alpha(0.4)
            } else {
                p.text_muted
            }
        };
        match tool {
            PdfTool::ZoomOut => crate::icons::minus(frame, center, 10.0, faded(ZOOM_RANGE.0), body),
            PdfTool::ZoomIn => crate::icons::plus(frame, center, 10.0, faded(ZOOM_RANGE.1), body),
            PdfTool::ZoomReset => {
                let text = format!("{:.0}%", zoom * 100.0);
                let tw = frame.measure(Font::ui(size), &text);
                let baseline = crate::view::ui_baseline(app, r, size);
                let at = (center.0 - tw / 2.0).round();
                frame.text(Font::ui(size), (at, baseline), &text, p.text, body);
            }
            PdfTool::Colors => {
                let color = match (active, hovered) {
                    (true, _) => p.accent,
                    (false, true) => p.text,
                    (false, false) => p.text_muted,
                };
                crate::icons::appearance(frame, center, color, body);
            }
            _ => {}
        }
        if shown {
            app.hits.pdf_tools.push((r, tool));
        }
        x += w;
    }
}
