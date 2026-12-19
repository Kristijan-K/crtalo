//! Shape-pack format, registry, search, install/remove, build tool and CLI tests.

use super::format::{LabelAt, MAX_SVG_BYTES, Paint, PortsPreset, ShapeType};
use super::*;
use crate::ai::{IconLook, Settings};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "crtalo-packs-{tag}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&root).expect("create temp root");
    root
}

const TINY_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 32"><rect width="64" height="32"/></svg>"#;

fn minimal_pack(id: &str, shapes: Value) -> Value {
    json!({
        "format": "crtalo-pack/1",
        "id": id,
        "name": format!("Pack {id}"),
        "version": "1.0.0",
        "license": { "name": "MIT" },
        "description": "A test pack.",
        "categories": [ { "id": "core", "name": "Core" } ],
        "shapes": shapes
    })
}

fn path_shape(id: &str, name: &str, keywords: Value) -> Value {
    json!({
        "id": id,
        "name": name,
        "category": "core",
        "keywords": keywords,
        "type": "path",
        "size": [50, 50],
        "parts": [{ "d": "M0 0 L1 0 L1 1 L0 1 Z", "paint": "outline" }],
        "ports": "box"
    })
}

fn write_pack(root: &Path, id: &str, pack: &Value) {
    let folder = root.join("packs").join(id);
    fs::create_dir_all(&folder).expect("pack folder");
    fs::write(
        folder.join("pack.json"),
        serde_json::to_vec_pretty(pack).expect("pack json"),
    )
    .expect("write pack");
}

fn write_source(dir: &Path, name: &str, pack: &Value) -> PathBuf {
    fs::create_dir_all(dir).expect("source dir");
    let path = dir.join(name);
    fs::write(&path, serde_json::to_vec_pretty(pack).expect("json")).expect("write source");
    path
}

fn validate_json(value: &Value) -> Result<Vec<String>, PackError> {
    parse_and_validate(value.to_string().as_bytes()).map(|(_, warnings)| warnings)
}

#[test]
fn bundled_packs_validate() {
    assert!(!BUNDLED.is_empty(), "there is at least one bundled pack");
    for (id, text) in BUNDLED {
        let (pack, warnings) =
            parse_and_validate(text.as_bytes()).unwrap_or_else(|e| panic!("bundled {id}: {e}"));
        assert_eq!(pack.id, *id, "listed id matches the file id");
        assert!(!pack.shapes.is_empty(), "bundled {id} has shapes");
        assert!(warnings.is_empty(), "bundled {id} warnings: {warnings:?}");
        assert_eq!(pack.format, PACK_FORMAT);
    }
    let root = temp_root("bundled");
    let registry = Registry::load_in(&root, &Settings::default());
    let (pack, shape) = registry
        .shape("test", "exclusive-gateway")
        .expect("the bundled test pack has its gateway");
    assert_eq!(pack.meta.name, "Test stencils");
    assert_eq!(shape.kind, ShapeType::Path);
    assert_eq!(shape.ports.list().len(), 4);
    assert_eq!(pack.source, PackSource::Bundled);
    assert!(pack.enabled);
    assert!(registry.broken().is_empty());
}

#[test]
fn a_pack_with_an_external_svg_reference_is_refused() {
    let pack = minimal_pack(
        "icons",
        json!([{
            "id": "bad-icon",
            "name": "Bad icon",
            "type": "icon",
            "size": [64, 64],
            "svg": "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\"><image href=\"https://example.com/x.png\"/></svg>",
            "ports": "box"
        }]),
    );
    let err = validate_json(&pack).expect_err("external reference must be refused");
    assert!(err.to_string().contains("refers to other files"), "{err}");

    let local = minimal_pack(
        "icons",
        json!([{
            "id": "good-icon",
            "name": "Good icon",
            "type": "icon",
            "size": [64, 64],
            "svg": "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\"><defs><rect id=\"r\" width=\"8\" height=\"8\"/></defs><use href=\"#r\"/></svg>",
            "ports": "box"
        }]),
    );
    validate_json(&local).expect("a local # reference is fine");
}

#[test]
fn install_copies_and_remove_deletes_only_user_packs() {
    let root = temp_root("install");
    let mut registry = Registry::load_in(&root, &Settings::default());
    let source_dir = root.join("sources");
    let mine = write_source(
        &source_dir,
        "mine.crtalo-pack.json",
        &minimal_pack("mine", json!([path_shape("box", "Box", json!([]))])),
    );
    let other = write_source(
        &source_dir,
        "other.crtalo-pack.json",
        &minimal_pack("other", json!([path_shape("box", "Box", json!([]))])),
    );

    let meta = registry.install(&mine).expect("install mine");
    assert_eq!(meta.id, "mine");
    let installed = root.join("packs").join("mine").join("pack.json");
    assert!(installed.is_file(), "install copies pack.json");
    assert_eq!(fs::read(&installed).unwrap(), fs::read(&mine).unwrap());
    assert!(registry.shape("mine", "box").is_some());

    registry.install(&other).expect("install other");
    assert!(registry.shape("other", "box").is_some());

    // The bundled pack id cannot be installed or removed.
    let bundled_file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/packs/test.crtalo-pack.json");
    let err = registry
        .install(&bundled_file)
        .expect_err("bundled id is refused");
    assert!(err.to_string().contains("rename the pack id"), "{err}");
    let err = registry
        .remove("test")
        .expect_err("bundled cannot be removed");
    assert!(err.to_string().contains("bundled"), "{err}");
    assert!(registry.shape("test", "exclusive-gateway").is_some());

    registry.remove("mine").expect("remove mine");
    assert!(!root.join("packs").join("mine").exists());
    assert!(registry.shape("mine", "box").is_none());
    assert!(root.join("packs").join("other").join("pack.json").is_file());
    assert!(registry.shape("other", "box").is_some());
    let err = registry.remove("mine").expect_err("already removed");
    assert!(err.to_string().contains("no user pack"), "{err}");
}

