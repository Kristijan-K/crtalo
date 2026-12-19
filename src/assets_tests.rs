use super::*;
use crate::scene::{Element, ImageData};

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("crtalo-assets-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn encoded(format: image::ImageFormat, w: u32, h: u32) -> Vec<u8> {
    let picture = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([x as u8, y as u8, 90])
    }));
    let mut bytes = Cursor::new(Vec::new());
    picture.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

fn png() -> Vec<u8> {
    encoded(image::ImageFormat::Png, 30, 20)
}

fn drawing(name: &str) -> Document {
    let mut d = Document::default();
    let mut e = Element::new("image", 0.0, 0.0);
    e.image = Some(ImageData {
        asset: name.into(),
        natural: [30.0, 20.0],
        ..ImageData::default()
    });
    d.elements.push(e);
    d.validate().unwrap();
    d
}

#[test]
fn folders_are_named_after_the_document() {
    for (file, folder) in [
        ("/d/name.rune-canvas.json", "/d/name.assets"),
        ("/d/name.json", "/d/name.assets"),
        ("/d/v1.2.rune-canvas.json", "/d/v1.2.assets"),
        ("/d/name", "/d/name.assets"),
    ] {
        assert_eq!(folder_for(Path::new(file)), Path::new(folder));
    }
}

#[test]
fn an_open_asset_folder_can_be_used_without_procfs_on_other_platforms() {
    let folder = Folder::new();
    let handle = open_folder(&folder.0).expect("opening an asset directory must work");
    let anchored = anchored_folder(&folder.0, &handle);
    fs::write(anchored.join("example"), b"asset").unwrap();
    assert_eq!(fs::read(folder.0.join("example")).unwrap(), b"asset");
}

#[test]
fn images_are_stored_once_under_their_hash() {
    let dir = Folder::new();
    let assets = Assets::at(dir.0.join("a.assets"));
    let first = assets.add_bytes(&png()).unwrap();
    assert!(valid_asset(&first.name) && first.name.ends_with(".png"));
    assert_eq!(first.natural, [30.0, 20.0]);
    assert_eq!(assets.add_bytes(&png()).unwrap(), first);
    assert_eq!(assets.load(&first.name).unwrap(), png());
    assert!(assets.path(&first.name).unwrap().is_file());
    let jpeg = assets
        .add_bytes(&encoded(image::ImageFormat::Jpeg, 12, 8))
        .unwrap();
    assert!(jpeg.name.ends_with(".jpg") && jpeg.natural == [12.0, 8.0]);
    let webp = assets
        .add_bytes(&encoded(image::ImageFormat::WebP, 9, 7))
        .unwrap();
    assert!(webp.name.ends_with(".webp") && webp.natural == [9.0, 7.0]);
    assert_eq!(
        fs::read_dir(assets.folder()).unwrap().count(),
        3,
        "no temporary files are left"
    );
}

#[test]
fn shared_preview_cache_keeps_asset_folders_distinct() {
    let dir = Folder::new();
    let window = Assets::at(dir.0.join("document.assets")).blocking();
    let first = window.for_folder(dir.0.join("first.assets"));
    let second = window.for_folder(dir.0.join("second.assets"));
    let added = first.add_bytes(&png()).unwrap();
    assert!(matches!(first.picture(&added.name), Picture::Ready(_)));
    assert!(
        matches!(second.picture(&added.name), Picture::Broken(_)),
        "a missing stamp image must not use another folder's cached pixels"
    );
    assert!(matches!(first.picture(&added.name), Picture::Ready(_)));
    assert!(Arc::ptr_eq(&window.decoded, &first.decoded));
    assert!(Arc::ptr_eq(&first.pending, &second.pending));
    assert!(Arc::ptr_eq(&first.waker, &second.waker));
    assert_eq!(window.decoded.lock().unwrap().slots.len(), 2);
}

