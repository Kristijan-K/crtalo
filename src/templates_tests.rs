use super::*;
use crate::scene::Element;

#[test]
fn empty_library_lists_nothing_and_explains_how_to_create() {
    let _folder = test_folder("empty");
    let root = templates_dir();
    assert!(list_in(&root).is_empty());
    let err = name_of_in(&root, "missing").unwrap_err();
    assert_eq!(
        err,
        "No template 'missing'. No templates saved yet; create one with crtalo.templates.create({name: '...'})."
    );
}

#[test]
fn create_list_load_update_meta_and_delete_round_trips() {
    let _folder = test_folder("roundtrip");
    let root = templates_dir();
    let (slug, board) = create("Architecture Brief", None, Some("System context")).expect("create");
    assert_eq!(slug, "architecture-brief");
    assert!(board.is_file());
    assert_eq!(slug_of_board(&board), Some("architecture-brief".into()));

    let listed = list();
    assert_eq!(listed.len(), 1);
    let mine = &listed[0];
    assert_eq!(mine.slug, "architecture-brief");
    assert_eq!(mine.name, "Architecture Brief");
    assert_eq!(mine.summary, "System context");
    assert_eq!(mine.elements, 0);

    let (doc, name, _) = load_document("architecture-brief").expect("load");
    assert_eq!(name, "Architecture Brief");
    assert!(doc.embed_assets);

    // Update meta name via update_meta_in
    update_meta_in(&root, "architecture-brief", "System Brief").expect("update meta");
    assert_eq!(name_of("architecture-brief").unwrap(), "System Brief");

    // Duplicate via `from`
    let (copy_slug, _) =
        create("Architecture Brief", Some("architecture-brief"), None).expect("copy");
    assert_eq!(copy_slug, "architecture-brief-2");
    let (copy_doc, copy_name, _) = load_document("architecture-brief-2").expect("load copy");
    assert_eq!(copy_name, "Architecture Brief");
    assert!(copy_doc.embed_assets);

    // Delete works for templates and unknown_template_in lists remaining templates
    delete("architecture-brief").expect("delete");
    let err = load_document("architecture-brief").unwrap_err();
    assert_eq!(
        err,
        "No template 'architecture-brief'. Templates: architecture-brief-2"
    );
}

#[test]
fn legacy_flat_template_is_still_readable_and_deletable() {
    let _folder = test_folder("legacy");
    let root = templates_dir();
    fs::create_dir_all(&root).unwrap();
    let mut doc = Document::default();
    doc.meta.title = "Legacy Flat".into();
    doc.elements.push(Element::new("rect", 10.0, 20.0));
    let path = root.join("legacy-flat.rune-canvas.json");
    fs::write(&path, document_bytes(&doc).unwrap()).unwrap();

    let listed = list();
    let found = listed.iter().find(|t| t.slug == "legacy-flat").expect("listed");
    assert_eq!(found.name, "Legacy Flat");
    assert_eq!(found.elements, 1);
    assert_eq!(slug_of_board(&path), Some("legacy-flat".into()));

    delete("legacy-flat").expect("delete legacy");
    assert!(!path.exists());
}