#[test]
fn broken_user_packs_are_listed_and_can_be_removed() {
    let root = temp_root("broken");
    let folder = root.join("packs").join("broken");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("pack.json"), "{ not json").unwrap();
    let registry = Registry::load_in(&root, &Settings::default());
    let broken = registry
        .broken()
        .iter()
        .find(|b| b.id == "broken")
        .expect("broken pack listed");
    assert!(broken.error.contains("not a valid"), "{}", broken.error);
    assert!(registry.shape("broken", "anything").is_none());

    let mut registry = registry;
    let text = registry_cli(&["list".into()], &mut registry).expect("list");
    assert!(text.contains("! broken"), "{text}");
    assert!(text.contains("test\tTest stencils"), "{text}");
    let json_text =
        registry_cli(&["list".into(), "--json".into()], &mut registry).expect("list json");
    let parsed: Value = serde_json::from_str(&json_text).expect("json list");
    assert_eq!(parsed["broken"][0]["id"], "broken");
    assert!(
        parsed["packs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == "test")
    );

    registry.remove("broken").expect("remove broken folder");
    assert!(!folder.exists());
    assert!(registry.broken().is_empty());

    // A user pack using a bundled id is listed broken instead of shadowing it.
    let collision = write_pack_json_value(
        &root,
        "test",
        &minimal_pack("test", json!([path_shape("box", "Box", json!([]))])),
    );
    let registry = Registry::load_in(&root, &Settings::default());
    let broken = registry
        .broken()
        .iter()
        .find(|b| b.id == "test")
        .unwrap_or_else(|| panic!("collision listed broken: {:?}", registry.broken()));
    assert!(
        broken.error.contains("rename the pack id"),
        "{}",
        broken.error
    );
    assert!(collision.is_file());
}

fn write_pack_json_value(root: &Path, folder: &str, pack: &Value) -> PathBuf {
    let dir = root.join("packs").join(folder);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pack.json");
    fs::write(&path, serde_json::to_vec(pack).unwrap()).unwrap();
    path
}

#[test]
fn search_ranks_name_over_keywords() {
    let root = temp_root("search");
    write_pack(
        &root,
        "alpha",
        &minimal_pack(
            "alpha",
            Value::Array(vec![
                path_shape("queue", "Queue", json!([])),
                path_shape("worker", "Worker", json!(["queue"])),
                path_shape("other", "Other", json!(["queue"])),
            ]),
        ),
    );
    let mut registry = Registry::load_in(&root, &Settings::default());
    let in_alpha = Filter::pack("alpha");
    let results = registry.search("queue", &in_alpha, 20);
    let ids: Vec<&str> = results
        .iter()
        .map(|(_, shape, _)| shape.id.as_str())
        .collect();
    assert_eq!(
        ids.first(),
        Some(&"queue"),
        "name match ranks first: {ids:?}"
    );
    assert_eq!(results[0].0.meta.id, "alpha");
    assert!(results[0].2 > results[1].2, "name beats keyword");
    assert_eq!(results.len(), 3);

    let limited = registry.search("queue", &in_alpha, 1);
    assert_eq!(limited.len(), 1);
    assert_eq!(limited[0].1.id, "queue");
    assert!(registry.search("queue", &in_alpha, 0).is_empty());

    let by_category = registry.search("core", &in_alpha, 20);
    assert_eq!(by_category.len(), 3, "category name matches all three");
    let only_pack = registry.search("queue", &Filter::pack("alpha"), 20);
    assert_eq!(only_pack.len(), 3);
    assert!(
        registry
            .search("queue", &Filter::pack("test"), 20)
            .is_empty()
    );
    assert!(
        registry
            .search("zzzznope", &Filter::default(), 20)
            .is_empty()
    );
    let by_kind = registry.search(
        "queue",
        &Filter {
            pack: Some("alpha".into()),
            kind: Some(ShapeType::Icon),
            ..Default::default()
        },
        20,
    );
    assert!(by_kind.is_empty());
    let by_kind = registry.search(
        "queue",
        &Filter {
            pack: Some("alpha".into()),
            kind: Some(ShapeType::Path),
            ..Default::default()
        },
        20,
    );
    assert_eq!(by_kind.len(), 3);

    // Favourites (+50) and recents (+30) change scores without breaking ties.
    assert!(registry.toggle_favourite("alpha/worker"));
    assert!(registry.is_favourite("alpha/worker"));
    registry.record_recent("alpha/queue");
    let boosted = registry.search("queue", &in_alpha, 20);
    let score_of = |list: &[(&LoadedPack, &PackShape, i32)], id: &str| {
        list.iter()
            .find(|(_, s, _)| s.id == id)
            .map(|(_, _, n)| *n)
            .unwrap()
    };
    assert_eq!(score_of(&boosted, "queue"), 120 + 30);
    assert_eq!(score_of(&boosted, "worker"), 60 + 50);
    assert!(!registry.toggle_favourite("alpha/worker"));
    assert!(!registry.is_favourite("alpha/worker"));

    // Recents keep the newest first, at most 24.
    for index in 0..30 {
        registry.record_recent(&format!("alpha/shape-{index}"));
    }
    assert_eq!(registry.recents().len(), RECENTS_MAX);
    assert_eq!(registry.recents()[0], "alpha/shape-29");
    assert_eq!(registry.favourites(), &[] as &[String]);
}

#[test]
fn disabled_packs_are_not_searched() {
    let root = temp_root("disabled");
    write_pack(
        &root,
        "alpha",
        &minimal_pack(
            "alpha",
            json!([path_shape("queue", "Queue", json!(["queue"]))]),
        ),
    );
    let mut disabled = vec!["alpha".to_string()];
    disabled.extend(BUNDLED.iter().map(|(id, _)| (*id).to_string()));
    let settings = Settings {
        packs_disabled: disabled,
        ..Settings::default()
    };
    let mut registry = Registry::load_in(&root, &settings);
    assert!(!registry.enabled("alpha"));
    assert!(!registry.enabled("test"));
    assert!(!registry.enabled("uml"));
    assert!(registry.search("queue", &Filter::default(), 20).is_empty());
    assert!(
        registry
            .search("gateway", &Filter::default(), 20)
            .is_empty()
    );
    assert!(registry.shape("alpha", "queue").is_none());
    assert!(registry.shape("test", "exclusive-gateway").is_none());
    let list = registry_cli(&["list".into()], &mut registry).expect("list");
    assert!(
        list.contains("alpha\tPack alpha\t1.0.0\t") && list.contains("\tdisabled\t1"),
        "{list}"
    );

    registry.set_enabled("alpha", true);
    assert!(registry.enabled("alpha"));
    let found = registry.search("queue", &Filter::default(), 20);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0.meta.id, "alpha");

    registry.set_enabled("alpha", false);
    assert!(registry.search("queue", &Filter::default(), 20).is_empty());
}

