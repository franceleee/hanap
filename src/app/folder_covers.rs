//! [Claude] 1.0.16: folder covers in the views. crate::folder_cover finds the picture on a
//! worker; this file asks for the folders being drawn, keeps the answers and paints them.

use super::*;
use crate::folder_cover::{cover_key, CoverFinder, CoverJob};

const CHOSEN_KEYS: &str = "hanap_chosen_cover_keys";
/// Folders being looked up at once; the rest wait for the next frame.
const MAX_PENDING: usize = 32;

pub(super) struct Covers {
    finder: CoverFinder,
    /// Folder key to (picture, generation it was found in).
    known: HashMap<String, (Option<String>, u64)>,
    pending: HashSet<String>,
    /// Raised by F5, scans and file changes: covers are looked up again, the old one stays
    /// on screen until the new answer arrives (no flicker).
    gen: u64,
    /// The chosen-cover list for right-click menus needs publishing.
    publish: bool,
}

impl Covers {
    pub fn new(ctx: Context) -> Self {
        Self {
            finder: CoverFinder::new(ctx),
            known: HashMap::new(),
            pending: HashSet::new(),
            gen: 0,
            publish: true,
        }
    }

    pub fn invalidate(&mut self) {
        self.gen += 1;
        if self.known.len() > 4000 {
            self.known.clear();
        }
    }

    pub fn is_busy(&self) -> bool {
        !self.pending.is_empty()
    }
}

/// True when this folder shows a cover picked by hand (for right-click menus, which only see the ctx).
pub(super) fn has_chosen_cover(ctx: &Context, folder: &str) -> bool {
    let key = cover_key(folder);
    ctx.data(|d| d.get_temp::<Arc<Vec<String>>>(egui::Id::new(CHOSEN_KEYS)))
        .is_some_and(|keys| keys.contains(&key))
}

impl HanapApp {
    /// Takes the covers the worker found. Called once per frame.
    pub(super) fn drain_covers(&mut self, ctx: &Context) {
        while let Some((folder, gen, found)) = self.covers.finder.try_recv() {
            let key = cover_key(&folder);
            self.covers.pending.remove(&key);
            self.covers.known.insert(key, (found, gen));
        }
        if self.covers.publish {
            self.covers.publish = false;
            let keys: Arc<Vec<String>> = Arc::new(self.config.folder_cover_choices.keys().cloned().collect());
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(CHOSEN_KEYS), keys));
        }
    }

    /// Cover choices may have changed in another window.
    pub(super) fn covers_settings_changed(&mut self) {
        self.covers.publish = true;
        self.covers.invalidate();
    }

    pub(super) fn covers_busy(&self) -> bool {
        self.covers.is_busy()
    }

    pub(super) fn invalidate_covers(&mut self) {
        self.covers.invalidate();
    }

    /// The picture on a folder's front, if it has one and it is loaded. Asks for it otherwise.
    fn folder_cover_texture(&mut self, rec: &FileRecord, max_dim: u32) -> Option<TextureHandle> {
        if !self.config.show_folder_covers || !rec.is_dir {
            return None;
        }
        let key = cover_key(&rec.path);
        let (picture, fresh) = match self.covers.known.get(&key) {
            Some((p, g)) => (p.clone(), *g == self.covers.gen),
            None => (None, false),
        };
        if !fresh && !self.covers.pending.contains(&key) && self.covers.pending.len() < MAX_PENDING {
            self.covers.pending.insert(key.clone());
            self.covers.finder.request(CoverJob {
                folder: rec.path.clone(),
                gen: self.covers.gen,
                custom: self.config.folder_cover_choices.get(&key).cloned(),
                archive: is_archive_path(&self.config.drives, &rec.path),
                db_path: self.config.db_path(),
            });
        }
        let picture = picture?;
        self.get_or_load_thumb(&picture, max_dim)
    }

    /// Paints a folder with its cover. False when it has none (yet): draw the plain folder.
    pub(super) fn paint_folder_with_cover(
        &mut self,
        ui: &egui::Ui,
        rec: &FileRecord,
        rect: egui::Rect,
        max_dim: u32,
        tint: Color32,
    ) -> bool {
        match self.folder_cover_texture(rec, max_dim) {
            Some(tex) => {
                crate::art::paint_folder_cover(ui, rect, &rec.name, &tex, tint);
                true
            }
            None => false,
        }
    }

    pub(super) fn set_folder_cover(&mut self, folder: &str, picture: &str) {
        let key = cover_key(folder);
        self.config.folder_cover_choices.insert(key.clone(), picture.to_string());
        let _ = self.config.save();
        self.covers.known.remove(&key);
        self.covers.publish = true;
        let name = Path::new(picture)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        self.status_line = if self.config.show_folder_covers {
            format!("{} is now the cover of its folder.", name)
        } else {
            format!(
                "{} is now the cover of its folder. Folder pictures are off: turn them on in Drives & Settings, Behavior.",
                name
            )
        };
    }

    pub(super) fn clear_folder_cover(&mut self, folder: &str) {
        let key = cover_key(folder);
        self.config.folder_cover_choices.remove(&key);
        let _ = self.config.save();
        self.covers.known.remove(&key);
        self.covers.publish = true;
        self.status_line = "The folder picks its own cover again.".to_string();
    }
}
