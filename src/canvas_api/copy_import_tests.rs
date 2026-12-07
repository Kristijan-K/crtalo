use super::*;
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::os::unix::fs::symlink;
use uuid::Uuid;

/// A fresh folder with an import folder and a folder outside it.
fn setup() -> (PathBuf, PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("od-import-{}", Uuid::new_v4().simple()));
    let root = base.join("imports");
    let outside = base.join("outside");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    (
        base,
        fs::canonicalize(root).unwrap(),
        fs::canonicalize(outside).unwrap(),
    )
}

fn png_name(bytes: &[u8]) -> String {
    let hex: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("sha256-{hex}.png")
}

const DRAWING: &str = r#"{"version":2,"meta":{"title":"Plan"},"elements":[
    {"id":"a","kind":"rect","x":0,"y":0,"w":40,"h":20},
    {"id":"b","kind":"rect","x":200,"y":0,"w":40,"h":20},
    {"id":"ab","kind":"arrow","x":0,"y":0,"w":10,"h":10,"points":[[0,0],[10,10]],"bindings":{"start_id":"a","end_id":"b"}}
]}"#;

fn with_image(name: &str) -> String {
    DRAWING.replace(
        "]}",
        &format!(
            r#",{{"id":"pic","kind":"image","x":0,"y":40,"w":20,"h":20,"image":{{"asset":"{name}","natural":[2,2]}}}}]}}"#
        ),
    )
}