#[test]
fn a_preview_image_wakes_the_window_after_asynchronous_loading() {
    let dir = Folder::new();
    let window = Assets::at(dir.0.join("document.assets"));
    let (tx, rx) = std::sync::mpsc::channel();
    window.set_waker(Arc::new(move || {
        let _ = tx.send(());
    }));
    let stamp = window.for_folder(dir.0.join("stamp.assets"));
    let added = stamp.add_bytes(&png()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut picture = stamp.picture(&added.name);
    while matches!(picture, Picture::Loading) {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("preview did not wake the window");
        picture = stamp.picture(&added.name);
    }
    assert!(
        matches!(picture, Picture::Ready(_)),
        "the loaded preview should contain pixels"
    );
}

#[test]
fn bad_images_are_refused() {
    let dir = Folder::new();
    let assets = Assets::at(dir.0.join("a.assets"));
    let mut cut = png();
    cut.truncate(cut.len() / 2);
    let wide = encoded(image::ImageFormat::Png, 9_000, 1);
    for bad in [
        &b""[..],
        b"hello",
        b"GIF89a",
        b"\x89PNG\r\n\x1a\nnope",
        &cut,
        &wide,
        b"RIFF1234WEBPxxxx",
    ] {
        assert!(assets.add_bytes(bad).is_err());
    }
    assert!(!assets.folder().exists(), "nothing was written");
}

#[test]
fn svg_is_measured_and_may_not_reach_outside() {
    let svg = |body: &str| {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' {body}</svg>"
        )
    };
    let size = |body: &str| sniff(svg(body).as_bytes()).map(|(_, size)| size);
    assert_eq!(
        size("width='40' height='20px'><rect/>").unwrap(),
        [40.0, 20.0]
    );
    assert_eq!(size("viewBox='0 0 10 30'>").unwrap(), [10.0, 30.0]);
    assert_eq!(
        size("width='50' viewBox='0 0 10 30'>").unwrap(),
        [50.0, 150.0]
    );
    assert_eq!(
        size("width='100%' height='1in' viewBox='0,0,10,20'>").unwrap(),
        [48.0, 96.0]
    );
    assert!(
        size("viewBox='0 0 9 9'><use href='#a'/><image href='data:image/png;base64,AAAA'/>")
            .is_ok()
    );
    for bad in [
        "width='9' height='9'><image href='/etc/passwd'/>",
        "width='9' height='9'><image xlink:href='file:///etc/passwd'/>",
        "width='9' height='9'><use href='http://example.com/a.svg#x'/>",
        "width='9' height='9'><style>@IMPORT url(x.css)</style>",
        "width='0' height='0'>",
    ] {
        let found = size(bad);
        assert!(found.is_err() || bad.contains("width='0'"), "{bad}");
    }
    assert!(sniff(b"<html><body/></html>").is_err());
    let entities =
        "<!DOCTYPE svg [<!ENTITY a 'b'>]><svg xmlns='http://www.w3.org/2000/svg'>&a;</svg>";
    assert!(sniff(entities.as_bytes()).is_err());
}