#[test]
fn pack_build_names_and_categories_from_paths() {
    let root = temp_root("build");
    let input = root.join("icons");
    fs::create_dir_all(input.join("Amazon")).unwrap();
    fs::create_dir_all(input.join("Storage")).unwrap();
    fs::write(input.join("Amazon/Arch_Amazon-EC2_64.svg"), TINY_SVG).unwrap();
    fs::write(input.join("Storage/S3_64.svg"), TINY_SVG).unwrap();
    fs::write(input.join("Amazon/Compute_Lambda.svg"), TINY_SVG).unwrap();

    let outcome = build_icon_pack(&BuildOptions::new(&input, "local-icons", "Local icons"))
        .expect("build pack");
    let pack = &outcome.pack;
    assert_eq!(pack.format, PACK_FORMAT);
    assert_eq!(pack.id, "local-icons");
    assert_eq!(pack.name, "Local icons");
    assert_eq!(pack.shapes.len(), 3);
    assert!(outcome.skipped.is_empty());
    assert!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);

    let ec2 = pack
        .shapes
        .iter()
        .find(|shape| shape.name == "Amazon EC2")
        .unwrap_or_else(|| {
            panic!(
                "Amazon EC2 built: {:?}",
                pack.shapes.iter().map(|s| &s.name).collect::<Vec<_>>()
            )
        });
    assert_eq!(ec2.kind, ShapeType::Icon);
    assert_eq!(ec2.keywords, vec!["amazon", "ec2"]);
    assert_eq!(ec2.category.as_deref(), Some("amazon"));
    assert_eq!(ec2.size, [64.0, 32.0]);
    assert_eq!(ec2.label.at, LabelAt::Below);
    assert_eq!(ec2.ports.list().len(), 4);
    assert!(ec2.svg.as_deref().unwrap().contains("<svg"));
    assert!(ec2.parts.is_empty());

    let lambda = pack
        .shapes
        .iter()
        .find(|s| s.name == "Compute Lambda")
        .unwrap();
    assert_eq!(lambda.keywords, vec!["compute", "lambda"]);
    let s3 = pack.shapes.iter().find(|s| s.name == "S3").unwrap();
    assert_eq!(s3.category.as_deref(), Some("storage"));
    let mut category_ids: Vec<&str> = pack.categories.iter().map(|c| c.id.as_str()).collect();
    category_ids.sort();
    assert_eq!(category_ids, vec!["amazon", "storage"]);
    validate(pack).expect("built pack validates");

    // Prefix categories: "Arch" from the file name prefix, and "Compute" for Compute_Lambda.
    let mut prefix = BuildOptions::new(&input, "local-icons", "Local icons");
    prefix.categories_from = CategoriesFrom::Prefix;
    let prefixed = build_icon_pack(&prefix).expect("prefix categories").pack;
    let ec2 = prefixed
        .shapes
        .iter()
        .find(|s| s.name == "Amazon EC2")
        .unwrap();
    assert_eq!(ec2.category.as_deref(), Some("arch"));
    let lambda = prefixed.shapes.iter().find(|s| s.name == "Lambda").unwrap();
    assert_eq!(lambda.category.as_deref(), Some("compute"));
    let s3 = prefixed.shapes.iter().find(|s| s.name == "S3").unwrap();
    assert_eq!(s3.category.as_deref(), Some("s3"));
    assert!(
        prefixed
            .categories
            .iter()
            .any(|c| c.id == "s3" && c.name == "S3")
    );

    // CLI build writes the same validated JSON and honours --keywords-from filename.
    let out = root.join("built.crtalo-pack.json");
    let text = cli_text(&[
        "build".into(),
        "--svg-dir".into(),
        input.display().to_string(),
        "--id".into(),
        "cli-pack".into(),
        "--name".into(),
        "CLI pack".into(),
        "--license".into(),
        "MIT".into(),
        "--license-url".into(),
        "https://opensource.org/licenses/MIT".into(),
        "--attribution".into(),
        "Crtalo authors".into(),
        "--categories-from".into(),
        "dirs".into(),
        "--keywords-from".into(),
        "filename".into(),
        "-o".into(),
        out.display().to_string(),
    ])
    .expect("build cli");
    assert!(text.contains("built cli-pack with 3 icon(s)"), "{text}");
    let written = fs::read(&out).expect("built file");
    let (written_pack, warnings) =
        parse_and_validate(&written).unwrap_or_else(|e| panic!("written pack validates: {e}"));
    assert_eq!(written_pack.id, "cli-pack");
    assert_eq!(written_pack.license.name, "MIT");
    assert_eq!(
        written_pack.license.attribution.as_deref(),
        Some("Crtalo authors")
    );
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn pack_build_skips_bad_svgs_and_lists_them() {
    let root = temp_root("build-skip");
    let input = root.join("icons");
    fs::create_dir_all(input.join("Good")).unwrap();
    fs::write(input.join("Good/Thing_32.svg"), TINY_SVG).unwrap();
    fs::write(
        input.join("Good/external.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\"><image href=\"https://example.com/a.png\"/></svg>",
    )
    .unwrap();
    fs::write(input.join("Good/not-svg.svg"), "hello").unwrap();
    #[cfg(unix)]
    {
        let target = root.join("outside.svg");
        fs::write(&target, TINY_SVG).unwrap();
        std::os::unix::fs::symlink(&target, input.join("Good/link.svg")).unwrap();
    }

    let outcome = build_icon_pack(&BuildOptions::new(&input, "skip", "Skip")).expect("build");
    assert_eq!(outcome.pack.shapes.len(), 1);
    assert_eq!(outcome.skipped.len(), if cfg!(unix) { 3 } else { 2 });
    assert!(
        outcome
            .skipped
            .iter()
            .any(|line| line.contains("external.svg") && line.contains("refers to other files")),
        "{:?}",
        outcome.skipped
    );
    assert!(
        outcome
            .skipped
            .iter()
            .any(|line| line.contains("not-svg.svg")),
        "{:?}",
        outcome.skipped
    );
    #[cfg(unix)]
    assert!(
        outcome
            .skipped
            .iter()
            .any(|line| line.contains("link.svg") && line.contains("symbolic links")),
        "{:?}",
        outcome.skipped
    );

    let empty = root.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let err = build_icon_pack(&BuildOptions::new(&empty, "empty", "Empty")).unwrap_err();
    assert!(err.to_string().contains("no .svg files"), "{err}");
}

#[test]
fn validation_reports_bad_paths_limits_and_fields() {
    let bad_path = minimal_pack(
        "bad-path",
        json!([{
            "id": "p", "name": "P", "type": "path", "size": [10, 10],
            "parts": [{ "d": "M0 0 A 1 1 0 0 1 1 1", "paint": "outline" }]
        }]),
    );
    let err = validate_json(&bad_path).unwrap_err();
    assert!(
        err.to_string().contains("unsupported path command 'A'"),
        "{err}"
    );

    let outside = minimal_pack(
        "outside",
        json!([{
            "id": "p", "name": "P", "type": "path", "size": [10, 10],
            "parts": [{ "d": "M0 0 L1.5 0", "paint": "outline" }]
        }]),
    );
    let err = validate_json(&outside).unwrap_err();
    assert!(err.to_string().contains("outside the unit box"), "{err}");

    let bad_start = minimal_pack(
        "bad-start",
        json!([{
            "id": "p", "name": "P", "type": "path", "size": [10, 10],
            "parts": [{ "d": "L0 0 L1 1", "paint": "outline" }]
        }]),
    );
    let err = validate_json(&bad_start).unwrap_err();
    assert!(
        err.to_string().contains("first path command must be M"),
        "{err}"
    );

    let outline_order = minimal_pack(
        "order",
        json!([{
            "id": "p", "name": "P", "type": "path", "size": [10, 10],
            "parts": [
                { "d": "M0 0 L1 0", "paint": "stroke" },
                { "d": "M0 0 L1 1 Z", "paint": "outline" }
            ]
        }]),
    );
    let err = validate_json(&outline_order).unwrap_err();
    assert!(
        err.to_string()
            .contains("outline part must be the first part"),
        "{err}"
    );

    // Unknown fields, duplicate ids, ports, labels, colours and limits are refused.
    let mut extra = minimal_pack("extra", json!([path_shape("p", "P", json!([]))]));
    extra["unknown_field"] = json!(true);
    let err = validate_json(&extra).unwrap_err();
    assert!(err.to_string().contains("unknown_field"), "{err}");

    let duplicate = minimal_pack(
        "dup",
        Value::Array(vec![
            path_shape("p", "P", json!([])),
            path_shape("p", "P2", json!([])),
        ]),
    );
    let err = validate_json(&duplicate).unwrap_err();
    assert!(err.to_string().contains("duplicate shape id"), "{err}");

    let mut ports: Vec<Value> = (0..65)
        .map(|i| json!({ "name": format!("p{i}"), "at": [0.5, 0.5] }))
        .collect();
    ports[0] = json!({ "name": "dup", "at": [0.5, 0.5] });
    ports[1] = json!({ "name": "dup", "at": [0.5, 0.5] });
    let too_many_ports = minimal_pack(
        "ports",
        json!([{
            "id": "p", "name": "P", "type": "path", "size": [10, 10],
            "parts": [{ "d": "M0 0 L1 0", "paint": "outline" }],
            "ports": ports
        }]),
    );
    let err = validate_json(&too_many_ports).unwrap_err();
    assert!(err.to_string().contains("duplicate port"), "{err}");
    assert!(err.to_string().contains("the limit is 64"), "{err}");

    let bad_label = minimal_pack(
        "label",
        json!([{
            "id": "p", "name": "P", "type": "path", "size": [10, 10],
            "parts": [{ "d": "M0 0 L1 0", "paint": "outline" }],
            "label": { "at": "inside", "box": [0.8, 0.1, 0.5, 0.2] }
        }]),
    );
    let err = validate_json(&bad_label).unwrap_err();
    assert!(err.to_string().contains("label box"), "{err}");

    let bad_style = minimal_pack(
        "style",
        json!([{
            "id": "p", "name": "P", "type": "path", "size": [10, 10],
            "parts": [{ "d": "M0 0 L1 0", "paint": "outline" }],
            "style": { "fill": "$missing", "stroke": "not-a-colour", "stroke_width": 0 }
        }]),
    );
    let err = validate_json(&bad_style).unwrap_err();
    assert!(err.to_string().contains("unknown token $missing"), "{err}");
    assert!(err.to_string().contains("must be #rrggbb"), "{err}");
    assert!(err.to_string().contains("stroke_width"), "{err}");

    let mut parts: Vec<Value> = (0..65)
        .map(|_| json!({ "d": "M0 0 L1 0", "paint": "stroke" }))
        .collect();
    parts[0] = json!({ "d": "M0 0 L1 0 Z", "paint": "outline" });
    let too_many_parts = minimal_pack(
        "parts",
        json!([{
            "id": "p", "name": "P", "type": "path", "size": [10, 10],
            "parts": parts
        }]),
    );
    let err = validate_json(&too_many_parts).unwrap_err();
    assert!(err.to_string().contains("the limit is 64"), "{err}");

    let too_big_icon = minimal_pack(
        "big",
        json!([{
            "id": "i", "name": "I", "type": "icon", "size": [64, 64],
            "svg": format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{}</svg>", " ".repeat(MAX_SVG_BYTES))
        }]),
    );
    let err = validate_json(&too_big_icon).unwrap_err();
    assert!(err.to_string().contains("svg is"), "{err}");

    let no_shapes = minimal_pack("empty", json!([]));
    let err = validate_json(&no_shapes).unwrap_err();
    assert!(err.to_string().contains("no shapes"), "{err}");

    let bad_id = minimal_pack("Bad_ID", json!([path_shape("p", "P", json!([]))]));
    let err = validate_json(&bad_id).unwrap_err();
    assert!(err.to_string().contains("must match [a-z0-9-]"), "{err}");

    let unknown_category = minimal_pack(
        "cat",
        json!([{
            "id": "p", "name": "P", "category": "nope", "type": "path", "size": [10, 10],
            "parts": [{ "d": "M0 0 L1 0", "paint": "outline" }]
        }]),
    );
    let err = validate_json(&unknown_category).unwrap_err();
    assert!(err.to_string().contains("unknown category"), "{err}");
}

#[test]
fn validation_accepts_ports_presets_and_tokens() {
    let pack = json!({
        "format": "crtalo-pack/1",
        "id": "tokens",
        "name": "Tokens",
        "version": "1.2.3",
        "license": { "name": "MIT" },
        "description": "Uses pack tokens.",
        "categories": [ { "id": "core", "name": "Core" }, { "id": "unused", "name": "Unused" } ],
        "tokens": {
            "brand": "#1168bd",
            "alias": "$brand",
            "unused": "#000000"
        },
        "shapes": [
            {
                "id": "a", "name": "A", "category": "core", "type": "path", "size": [10, 10],
                "parts": [
                    { "d": "M0 0 L1 0 L1 1 Z", "paint": "outline" },
                    { "d": "m0.2 0.2 q0.1 0.1 0.2 0", "paint": "stroke", "dash": "dashed", "width": 1.5, "fill_rule": "evenodd" }
                ],
                "ports": "none",
                "style": { "fill": "$alias", "stroke": "$brand", "stroke_width": 2 },
                "default_relation": "transition"
            },
            {
                "id": "b", "name": "B", "type": "component", "size": [10, 10],
                "ports": [ { "name": "n", "at": [0.5, 0] } ]
            }
        ],
        "components": { "format": "crtalo-components", "version": 1, "masters": [], "tokens": [], "named_styles": [] }
    });
    let warnings = validate_json(&pack).expect("valid pack");
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("default_relation outside the UML pack")),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("category \"unused\" has no shapes")),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("token $unused is not used")),
        "{warnings:?}"
    );

    let mut bad_components = pack.clone();
    bad_components["components"]["version"] = json!(2);
    let err = validate_json(&bad_components).unwrap_err();
    assert!(err.to_string().contains("components.version"), "{err}");

    let mut bad_alias = pack.clone();
    bad_alias["tokens"]["alias"] = json!("$loop");
    bad_alias["tokens"]["loop"] = json!("$alias");
    let err = validate_json(&bad_alias).unwrap_err();
    assert!(err.to_string().contains("token"), "{err}");
}