#[test]
fn a_path_outside_the_import_folder_or_with_parent_parts_is_refused() {
    let (base, root, outside) = setup();
    let file = outside.join("plan.rune-canvas.json");
    fs::write(&file, DRAWING).unwrap();
    assert!(
        locate(&root, file.to_str().unwrap())
            .unwrap_err()
            .contains("outside")
    );
    let escape = format!("{}/../outside/plan.rune-canvas.json", root.display());
    assert!(locate(&root, &escape).unwrap_err().contains(".."));
    assert!(
        locate(&root, "plan.rune-canvas.json")
            .unwrap_err()
            .contains("absolute")
    );
    assert!(locate(&root, "/").is_err());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn only_rune_canvas_json_names_are_imported() {
    let (base, root, _) = setup();
    fs::write(root.join("plan.json"), DRAWING).unwrap();
    let plain = format!("{}/plan.json", root.display());
    assert!(
        locate(&root, &plain)
            .unwrap_err()
            .contains(".rune-canvas.json")
    );
    let bare = format!("{}/.rune-canvas.json", root.display());
    assert!(locate(&root, &bare).is_err());
    fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn a_linked_file_or_a_linked_folder_is_refused() {
    let (base, root, outside) = setup();
    let target = outside.join("plan.rune-canvas.json");
    fs::write(&target, DRAWING).unwrap();
    symlink(&target, root.join("link.rune-canvas.json")).unwrap();
    let link = format!("{}/link.rune-canvas.json", root.display());
    assert!(locate(&root, &link).unwrap_err().contains("Links"));
    symlink(&outside, root.join("linked")).unwrap();
    let through = format!("{}/linked/plan.rune-canvas.json", root.display());
    assert!(locate(&root, &through).unwrap_err().contains("Links"));
    // The original behind the link is untouched by the refusal.
    assert_eq!(fs::read_to_string(&target).unwrap(), DRAWING);
    fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn the_import_folder_must_be_an_existing_absolute_folder_and_not_a_link() {
    let (base, root, _) = setup();
    assert!(import_root("imports").unwrap_err().contains("absolute"));
    assert!(
        import_root("/does/not/exist")
            .unwrap_err()
            .contains("--import-root")
    );
    assert_eq!(import_root(root.to_str().unwrap()).unwrap(), root);
    let file = base.join("plain.txt");
    fs::write(&file, b"x").unwrap();
    assert!(
        import_root(file.to_str().unwrap())
            .unwrap_err()
            .contains("folder")
    );
    let link = base.join("link");
    symlink(&root, &link).unwrap();
    assert!(
        import_root(link.to_str().unwrap())
            .unwrap_err()
            .contains("folder")
    );
    fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn the_import_folder_itself_cannot_be_swapped_for_a_link() {
    let (base, root, outside) = setup();
    fs::write(outside.join("plan.rune-canvas.json"), DRAWING).unwrap();
    let moved = base.join("moved");
    fs::rename(&root, &moved).unwrap();
    symlink(&outside, &root).unwrap();
    let requested = format!("{}/plan.rune-canvas.json", root.display());
    assert!(
        locate(&root, &requested)
            .unwrap_err()
            .contains("not a folder")
    );
    fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn an_empty_overlong_or_special_file_is_refused() {
    use std::os::unix::net::UnixListener;
    let (base, root, _) = setup();
    assert!(locate(&root, "").unwrap_err().contains("4096"));
    let long = format!("{}/{}", root.display(), "a".repeat(MAX_PATH));
    assert!(locate(&root, &long).unwrap_err().contains("4096"));
    // A socket is a special file: it is neither located nor opened.
    let socket = root.join("pipe.rune-canvas.json");
    let _listener = UnixListener::bind(&socket).unwrap();
    assert!(
        locate(&root, socket.to_str().unwrap())
            .unwrap_err()
            .contains("not a drawing file")
    );
    assert!(read_file(&socket).is_err());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn an_oversize_file_is_refused_before_it_is_read() {
    let (base, root, _) = setup();
    let file = root.join("huge.rune-canvas.json");
    fs::File::create(&file)
        .unwrap()
        .set_len(MAX_BYTES + 1)
        .unwrap();
    let found = locate(&root, file.to_str().unwrap()).unwrap();
    assert!(read_file(&found).unwrap_err().contains("larger"));
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn a_linked_drawing_keeps_its_elements_bindings_and_checked_images() {
    let (base, root, _) = setup();
    let png = b"not really a png, but its name is its hash";
    let name = png_name(png);
    let file = root.join("pic.rune-canvas.json");
    fs::write(&file, with_image(&name)).unwrap();
    fs::create_dir_all(root.join("pic.assets")).unwrap();
    fs::write(root.join("pic.assets").join(&name), png).unwrap();
    let bytes = read_file(&file).unwrap();
    let plan = plan(&bytes, &assets::folder_for(&file)).unwrap();
    assert_eq!(plan.document.elements.len(), 4);
    let arrow = plan
        .document
        .elements
        .iter()
        .find(|e| e.id == "ab")
        .unwrap();
    assert_eq!(
        arrow.bindings.as_ref().unwrap().start_id.as_deref(),
        Some("a")
    );
    assert_eq!(plan.images, vec![(name, png.to_vec())]);
    fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn a_missing_mismatched_or_linked_image_is_refused() {
    let (base, root, outside) = setup();
    let png = b"image bytes";
    let name = png_name(png);
    let doc = with_image(&name);
    let file = root.join("pic.rune-canvas.json");
    fs::write(&file, &doc).unwrap();
    let folder = assets::folder_for(&file);
    // Missing.
    assert!(plan(doc.as_bytes(), &folder).is_err());
    // Bytes that do not match the name.
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(&name), b"other bytes").unwrap();
    assert!(
        plan(doc.as_bytes(), &folder)
            .unwrap_err()
            .contains("cannot be copied")
    );
    // A linked folder holding the right bytes is still not read.
    fs::remove_dir_all(&folder).unwrap();
    fs::create_dir_all(outside.join("pics")).unwrap();
    fs::write(outside.join("pics").join(&name), png).unwrap();
    symlink(outside.join("pics"), &folder).unwrap();
    assert!(plan(doc.as_bytes(), &folder).is_err());
    // A linked image file inside a real image folder is not read either.
    fs::remove_file(&folder).unwrap();
    fs::create_dir_all(&folder).unwrap();
    symlink(outside.join("pics").join(&name), folder.join(&name)).unwrap();
    assert!(plan(doc.as_bytes(), &folder).is_err());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn embedded_images_must_be_exactly_the_used_ones_and_match_their_names() {
    let png = b"embedded bytes";
    let name = png_name(png);
    let doc = format!(
        r#"{{"version":2,"meta":{{"title":"E"}},"embed_assets":true,"elements":[{{"id":"pic","kind":"image","x":0,"y":0,"w":20,"h":20,"image":{{"asset":"{name}","natural":[2,2]}}}}],"embedded_assets":{{"{name}":"{}"}}}}"#,
        STANDARD.encode(png)
    );
    let folder = Path::new("/nonexistent-folder");
    let ok = plan(doc.as_bytes(), folder).unwrap();
    assert_eq!(ok.images, vec![(name.clone(), png.to_vec())]);
    assert!(ok.document.embedded_assets.is_empty());
    // An extra embedded image that no element uses is refused.
    let extra = doc.replace(
        &format!(r#""{name}":"#),
        &format!(r#""{}":"AAAA","{name}":"#, png_name(b"unused")),
    );
    assert!(plan(extra.as_bytes(), folder).is_err());
    // Bytes that do not match the name are refused.
    let wrong = doc.replace(&STANDARD.encode(png), &STANDARD.encode(b"changed"));
    assert!(
        plan(wrong.as_bytes(), folder)
            .unwrap_err()
            .contains("match")
    );
}
