//! Open-image previews use the committed in-memory document, even for saved images.
//! Keep snapshots and pictures out of the persistent recent-files cache.
use super::{
    AppState,
    files::{self, Preview, THUMB_NONE, THUMB_PENDING, THUMB_READY},
};
use crate::assets::{Assets, Picture};
use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    image: u64,
    store: u64,
    dark: bool,
}

struct Entry {
    preview: Preview,
    decoded: bool,
}

#[derive(Default)]
pub struct ImageThumbs {
    assets: Option<Arc<Assets>>,
    entries: HashMap<Key, Entry>,
    // At most one cloned document and one renderer per window. Even when its image
    // disappears, wait for that worker before scheduling another.
    running: Option<Preview>,
    retired: HashSet<String>,
}

impl AppState {
    fn image_thumb_key(&self, i: usize) -> Key {
        let (image, store, _) = self.image_data(i);
        Key {
            image,
            store: store.cache_key(),
            dark: self.dark.get(),
        }
    }

    pub fn image_preview(&self, i: usize) -> Option<&Preview> {
        if i >= self.image_count() {
            return None;
        }
        self.image_thumbs
            .entries
            .get(&self.image_thumb_key(i))
            .map(|e| &e.preview)
    }

    pub fn image_thumb_assets(&self) -> Option<&Assets> {
        self.image_thumbs.assets.as_deref()
    }

    pub fn tick_image_thumbs(&mut self) -> bool {
        if !self.images_open {
            return false;
        }
        let count = self.image_count();
        let mut changed = false;
        if self
            .image_thumbs
            .running
            .as_ref()
            .is_some_and(|p| p.state() != THUMB_PENDING)
        {
            let finished = self.image_thumbs.running.take().unwrap();
            if let Some(name) = finished.thumb.get() {
                self.image_thumbs.retired.insert(name.clone());
            }
            changed = true;
        }

        // Reconcile only on a list/revision/theme change. A late worker publishes
        // into its own Preview, never into a replacement at the same index.
        if self.image_thumbs.entries.len() != count
            || (0..count).any(|i| self.image_preview(i).is_none())
        {
            let mut old = std::mem::take(&mut self.image_thumbs.entries);
            for i in 0..count {
                let key = self.image_thumb_key(i);
                let entry = old.remove(&key).unwrap_or_else(|| Entry {
                    preview: Preview {
                        path: Default::default(),
                        label: self.image_title(i),
                        at: 0,
                        missing: false,
                        thumb: Arc::default(),
                        state: Arc::new(AtomicU8::new(
                            if self.image_data(i).1.document.elements.is_empty() {
                                THUMB_NONE
                            } else {
                                THUMB_PENDING
                            },
                        )),
                    },
                    decoded: false,
                });
                self.image_thumbs.entries.insert(key, entry);
            }
            self.image_thumbs
                .retired
                .extend(old.values().filter_map(|e| e.preview.thumb.get().cloned()));
            changed = true;
        }
        if let Some(assets) = &self.image_thumbs.assets {
            // A worker may have written an identical PNG but not published its
            // name yet. Only unlink between jobs, after checking every live name.
            if self.image_thumbs.running.is_none() && !self.image_thumbs.retired.is_empty() {
                for entry in self.image_thumbs.entries.values() {
                    if let Some(name) = entry.preview.thumb.get() {
                        self.image_thumbs.retired.remove(name);
                    }
                }
                for name in self.image_thumbs.retired.drain() {
                    let _ = std::fs::remove_file(assets.folder().join(name));
                }
            }
            for entry in self.image_thumbs.entries.values_mut() {
                if !entry.decoded
                    && entry.preview.state() == THUMB_READY
                    && let Some(name) = entry.preview.thumb.get()
                    && !matches!(assets.picture(name), Picture::Loading)
                {
                    entry.decoded = true;
                    changed = true;
                }
            }
        }

        if self.image_thumbs.running.is_none()
            && let Some(i) = (0..count).find(|&i| {
                self.image_preview(i)
                    .is_some_and(|p| p.state() == THUMB_PENDING)
            })
        {
            self.start_image_thumb(i);
            changed = true;
        }
        changed
    }

    fn start_image_thumb(&mut self, i: usize) {
        let preview = self.image_preview(i).unwrap().clone();
        let assets = self
            .image_thumbs
            .assets
            .get_or_insert_with(|| Arc::new(Assets::untitled().with_waker_of(&self.assets)))
            .clone();
        let (_, store, source) = self.image_data(i);
        // The editor already materialised the images. The snapshot renderer
        // reads them via --assets; do not encode them again for a tiny preview.
        let mut document = store.document.clone();
        document.embed_assets = false;
        document.embedded_assets.clear();
        let folder = source.folder().to_owned();
        let dark = self.dark.get();
        let waker = self.waker.clone();
        let job = preview.clone();
        let worker = std::thread::Builder::new()
            .name("crtalo-image-thumb".into())
            .spawn(move || {
                let dir = assets.folder();
                let path = dir.join(format!("{}.json", uuid::Uuid::new_v4()));
                let result = crate::persistence::create_private_dir(dir)
                    .and_then(|_| crate::persistence::write_private(&path, &document))
                    .and_then(|_| files::render_thumbnail(&document, &path, &folder, dark, dir));
                let _ = std::fs::remove_file(path);
                let state = match result {
                    Ok(name) => {
                        let _ = job.thumb.set(name);
                        THUMB_READY
                    }
                    Err(e) => {
                        eprintln!("Crtalo: could not render an open-image preview: {e}");
                        THUMB_NONE
                    }
                };
                job.state.store(state, Ordering::Release);
                crate::ai::wake(&waker);
            });
        if worker.is_ok() {
            self.image_thumbs.running = Some(preview);
        } else {
            preview.state.store(THUMB_NONE, Ordering::Release);
        }
    }
}
