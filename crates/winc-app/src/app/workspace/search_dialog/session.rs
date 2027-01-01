//! 结果标签在现场中的保存和恢复：「搜索」标签记查询和选项，书签标签记排在最前的文件。用法和
//! 定义的标签不记。

use std::path::PathBuf;

use winc_config::{AuxKind, AuxSearch, AuxSession};

use super::*;

impl App {
    /// 结果标签 `tab` 在现场中的种类；不保存的（用法、定义）为 `None`。
    pub(crate) fn saved_result_kind(&self, tab: ResultTab) -> Option<AuxKind> {
        match tab {
            None => Some(AuxKind::Search),
            Some(PlacesKind::Bookmarks) => Some(AuxKind::Bookmarks),
            Some(_) => None,
        }
    }

    /// 书签标签中哪个文件的书签排在最前。没有书签标签、排在最前的文档已关闭或未命名时为 `None`。
    pub(crate) fn pinned_bookmarks_file(&self) -> Option<PathBuf> {
        let d = &self.search_dialog;
        let listed = match d.pinned {
            Some(PlacesKind::Bookmarks) => d.pinned_bookmarks.as_ref(),
            _ => (d.pins.iter())
                .find(|(kind, _)| *kind == PlacesKind::Bookmarks)
                .and_then(|(_, list)| list.bookmarks.as_ref()),
        };
        let id = listed?.first?;
        self.editor.document(id)?.path.clone()
    }

    /// 「搜索」标签的查询和选项；没有这个标签时为 `None`。
    pub(crate) fn search_session(&self) -> Option<AuxSearch> {
        let d = &self.search_dialog;
        (d.docked && d.locations.is_none()).then(|| AuxSearch {
            query: d.query.text().to_owned(),
            mask: d.mask.text().to_owned(),
            mask_root: d.engine.mask_root.clone(),
            exclude: d.exclude.text().to_owned(),
            include_ignored: d.include_ignored,
            mask_on: d.mask_on,
            in_dir: d.scope == SearchScope::Directory,
            open_only: d.scope == SearchScope::Open
                || d.scope == SearchScope::File
                    && d.file_doc
                        .and_then(|id| self.editor.document(id))
                        .is_none_or(|doc| doc.path.is_none()),
            file: d
                .file_doc
                .filter(|_| d.scope == SearchScope::File)
                .and_then(|id| self.editor.document(id)?.path.clone()),
            dir: d.dir.clone(),
            case_sensitive: d.case_sensitive,
            whole_word: d.whole_word,
            regex: d.regex,
            compact: d.display.compact,
            nowrap: d.display.nowrap,
            grouped: d.display.tree,
            hide_preview: d.display.hide_preview,
            share: d.display.share.map(|x| (x * 1000.).round() as u16),
        })
    }

    /// 换成现场 `session` 中的结果标签（没有记录时全部关掉），各标签回到原来的一侧，都不显示。
    ///
    /// 「搜索」标签第一次显示时才重新搜索。书签标签显示时按工作区的书签列出，记下的文件已打开时
    /// 它的书签排在最前。
    pub(in crate::app) fn restore_result_tabs(&mut self, session: Option<&AuxSession>) {
        self.close_calls();
        self.list_results();
        let first = session
            .and_then(|s| s.bookmarks.as_deref())
            .and_then(|file| {
                let mut docs = self.editor.documents.iter();
                docs.find(|doc| doc.path.as_deref() == Some(file))
            })
            .map(|doc| doc.id);
        let d = &mut self.search_dialog;
        d.locations = None;
        d.display = Default::default();
        d.in_panel = false;
        d.pins.clear();
        d.sides.clear();
        d.docked = false;
        let Some(session) = session else {
            return;
        };
        if let Some(s) = &session.search {
            d.display.compact = s.compact;
            d.display.nowrap = s.nowrap;
            d.display.tree = s.grouped;
            d.display.hide_preview = s.hide_preview;
            d.display.share = s.share.map(|x| f32::from(x) / 1000.);
            d.query.set_text(&s.query);
            d.mask.set_text(&s.mask);
            d.engine.mask_root.clone_from(&s.mask_root);
            d.exclude.set_text(&s.exclude);
            d.include_ignored = s.include_ignored;
            d.mask_on = s.mask_on;
            d.file_doc = s.file.as_ref().and_then(|path| {
                self.editor
                    .documents
                    .iter()
                    .find(|doc| doc.path.as_ref() == Some(path))
                    .map(|doc| doc.id)
            });
            d.scope = if s.file.is_some() {
                SearchScope::File
            } else if s.open_only {
                SearchScope::Open
            } else if s.in_dir {
                SearchScope::Directory
            } else {
                SearchScope::Project
            };
            d.dir = s.dir.clone();
            (d.case_sensitive, d.whole_word, d.regex) = (s.case_sensitive, s.whole_word, s.regex);
            d.engine.clear();
            d.rerun = true;
        }
        for &(kind, right) in &session.tabs {
            let tab = match kind {
                AuxKind::Search if session.search.is_some() => None,
                AuxKind::Bookmarks => {
                    // 没有摘要：显示时按工作区的书签重新列出。
                    let bookmarks = PinnedBookmarks {
                        first,
                        digest: None,
                    };
                    let list = Listed {
                        places: Some(Places::bookmarks()),
                        bookmarks: Some(bookmarks),
                        ..Listed::default()
                    };
                    d.pins.push((PlacesKind::Bookmarks, list));
                    Some(PlacesKind::Bookmarks)
                }
                _ => continue,
            };
            d.docked |= tab.is_none();
            d.sides.push((tab, right));
        }
    }

    /// 恢复时在面板中显示结果标签 `tab`，焦点不动。
    pub(in crate::app) fn show_restored_result(&mut self, tab: ResultTab) {
        match tab {
            None => self.list_results(),
            Some(kind) => self.list_pinned(kind),
        }
        self.search_dialog.in_panel = true;
    }
}
