//! 侧栏的搜索位置只决定遍历入口，包含与排除始终作为独立的文件过滤条件。
use super::*;

const ROW: f32 = 26.;
const PAGE: usize = 4;

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Locations {
    pub project: bool,
    pub documents: bool,
    pub folders: Vec<(PathBuf, bool)>,
    pub shallow: bool,
}

impl Locations {
    fn dirs(&self) -> impl Iterator<Item = &PathBuf> {
        self.folders.iter().filter(|(_, on)| *on).map(|(p, _)| p)
    }
    pub fn label(&self) -> String {
        let count = self.dirs().count() + usize::from(self.project) + usize::from(self.documents);
        match count {
            0 => t!("workspace-location-empty").into(),
            1 if self.project => t!("workspace-location-project").into(),
            1 if self.documents => t!("workspace-search-scope-open").into(),
            1 => self.dirs().next().unwrap().display().to_string(),
            _ => t!("workspace-location-count", count = count),
        }
    }
}

impl App {
    pub(crate) fn search_locations(&self) -> Locations {
        let g = &self.panels.global;
        g.locations.clone().unwrap_or_else(|| {
            let project = self.editor.workspace.is_some() && !g.open_only;
            Locations {
                project,
                documents: !project,
                ..Default::default()
            }
        })
    }

    pub(crate) fn has_search_roots(&self) -> bool {
        self.panels
            .global
            .locations
            .as_ref()
            .map_or(self.editor.workspace.is_some(), |l| {
                l.project || l.dirs().next().is_some()
            })
    }

    pub(in crate::app) fn add_search_location(&mut self, path: PathBuf, only: bool) {
        let mut l = self.search_locations();
        if only {
            l.project = false;
            l.documents = false;
            for (_, on) in &mut l.folders {
                *on = false
            }
        }
        l.folders.retain(|(p, _)| p != &path);
        l.folders.insert(0, (path, true));
        self.panels.global.location_page = 0;
        self.panels.global.locations_open = true;
        self.apply_locations(l);
    }

    fn apply_locations(&mut self, l: Locations) {
        let g = &mut self.panels.global;
        g.locations = Some(l);
        g.open_only = false;
        g.engine.mask_root = None;
        self.global_changed(true);
    }
    pub(super) fn toggle_location(&mut self, button: PanelButton) {
        let mut l = self.search_locations();
        match button {
            PanelButton::Project if self.editor.workspace.is_some() => l.project = !l.project,
            PanelButton::Documents => l.documents = !l.documents,
            PanelButton::Recursive => l.shallow = !l.shallow,
            PanelButton::Directory(i) if i < l.folders.len() => l.folders[i].1 = !l.folders[i].1,
            PanelButton::Forget(i) if i < l.folders.len() => {
                l.folders.remove(i);
            }
            _ => return,
        }
        self.apply_locations(l);
    }

    pub(in crate::app::workspace) fn run_locations(
        &mut self,
        l: &Locations,
        query: &Query,
        dialog: bool,
    ) {
        let mut dirs = Vec::new();
        if l.project
            && let Some(root) = self.editor.root()
        {
            dirs.push(root.to_owned());
            dirs.extend(self.extra_folders());
        }
        for path in l.dirs() {
            if !dirs.contains(path) {
                dirs.push(path.clone());
            }
        }
        let (files, untitled) = if l.documents {
            Self::open_search_documents(self.searchable_documents())
        } else {
            Default::default()
        };
        let dirty = if dirs.is_empty() {
            Vec::new()
        } else {
            self.dirty_ropes()
        };
        let root = self.editor.root();
        let wake = self.search_wake();
        let engine = if dialog {
            &mut self.search_dialog.engine
        } else {
            &mut self.panels.global.engine
        };
        if dirs.is_empty() {
            engine.set_extra_folders(Vec::new());
            if l.documents {
                engine.start_in_open(root, query, files, untitled, wake)
            } else {
                engine.clear()
            }
        } else {
            let paths = files.into_iter().map(|(path, _)| path).collect();
            engine.start_locations(&dirs, query, dirty, (paths, untitled), !l.shallow, wake);
        }
    }
    pub(crate) fn location_filter_summary(&self) -> String {
        let g = &self.panels.global;
        let mut labels = Vec::new();
        if g.mask_applied() {
            labels.push(format!(
                "{} {}",
                t!("workspace-search-include"),
                g.include.text()
            ))
        }
        if !g.exclude.text().is_empty() {
            labels.push(format!(
                "{} {}",
                t!("workspace-search-exclude"),
                g.exclude.text()
            ))
        }
        labels.join("  ·  ")
    }
    pub(super) fn location_height(&self) -> f32 {
        let g = &self.panels.global;
        let filtered = !g.details_open && (g.mask_applied() || !g.exclude.text().is_empty());
        let n = g.locations.as_ref().map_or(0, |l| l.folders.len());
        let extra = if g.locations_open {
            3 + n.min(PAGE) + usize::from(n > PAGE)
        } else {
            0
        };
        ROW * (1 + extra + usize::from(filtered)) as f32
    }
    pub(crate) fn location_buttons(&self, parts: &PanelParts) -> Vec<(Rect, PanelButton)> {
        let mut out = Vec::new();
        let g = &self.panels.global;
        let area = parts.locations;
        let mut y = area.y;
        let mut row = || {
            let r = Rect::new(area.x, y, area.w, ROW);
            y += ROW;
            r
        };
        let split = |r: Rect| {
            (
                Rect::new(r.x, r.y, (r.w - ROW).max(0.), ROW),
                Rect::new(r.right() - ROW, r.y, ROW, ROW),
            )
        };
        let (title, add) = split(row());
        out.push((title, PanelButton::Locations));
        out.push((add, PanelButton::AddLocation));
        if g.locations_open {
            out.push((row(), PanelButton::Project));
            out.push((row(), PanelButton::Documents));
            let n = g.locations.as_ref().map_or(0, |l| l.folders.len());
            let start = g.location_page % n.div_ceil(PAGE).max(1) * PAGE;
            for i in start..(start + PAGE).min(n) {
                let (path, remove) = split(row());
                out.push((path, PanelButton::Directory(i)));
                out.push((remove, PanelButton::Forget(i)));
            }
            if n > PAGE {
                out.push((row(), PanelButton::NextLocations))
            }
            out.push((row(), PanelButton::Recursive));
        }
        if !g.details_open && (g.mask_applied() || !g.exclude.text().is_empty()) {
            out.push((row(), PanelButton::Filters));
        }
        out
    }
}