#[test]
fn settings_fields_round_trip_with_picture_default() {
    let defaults = Settings::default();
    assert!(defaults.packs_disabled.is_empty());
    assert!(defaults.shape_favourites.is_empty());
    assert!(defaults.shape_recents.is_empty());
    assert_eq!(defaults.icon_look, IconLook::Picture);
    assert_eq!(
        serde_json::to_value(defaults.icon_look).unwrap(),
        json!("picture")
    );

    let settings = Settings {
        packs_disabled: vec!["aws".into()],
        shape_favourites: vec!["bpmn/gateway-exclusive".into()],
        shape_recents: vec!["flowchart/process".into()],
        icon_look: IconLook::Ink,
        ..Settings::default()
    };
    let text = serde_json::to_string(&settings).unwrap();
    let back: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(back.packs_disabled, vec!["aws"]);
    assert_eq!(back.shape_favourites, vec!["bpmn/gateway-exclusive"]);
    assert_eq!(back.shape_recents, vec!["flowchart/process"]);
    assert_eq!(back.icon_look, IconLook::Ink);
    assert_eq!(serde_json::to_value(IconLook::Ink).unwrap(), json!("ink"));

    let old: Settings = serde_json::from_str(r#"{"server":"local"}"#).unwrap();
    assert!(old.packs_disabled.is_empty());
    assert_eq!(old.icon_look, IconLook::Picture);
}

#[test]
fn validate_cli_reports_ok_warnings_and_errors() {
    let root = temp_root("cli-validate");
    let good = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/packs/test.crtalo-pack.json");
    let text = cli_text(&["validate".into(), good.display().to_string()]).expect("validates");
    assert!(
        text.contains("ok test 1.0.0: Test stencils (1 shapes"),
        "{text}"
    );

    let bad = write_source(
        &root,
        "bad.crtalo-pack.json",
        &minimal_pack(
            "bad",
            json!([{
                "id": "p", "name": "P", "type": "path", "size": [10, 10],
                "parts": [{ "d": "M0 0 L2 2", "paint": "outline" }]
            }]),
        ),
    );
    let err = cli_text(&["validate".into(), bad.display().to_string()]).unwrap_err();
    assert!(err.contains("outside the unit box"), "{err}");
}

#[test]
fn registry_cli_installs_and_removes_user_packs() {
    let root = temp_root("cli-install");
    let mut registry = Registry::load_in(&root, &Settings::default());
    let source_dir = root.join("sources");
    let file = write_source(
        &source_dir,
        "cli.crtalo-pack.json",
        &minimal_pack("cli", json!([path_shape("box", "Box", json!([]))])),
    );
    let text = registry_cli(
        &["install".into(), file.display().to_string()],
        &mut registry,
    )
    .expect("install");
    assert!(text.contains("installed cli 1.0.0"), "{text}");
    assert!(root.join("packs/cli/pack.json").is_file());
    let list = registry_cli(&["list".into()], &mut registry).expect("list");
    assert!(list.contains("cli\tPack cli"), "{list}");
    let removed = registry_cli(&["remove".into(), "cli".into()], &mut registry).expect("remove");
    assert!(removed.contains("removed cli"), "{removed}");
    let err = registry_cli(&["remove".into(), "cli".into()], &mut registry).unwrap_err();
    assert!(err.contains("no user pack"), "{err}");
}

#[test]
fn shared_scorer_keeps_palette_weights_and_empty_query() {
    let fields = [
        ("Select all", 100),
        ("history", 40),
        ("Edit", 20),
        ("edit.undo", 10),
    ];
    assert_eq!(score_text("", &fields), Some(0));
    assert_eq!(score_text("select", &fields), Some(120));
    assert_eq!(score_text("history", &fields), Some(60));
    assert_eq!(score_text("undo zzznope", &fields), None);
    assert!(score_text("slct", &fields).is_some());
}

fn bundled_uml() -> format::Pack {
    let (_, text) = BUNDLED
        .iter()
        .find(|(id, _)| *id == "uml")
        .expect("the UML pack is bundled");
    parse_and_validate(text.as_bytes())
        .expect("the UML pack validates")
        .0
}

#[test]
fn uml_pack_has_documented_shapes_categories_and_default_relations() {
    use crate::scene::Relation;
    let pack = bundled_uml();
    assert_eq!(pack.id, "uml");
    assert_eq!(
        pack.categories
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        vec!["use-case", "structure", "state", "activity"]
    );
    let expected: &[(&str, &[&str])] = &[
        (
            "use-case",
            &["actor", "use-case", "system-boundary", "collaboration"],
        ),
        (
            "structure",
            &[
                "note",
                "package",
                "component",
                "node",
                "artifact",
                "interface-lollipop",
                "required-interface",
                "port",
            ],
        ),
        (
            "state",
            &[
                "initial",
                "final",
                "state",
                "choice",
                "junction",
                "fork-join",
                "shallow-history",
                "deep-history",
                "terminate",
            ],
        ),
        (
            "activity",
            &[
                "action",
                "decision",
                "activity-fork-join",
                "object-node",
                "send-signal",
                "accept-event",
                "time-event",
                "activity-final",
                "flow-final",
            ],
        ),
    ];
    for (category, ids) in expected {
        for id in *ids {
            let shape = pack
                .shapes
                .iter()
                .find(|s| s.id == *id)
                .unwrap_or_else(|| panic!("missing UML shape {id}"));
            assert_eq!(shape.category.as_deref(), Some(*category), "{id}");
            assert_eq!(shape.kind, ShapeType::Path, "{id}");
            let ports: Vec<String> = shape.ports.list().into_iter().map(|p| p.name).collect();
            for required in ["n", "e", "s", "w", "c"] {
                assert!(
                    ports.iter().any(|p| p == required),
                    "{id} has no {required} port: {ports:?}"
                );
            }
            if id.starts_with("fork-join") || *id == "activity-fork-join" {
                for p in ["p1", "p2", "p3", "p4", "p5"] {
                    assert!(ports.iter().any(|port| port == p), "{id} has no {p}");
                }
            }
            let relation = shape
                .default_relation
                .as_deref()
                .unwrap_or_else(|| panic!("{id} has no default_relation"));
            let relation = Relation::parse(&relation.to_lowercase())
                .unwrap_or_else(|| panic!("{id} has unknown relation {relation}"));
            let wanted = match *id {
                "actor" | "use-case" | "system-boundary" | "collaboration" | "package"
                | "component" | "node" | "artifact" | "port" => Relation::Association,
                "note" | "required-interface" => Relation::Dependency,
                "interface-lollipop" => Relation::Realization,
                _ => Relation::Transition,
            };
            assert_eq!(relation, wanted, "{id}");
            assert!(!crate::uml::relation::title(relation).is_empty());
        }
    }
    assert_eq!(pack.shapes.len(), 30);
    assert_eq!(
        crate::packs::default_relation("uml", "actor"),
        Some(Relation::Association)
    );
    assert_eq!(
        crate::packs::default_relation("uml", "state"),
        Some(Relation::Transition)
    );
    assert_eq!(
        crate::packs::default_relation("uml", "send-signal"),
        Some(Relation::Transition)
    );
    assert_eq!(crate::packs::default_relation("uml", "missing"), None);
    assert_eq!(
        crate::packs::default_relation("test", "exclusive-gateway"),
        None
    );
}

#[test]
fn bundled_shapes_have_ports_and_inside_labels_within_the_outline() {
    use crate::geometry::Point;
    for (id, text) in BUNDLED {
        let (pack, _) =
            parse_and_validate(text.as_bytes()).unwrap_or_else(|e| panic!("bundled {id}: {e}"));
        for shape in &pack.shapes {
            if shape.kind != ShapeType::Path {
                continue;
            }
            if shape.ports != format::PackPorts::Preset(PortsPreset::None) {
                assert!(
                    !shape.ports.list().is_empty(),
                    "{id}/{} has no ports",
                    shape.id
                );
            }
            if shape.label.at != LabelAt::Inside {
                continue;
            }
            let e = crate::shape::element(
                "probe",
                0.0,
                0.0,
                shape.size[0],
                shape.size[1],
                crate::shape::from_pack_shape(&pack.id, &pack.version, shape),
            );
            // A shape with no outline part uses its box as the outline; validation already
            // keeps its label box within 0..1.
            let Some((rings, rule)) = crate::shape::outline_rings(&e) else {
                continue;
            };
            let [x, y, w, h] = shape.label.label_box.unwrap_or([0.0, 0.0, 1.0, 1.0]);
            let samples: [Point; 5] = [
                [x * e.w, y * e.h],
                [(x + w) * e.w, y * e.h],
                [x * e.w, (y + h) * e.h],
                [(x + w) * e.w, (y + h) * e.h],
                [(x + w / 2.0) * e.w, (y + h / 2.0) * e.h],
            ];
            for p in samples {
                let winding: i32 = rings
                    .iter()
                    .map(|ring| crate::geometry::winding(p, ring))
                    .sum();
                let inside = match rule {
                    super::format::FillRule::NonZero => winding != 0,
                    super::format::FillRule::EvenOdd => winding % 2 != 0,
                };
                assert!(
                    inside,
                    "{}/{} label point {p:?} is outside its outline",
                    id, shape.id
                );
            }
        }
    }
}

#[test]
fn uml_shapes_expand_into_strokes_at_every_hand() {
    use crate::scene::{Brush, Hand, StencilRef};
    let pack = bundled_uml();
    let hands = [
        Hand::Clean,
        Hand::Careful,
        Hand::Sketch,
        Hand::Loose,
        Hand::Mine,
    ];
    for shape in &pack.shapes {
        let mut e = crate::shape::element(
            &format!("uml-{}", shape.id),
            10.0,
            20.0,
            shape.size[0],
            shape.size[1],
            crate::shape::from_pack_shape(&pack.id, &pack.version, shape),
        );
        let style = shape.style.clone().unwrap_or_default();
        e.style.fill = style.fill;
        e.style.stroke = style.stroke;
        e.style.stroke_width = style.stroke_width;
        e.style.fill_style = crate::scene::FillStyle::Solid;
        e.label = Some(shape.name.clone());
        e.brush = Some(Brush::Ink);
        e.stencil = Some(StencilRef {
            pack: pack.id.clone(),
            id: shape.id.clone(),
            version: pack.version.clone(),
        });
        for hand in hands {
            e.hand = Some(hand);
            let children = crate::shape::expand(&e)
                .unwrap_or_else(|err| panic!("{}/{} at {hand:?}: {}", pack.id, shape.id, err));
            let freehands: Vec<_> = children.iter().filter(|c| c.kind == "freehand").collect();
            assert_eq!(
                freehands.len(),
                shape.parts.len(),
                "{}/{} at {hand:?}",
                pack.id,
                shape.id
            );
            let mut points = 0usize;
            for child in &freehands {
                let d = child.d.as_deref().expect("a shape part has a path");
                let rings = crate::geometry::svg_path(d);
                assert!(!rings.is_empty(), "{}/{} part is empty", pack.id, shape.id);
                points += rings.iter().map(Vec::len).sum::<usize>();
            }
            assert!(points > 1, "{}/{} is blank at {hand:?}", pack.id, shape.id);
            if shape.label.at != LabelAt::None {
                assert!(
                    children.iter().any(
                        |c| c.kind == "text" && c.label.as_deref() == Some(shape.name.as_str())
                    ),
                    "{}/{} has no label at {hand:?}",
                    pack.id,
                    shape.id
                );
            }
        }
    }
}

#[test]
fn uml_pack_is_bundled_and_searchable() {
    let root = temp_root("uml-search");
    let registry = Registry::load_in(&root, &Settings::default());
    let (pack, shape) = registry.shape("uml", "state").expect("bundled UML state");
    assert_eq!(pack.meta.name, "UML");
    assert_eq!(pack.source, PackSource::Bundled);
    assert_eq!(shape.default_relation.as_deref(), Some("transition"));
    let hits = registry.search("hourglass", &Filter::all(), 10);
    assert!(
        hits.iter()
            .any(|(p, s, _)| p.meta.id == "uml" && s.id == "time-event"),
        "search hourglass -> {hits:?}"
    );
    let actors = registry.search("actor", &Filter::all(), 10);
    assert!(
        actors
            .iter()
            .any(|(p, s, _)| p.meta.id == "uml" && s.id == "actor"),
        "search actor -> {actors:?}"
    );
}

#[test]
fn kubernetes_pack_is_bundled_and_searchable() {
    let root = temp_root("k8s-search");
    let registry = Registry::load_in(&root, &Settings::default());
    let (pack, shape) = registry
        .shape("kubernetes", "pod")
        .expect("bundled Kubernetes pod");
    assert_eq!(pack.meta.name, "Kubernetes");
    assert_eq!(pack.source, PackSource::Bundled);
    assert_eq!(
        pack.meta.tokens.get("k8s").map(String::as_str),
        Some("#dcebfa")
    );
    assert_eq!(shape.ports.list().len(), 4);
    assert_eq!(shape.style.as_ref().map(|s| s.fill.as_str()), Some("$k8s"));
    let only = Filter::pack("kubernetes");
    let cron = registry.search("cronjob", &only, 10);
    assert!(
        cron.iter()
            .any(|(p, s, _)| p.meta.id == "kubernetes" && s.id == "cron-job"),
        "search cronjob -> {cron:?}"
    );
    let storage = registry.search("autoscaler", &only, 10);
    assert!(
        storage
            .iter()
            .any(|(p, s, _)| p.meta.id == "kubernetes" && s.id == "hpa"),
        "search autoscaler -> {storage:?}"
    );
    let frames = registry.search("namespace", &only, 10);
    assert!(
        frames
            .iter()
            .any(|(p, s, _)| p.meta.id == "kubernetes" && s.id == "namespace"),
        "search namespace -> {frames:?}"
    );
}

#[test]
fn aws_pack_is_bundled_and_searchable() {
    let root = temp_root("aws-search");
    let registry = Registry::load_in(&root, &Settings::default());
    let (pack, shape) = registry.shape("aws", "s3").expect("bundled AWS s3");
    assert_eq!(pack.meta.name, "AWS");
    assert_eq!(pack.source, PackSource::Bundled);
    assert_eq!(
        pack.meta.tokens.get("aws").map(String::as_str),
        Some("#fbe4cc")
    );
    assert_eq!(shape.ports.list().len(), 4);
    assert_eq!(shape.style.as_ref().map(|s| s.fill.as_str()), Some("$aws"));
    let only = Filter::pack("aws");
    let queue = registry.search("queue", &only, 10);
    assert!(
        queue
            .iter()
            .any(|(p, s, _)| p.meta.id == "aws" && s.id == "sqs"),
        "search queue -> {queue:?}"
    );
    let buckets = registry.search("bucket", &only, 10);
    assert!(
        buckets
            .iter()
            .any(|(p, s, _)| p.meta.id == "aws" && s.id == "s3"),
        "search bucket -> {buckets:?}"
    );
    let functions = registry.search("serverless", &only, 10);
    assert!(
        functions
            .iter()
            .any(|(p, s, _)| p.meta.id == "aws" && (s.id == "lambda" || s.id == "fargate")),
        "search serverless -> {functions:?}"
    );
    let frames = registry.search("vpc", &only, 10);
    assert!(
        frames
            .iter()
            .any(|(p, s, _)| p.meta.id == "aws" && s.id == "vpc"),
        "search vpc -> {frames:?}"
    );
    let (_, vpc) = registry.shape("aws", "vpc").expect("bundled AWS VPC frame");
    assert_eq!(vpc.label.at, LabelAt::Inside);
    assert!(
        vpc.label.label_box.is_some(),
        "VPC frame has an inside label box"
    );
}

#[test]
fn azure_pack_is_bundled_and_searchable() {
    let root = temp_root("azure-search");
    let registry = Registry::load_in(&root, &Settings::default());
    let (pack, shape) = registry
        .shape("azure", "blob-storage")
        .expect("bundled Azure blob storage");
    assert_eq!(pack.meta.name, "Azure");
    assert_eq!(pack.source, PackSource::Bundled);
    assert_eq!(
        pack.meta.tokens.get("azure").map(String::as_str),
        Some("#d5eff4")
    );
    assert_eq!(shape.ports.list().len(), 4);
    assert_eq!(
        shape.style.as_ref().map(|s| s.fill.as_str()),
        Some("$azure")
    );
    let only = Filter::pack("azure");
    let queue = registry.search("queue", &only, 10);
    assert!(
        queue
            .iter()
            .any(|(p, s, _)| p.meta.id == "azure" && s.id == "service-bus"),
        "search queue -> {queue:?}"
    );
    let buckets = registry.search("bucket", &only, 10);
    assert!(
        buckets
            .iter()
            .any(|(p, s, _)| p.meta.id == "azure" && s.id == "blob-storage"),
        "search bucket -> {buckets:?}"
    );
    let functions = registry.search("serverless", &only, 10);
    assert!(
        functions.iter().any(|(p, s, _)| {
            p.meta.id == "azure" && (s.id == "functions" || s.id == "container-apps")
        }),
        "search serverless -> {functions:?}"
    );
    let frames = registry.search("virtual network", &only, 10);
    assert!(
        frames
            .iter()
            .any(|(p, s, _)| p.meta.id == "azure" && s.id == "vnet"),
        "search virtual network -> {frames:?}"
    );
}

#[test]
fn azure_services_have_distinct_glyphs() {
    let root = temp_root("azure-glyphs");
    let registry = Registry::load_in(&root, &Settings::default());
    let (_, pack) = registry
        .packs
        .iter()
        .find(|loaded| loaded.meta.id == "azure")
        .map(|loaded| (&loaded.meta, loaded))
        .expect("bundled Azure pack");
    let mut seen: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
    let frames = ["subscription", "resource-group", "region", "vnet", "subnet"];
    for shape in &pack.shapes {
        let outline = shape.parts.first().expect("first part");
        // Every glyph after the badge/frame outline must be unique to its service.
        let glyph: String = shape
            .parts
            .iter()
            .skip(1)
            .map(|part| part.d.as_str())
            .collect::<Vec<_>>()
            .join("|");
        assert!(!glyph.is_empty(), "azure/{} has no glyph parts", shape.id);
        assert!(
            seen.insert(glyph.clone(), shape.id.as_str()).is_none(),
            "azure/{} reuses the glyph of {}",
            shape.id,
            seen[&glyph]
        );
        if frames.contains(&shape.id.as_str()) {
            assert_eq!(
                outline.paint,
                Paint::Fill,
                "azure/{} frame starts with its tinted fill",
                shape.id
            );
        } else {
            assert_eq!(
                outline.paint,
                Paint::Outline,
                "azure/{} starts with its badge outline",
                shape.id
            );
        }
    }
    assert_eq!(pack.shapes.len(), 40, "Azure pack shape count");
    let (_, frame) = registry
        .shape("azure", "subscription")
        .expect("Azure subscription frame");
    assert_eq!(frame.label.at, LabelAt::Inside);
    assert!(frame.label.label_box.is_some());
}

#[test]
fn gcp_pack_is_bundled_and_searchable() {
    let root = temp_root("gcp-search");
    let registry = Registry::load_in(&root, &Settings::default());
    let (pack, shape) = registry
        .shape("gcp", "cloud-storage")
        .expect("bundled GCP cloud storage");
    assert_eq!(pack.meta.name, "GCP");
    assert_eq!(pack.source, PackSource::Bundled);
    assert_eq!(
        pack.meta.tokens.get("gcp").map(String::as_str),
        Some("#d9f1e6")
    );
    assert_eq!(shape.ports.list().len(), 4);
    assert_eq!(shape.style.as_ref().map(|s| s.fill.as_str()), Some("$gcp"));
    let only = Filter::pack("gcp");
    let queue = registry.search("queue", &only, 10);
    assert!(
        queue
            .iter()
            .any(|(p, s, _)| p.meta.id == "gcp" && s.id == "pub-sub"),
        "search queue -> {queue:?}"
    );
    let buckets = registry.search("bucket", &only, 10);
    assert!(
        buckets
            .iter()
            .any(|(p, s, _)| p.meta.id == "gcp" && s.id == "cloud-storage"),
        "search bucket -> {buckets:?}"
    );
    let functions = registry.search("serverless", &only, 10);
    assert!(
        functions.iter().any(|(p, s, _)| {
            p.meta.id == "gcp" && (s.id == "cloud-functions" || s.id == "cloud-run")
        }),
        "search serverless -> {functions:?}"
    );
    let frames = registry.search("virtual network", &only, 10);
    assert!(
        frames
            .iter()
            .any(|(p, s, _)| p.meta.id == "gcp" && s.id == "vpc"),
        "search virtual network -> {frames:?}"
    );
    let warehouses = registry.search("warehouse", &only, 10);
    assert!(
        warehouses
            .iter()
            .any(|(p, s, _)| p.meta.id == "gcp" && s.id == "bigquery"),
        "search warehouse -> {warehouses:?}"
    );
    let k8s = registry.search("kubernetes", &only, 10);
    assert!(
        k8s.iter()
            .any(|(p, s, _)| p.meta.id == "gcp" && s.id == "gke"),
        "search kubernetes -> {k8s:?}"
    );
}

#[test]
fn gcp_services_have_distinct_glyphs() {
    let root = temp_root("gcp-glyphs");
    let registry = Registry::load_in(&root, &Settings::default());
    let (_, pack) = registry
        .packs
        .iter()
        .find(|loaded| loaded.meta.id == "gcp")
        .map(|loaded| (&loaded.meta, loaded))
        .expect("bundled GCP pack");
    let mut seen: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
    let frames = ["organization", "project", "region", "zone", "vpc"];
    let services = [
        "compute-engine",
        "managed-instance-groups",
        "cloud-functions",
        "app-engine",
        "gke",
        "cloud-run",
        "cloud-storage",
        "persistent-disk",
        "filestore",
        "cloud-sql",
        "spanner",
        "firestore",
        "bigtable",
        "memorystore",
        "pub-sub",
        "eventarc",
        "workflows",
        "api-gateway",
        "apigee",
        "cloud-cdn",
        "cloud-dns",
        "cloud-load-balancing",
        "cloud-nat",
        "cloud-vpn",
        "interconnect",
        "iam",
        "secret-manager",
        "kms",
        "cloud-monitoring",
        "cloud-logging",
        "cloud-armor",
        "bigquery",
        "dataflow",
        "dataproc",
        "vertex-ai",
    ];
    let ids: std::collections::HashSet<&str> =
        pack.shapes.iter().map(|shape| shape.id.as_str()).collect();
    for expected in frames.iter().chain(services.iter()) {
        assert!(ids.contains(expected), "GCP pack is missing {expected}");
    }
    for shape in &pack.shapes {
        let outline = shape.parts.first().expect("first part");
        // Every glyph after the badge/frame outline must be unique to its service.
        let glyph: String = shape
            .parts
            .iter()
            .skip(1)
            .map(|part| part.d.as_str())
            .collect::<Vec<_>>()
            .join("|");
        assert!(!glyph.is_empty(), "gcp/{} has no glyph parts", shape.id);
        assert!(
            seen.insert(glyph.clone(), shape.id.as_str()).is_none(),
            "gcp/{} reuses the glyph of {}",
            shape.id,
            seen[&glyph]
        );
        if frames.contains(&shape.id.as_str()) {
            assert_eq!(
                outline.paint,
                Paint::Fill,
                "gcp/{} frame starts with its tinted fill",
                shape.id
            );
            assert_eq!(shape.label.at, LabelAt::Inside, "gcp/{}", shape.id);
            assert!(
                shape.label.label_box.is_some(),
                "gcp/{} frame has an inside label box",
                shape.id
            );
        } else {
            assert_eq!(
                outline.paint,
                Paint::Outline,
                "gcp/{} starts with its badge outline",
                shape.id
            );
        }
    }
    assert_eq!(pack.shapes.len(), 40, "GCP pack shape count");
}
