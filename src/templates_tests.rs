use super::*;

#[test]
fn create_list_load_and_delete_round_trips() {
    let _folder = test_folder("roundtrip");
    let (slug, board) = create("Architecture Brief", None, Some("System context")).expect("create");
    assert_eq!(slug, "architecture-brief");
    assert!(board.is_file());
    assert_eq!(slug_of_board(&board), Some("architecture-brief".into()));

    let listed = list();
    assert!(listed.iter().any(|t| t.slug == "flowchart" && t.builtin));
    let mine = listed
        .iter()
        .find(|t| t.slug == "architecture-brief")
        .expect("listed");
    assert!(!mine.builtin);
    assert_eq!(mine.name, "Architecture Brief");
    assert_eq!(mine.summary, "System context");
    assert_eq!(mine.elements, 0);

    let (doc, name, _) = load_document("architecture-brief").expect("load");
    assert_eq!(name, "Architecture Brief");
    assert!(doc.embed_assets);

    // Duplicate via `from`
    let (copy_slug, _) = create("Architecture Brief", Some("flowchart"), None).expect("copy");
    assert_eq!(copy_slug, "architecture-brief-2");
    let (copy_doc, _, _) = load_document("architecture-brief-2").expect("load copy");
    assert!(!copy_doc.elements.is_empty());

    // Delete works for user templates, refuses built-ins
    assert!(delete("flowchart").is_err());
    delete("architecture-brief").expect("delete");
    assert!(load_document("architecture-brief").is_err());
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