#[cfg(unix)]
#[test]
fn links_and_changed_files_are_never_read() {
    use std::os::unix::fs::symlink;
    let dir = Folder::new();
    let assets = Assets::at(dir.0.join("a.assets"));
    let name = assets.add_bytes(&png()).unwrap().name;
    let path = assets.path(&name).unwrap();
    // Outside names cannot be asked for.
    for bad in ["../secret.png", "/etc/passwd", "sha256-abc.png", ""] {
        assert!(assets.path(bad).is_err() && assets.load(bad).is_err());
    }
    // A link in place of the image, even to the same bytes.
    let outside = dir.0.join("outside.png");
    fs::rename(&path, &outside).unwrap();
    symlink(&outside, &path).unwrap();
    assert!(assets.load(&name).is_err() && assets.path(&name).is_err());
    // Adding it again replaces the link and leaves its target alone.
    assets.add_bytes(&png()).unwrap();
    assert!(fs::symlink_metadata(&path).unwrap().is_file());
    assert_eq!(fs::read(&outside).unwrap(), png());
    fs::write(&path, b"tampered").unwrap();
    assert!(assets.load(&name).is_err());
    // A linked folder is not followed either.
    let linked = Assets::at(dir.0.join("linked.assets"));
    symlink(assets.folder(), linked.folder()).unwrap();
    assert!(linked.path(&name).is_err());
    assert!(linked.add_bytes(&png()).is_err());
    // A session folder must never chmod or write through a link either.
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(assets.folder(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(private_directory(linked.folder()).is_err());
    assert_eq!(
        fs::metadata(assets.folder()).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[test]
fn copying_needs_every_image_the_drawing_uses() {
    let dir = Folder::new();
    let from = Assets::at(dir.0.join("from.assets"));
    let used = from.add_bytes(&png()).unwrap().name;
    let undone = from
        .add_bytes(&encoded(image::ImageFormat::Png, 5, 5))
        .unwrap()
        .name;
    let unused = from
        .add_bytes(&encoded(image::ImageFormat::Png, 6, 6))
        .unwrap()
        .name;
    let to = dir.0.join("to.assets");
    let current = drawing(&used);
    let history = [
        drawing(&undone),
        drawing(&format!("sha256-{}.png", "0".repeat(64))),
    ];
    from.copy_to(&to, &current, &history).unwrap();
    assert!(missing(&current, &to).is_empty());
    assert!(locate(&to, &undone).is_ok(), "undo can bring this back");
    assert!(locate(&to, &unused).is_err());
    let lost = drawing(&format!("sha256-{}.png", "0".repeat(64)));
    assert!(from.copy_to(&to, &lost, []).is_err());
    assert_eq!(missing(&lost, &to).len(), 1);
    // Nothing is created for a drawing without images.
    let empty = dir.0.join("empty.assets");
    from.copy_to(&empty, &Document::default(), []).unwrap();
    assert!(!empty.exists());
}

#[cfg(unix)]
#[test]
fn an_untitled_drawing_keeps_its_images_privately_until_it_closes() {
    use std::os::unix::fs::PermissionsExt;
    let assets = Assets::untitled();
    let folder = assets.folder().to_path_buf();
    assert!(!folder.exists(), "created only when needed");
    let name = assets.add_bytes(&png()).unwrap().name;
    assert_eq!(
        fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(assets.load(&name).is_ok());
    drop(assets);
    assert!(!folder.exists());
}

#[test]
fn pictures_load_or_say_why_not() {
    let dir = Folder::new();
    let assets = Assets::at(dir.0.join("a.assets")).blocking();
    let name = assets.add_bytes(&png()).unwrap().name;
    assert!(
        matches!(assets.picture(&name), Picture::Ready(image) if image.size() == Some([30, 20]))
    );
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='9' height='9'/></svg>";
    let name = assets.add_bytes(svg).unwrap().name;
    assert!(matches!(assets.picture(&name), Picture::Ready(_)));
    let missing = format!("sha256-{}.png", "0".repeat(64));
    assert!(matches!(assets.picture(&missing), Picture::Broken(_)));
    for i in 0..(MAX_DECODED + 50) {
        assets.picture(&format!("sha256-{i:064x}.png"));
    }
    assert!(assets.decoded.lock().unwrap().slots.len() <= MAX_DECODED);
}

#[test]
fn image_loading_is_backpressured_instead_of_spawning_unbounded_workers() {
    let dir = Folder::new();
    let assets = Assets::at(dir.0.join("a.assets"));
    let name = assets.add_bytes(&png()).unwrap().name;
    assets.pending.store(MAX_PENDING, Ordering::Release);
    assert!(matches!(assets.picture(&name), Picture::Loading));
    assert!(assets.decoded.lock().unwrap().slots.is_empty());
    assets.pending.store(0, Ordering::Release);
    let assets = assets.blocking();
    assert!(matches!(assets.picture(&name), Picture::Ready(_)));
}

fn age(path: &Path, when: SystemTime) {
    OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(when)
        .unwrap();
}

/// Images unused for longer than the limit are deleted, an image touched when used is kept until
/// it has been unused for the limit, and folders and images from the future are left alone.
#[test]
fn embedded_images_unused_for_thirty_days_are_pruned() {
    let folder = Folder::new();
    let now = SystemTime::now();
    let day = Duration::from_secs(86_400);
    let old = name_for(b"old", "png");
    let used = name_for(b"used", "png");
    let future = name_for(b"future", "png");
    for name in [&old, &used, &future] {
        fs::write(folder.0.join(name), name.as_bytes()).unwrap();
    }
    fs::create_dir(folder.0.join("subfolder")).unwrap();
    age(&folder.0.join(&old), now - 40 * day);
    age(&folder.0.join(&used), now - 40 * day);
    age(&folder.0.join(&future), now + day);
    touch(&folder.0, &used);
    touch(&folder.0, "sha256-missing.png");
    // In 20 days the touched image has been unused for 20 days, and the untouched one for 60.
    assert_eq!(
        prune_embedded(&folder.0, now + 20 * day, EMBEDDED_MAX_AGE),
        1
    );
    assert!(!folder.0.join(&old).exists());
    assert!(folder.0.join(&used).exists() && folder.0.join(&future).exists());
    // In 31 days the touched image has been unused for longer than the limit.
    assert_eq!(
        prune_embedded(&folder.0, now + 31 * day, EMBEDDED_MAX_AGE),
        1
    );
    assert!(!folder.0.join(&used).exists());
    assert!(
        folder.0.join("subfolder").is_dir(),
        "folders are never removed"
    );
    let missing = folder.0.join("not-there");
    assert_eq!(prune_embedded(&missing, now, EMBEDDED_MAX_AGE), 0);
}

#[test]
fn more_than_64_small_images_stay_cached_without_evicting_each_other() {
    let dir = Folder::new();
    let assets = Assets::at(dir.0.join("a.assets")).blocking();
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='9' height='9' fill='#000000'/></svg>";
    let name = assets.add_bytes(svg).unwrap().name;
    for i in 0..100u32 {
        let swap = ColorSwap {
            from: "#000000".into(),
            to: format!("#{i:06x}"),
            name: None,
        };
        assert!(matches!(
            assets.picture_as(&name, &[swap], 256),
            Picture::Ready(_)
        ));
    }
    assert_eq!(assets.decoded.lock().unwrap().slots.len(), 100);
}

#[test]
fn current_epoch_ready_images_are_not_evicted_by_loading_or_older_epoch_prune() {
    let dir = Folder::new();
    let assets = Assets::at(dir.0.join("a.assets"));
    let cache = ImageCache::new(Arc::new(|| {}));
    let large = || {
        let img = cache.rgba(4096, 4096, vec![0; 4096 * 4096 * 4]);
        let _ = img.wait();
        Picture::Ready(img)
    };
    let key = |label: &str| -> PictureKey { (dir.0.clone(), label.to_owned(), 0, 0, 0) };

    let old_a = key("old_a");
    let old_b = key("old_b");
    let old_c = key("old_c");
    let cur_a = key("cur_a");
    let cur_b = key("cur_b");
    let cur_c = key("cur_c");
    let cur_d = key("cur_d");

    {
        let mut decoded = assets.decoded.lock().unwrap();
        for (idx, k) in [&old_a, &old_b, &old_c].into_iter().enumerate() {
            decoded.slots.insert(
                k.clone(),
                Slot {
                    picture: large(),
                    since: Instant::now(),
                    used: idx as u64 + 1,
                    last_epoch: 0,
                },
            );
        }
    }

    // Advance to epoch 1 and insert current-epoch Ready images.
    assets.begin_frame();
    {
        let mut decoded = assets.decoded.lock().unwrap();
        assert_eq!(decoded.epoch, 1);
        for (idx, k) in [&cur_a, &cur_b].into_iter().enumerate() {
            decoded.slots.insert(
                k.clone(),
                Slot {
                    picture: large(),
                    since: Instant::now(),
                    used: idx as u64 + 10,
                    last_epoch: 1,
                },
            );
        }
        // Over MAX_CACHE_BYTES: older-epoch slots are evicted in LRU order (old_a, old_b first).
        decoded.prune(&cur_b);
        assert!(!decoded.slots.contains_key(&old_a));
        assert!(!decoded.slots.contains_key(&old_b));
        assert!(decoded.slots.contains_key(&old_c));
        assert!(decoded.slots.contains_key(&cur_a));
        assert!(decoded.slots.contains_key(&cur_b));

        // Adding another current-epoch Ready image evicts the remaining older-epoch slot (old_c).
        decoded.slots.insert(
            cur_c.clone(),
            Slot {
                picture: large(),
                since: Instant::now(),
                used: 12,
                last_epoch: 1,
            },
        );
        decoded.prune(&cur_c);
        assert!(!decoded.slots.contains_key(&old_c));
        assert!(decoded.slots.contains_key(&cur_a));
        assert!(decoded.slots.contains_key(&cur_b));
        assert!(decoded.slots.contains_key(&cur_c));

        // Even when over MAX_CACHE_BYTES, current-epoch Ready slots are not evicted while <= MAX_DECODED.
        decoded.slots.insert(
            cur_d.clone(),
            Slot {
                picture: large(),
                since: Instant::now(),
                used: 13,
                last_epoch: 1,
            },
        );
        decoded.prune(&cur_d);
        assert!(decoded.slots.contains_key(&cur_a));
        assert!(decoded.slots.contains_key(&cur_b));
        assert!(decoded.slots.contains_key(&cur_c));
        assert!(decoded.slots.contains_key(&cur_d));
    }

    // Inserting a Loading placeholder via picture_as must not evict any Ready slot.
    let before = assets.decoded.lock().unwrap().slots.len();
    let _ = assets.picture("sha256-0000000000000000000000000000000000000000000000000000000000000001.png");
    let decoded = assets.decoded.lock().unwrap();
    assert_eq!(decoded.slots.len(), before + 1);
    assert!(decoded.slots.contains_key(&cur_a));
    assert!(decoded.slots.contains_key(&cur_b));
    assert!(decoded.slots.contains_key(&cur_c));
    assert!(decoded.slots.contains_key(&cur_d));
}
