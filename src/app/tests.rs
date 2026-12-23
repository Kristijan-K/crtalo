use super::document::*;
use super::*;
use crate::ai::Event;
use crate::persistence::{self, Event as SaveEvent};
use crate::view;
use rune::{Env, Key, KeyEvent, Mods, Runtime, WheelEvent};

pub(crate) fn state() -> AppState {
    // Embedded images go to a folder of this test's own, never to the user's data directory.
    crate::assets::EMBEDDED_FOLDER.with(|f| {
        f.borrow_mut().get_or_insert_with(|| {
            std::env::temp_dir().join(format!(
                "crtalo-test-embedded-{}",
                uuid::Uuid::new_v4().simple()
            ))
        });
    });
    let (tx, rx) = mpsc::channel();
    AppState {
        updates: crate::app::updates::UpdateState::offline(),
        share_links: crate::app::share_links::fake::quiet(),
        store: Store::new(super::document::new_drawing()).unwrap(),
        camera: crate::camera::InteractiveCamera::new(),
        tiles: crate::render::tiles::TileSource::new(),
        overview_tiles: crate::render::tiles::TileSource::new(),
        dot_grid: std::cell::RefCell::new(crate::render::tiles::DotGrid::new()),
        display_scale: Cell::new(1.0),
        selected: Vec::new(),
        region: None,
        tool: Tool::Select,
        defaults: Box::default(),
        modal: Modal::None,
        insert_options: None,
        prompt: TextEdit::new(""),
        edit: TextEdit::new(""),
        edit_id: None,
        edit_connector_label: None,
        connector_label_edits: Box::default(),
        timeline_edit: timeline::TimelineEditor::default(),
        chart_edit: chart::ChartEditor::default(),
        table_edit: table::TableEditor::default(),
        diagram: super::diagram::DiagramUi::default(),
        uml: super::uml::UmlUi::default(),
        link_ui: Box::new(super::links::LinkUi::default()),
        layoutui: super::layoutui::LayoutUi::default(),
        draft_text: None,
        popover: None,
        context_menu: None,
        recent_colors: Vec::new(),
        palette_set: 0,
        stroke_hex: std::cell::RefCell::new(TextEdit::new("")),
        fill_hex: std::cell::RefCell::new(TextEdit::new("")),
        flow_hex: std::cell::RefCell::new(TextEdit::new("")),
        style_drag: None,
        renaming: None,
        layers_panel: false,
        inspect: Default::default(),
        minimap_visible: None,
        minimap_dragging: false,
        minimap_shown_last_view: Cell::new(false),
        scenes_layer: false,
        scene_suggestions: None,
        presentation_preview: None,
        presentation_motion: None,
        scene_notes_edit: None,
        scene_flows_for: None,
        narration_edits: Box::new(crate::app::scene_edit::NarrationEdits::new()),
        voice_ui: Box::new(crate::app::voice_ui::VoiceUi::new()),
        style_more: false,
        paste_intent: PasteIntent::default(),
        paste_seq: 0,
        copied: Vec::new(),
        paste_choice: None,
        paste_as_menu: None,
        mine_hand: None,
        stamp_dir: None,
        stamps: Vec::new(),
        stamp_name: TextEdit::new(""),
        stamp_target: None,
        stamp_colour: None,
        stamp_hex: std::cell::RefCell::new(rune::TextEdit::new("")),
        stamp_palette_target: None,
        stamp_palette_edit: Vec::new(),
        components_panel: Default::default(),
        shapes_panel: Default::default(),
        shapes_registry: std::cell::RefCell::new(None),
        hand_path: None,
        calibration: super::hand::Calibration::default(),
        image_tool: annotate::ImageTool::default(),
        obscure_strength: annotate::DEFAULT_OBSCURE_STRENGTH,
        svg_colour: None,
        svg_hex: std::cell::RefCell::new(rune::TextEdit::new("")),
        svg_source: std::cell::RefCell::default(),
        tutorials: tutorial_state::TutorialState::default(),
        setup: setup::SetupGuide::default(),
        settings_model: TextEdit::new(""),
        settings_server: TextEdit::new(""),
        settings_agent: crate::agents::Agent::OpenCode,
        setup_agents_found: Vec::new(),
        model_picker_open: false,
        model_search: TextEdit::new(""),
        models: Vec::new(),
        default_model: None,
        model_message: String::new(),
        settings: Settings::default(),
        ai_panel: AiPanel::default(),
        automation: AutomationState::default(),
        live: None,
        replay_bar: None,
        export: ExportState::default(),
        files: None,
        recents: Default::default(),
        recents_path: None,
        projects: Default::default(),
        projects_path: None,
        projects_panel: crate::app::projects::ProjectsPanel::default(),
        projects_scan_started: false,
        menu_previews: Vec::new(),
        menu_thumbs: None,
        menu_thumbs_seen: 0,
        quick_start_previews: Vec::new(),
        quick_start_thumbs: None,
        quick_start_thumbs_seen: 0,
        quick_start_preview_sig: None,
        quick_start_thumb_cancel: None,
        quick_start_last_stat: None,
        settings_section: 0,
        settings_theme_open: false,
        settings_theme_search: TextEdit::new(""),
        slideshow: None,
        presentation_intro: None,
        presentation_intro_cache: std::collections::HashMap::new(),
        presentation_frame: None,
        presentation_stage_from_doc: None,
        stage_live: crate::app::present::StageLive::new(),
        versions: Default::default(),
        changes: Default::default(),
        recovery: Default::default(),
        guide: guide::Guide::default(),
        help: super::help::HelpState::default(),
        command_palette: super::command_palette::CommandPaletteState::default(),
        style_bar: super::style_ui::StyleBarState::default(),
        template_bar: super::template_ui::TemplateBarState::default(),
        user_templates: Vec::new(),
        template_dir: None,
        quick_start_dismissed: false,
        cursor: None,
        canvas_size: [1200.0, 800.0],
        status: String::new(),
        error: None,
        saving: false,
        file: None,
        snapshot_only: true,
        canvas_only: false,
        headless: Headless::default(),
        assets: Assets::untitled(),
        dark: Cell::new(false),
        system_dark: Cell::new(false),
        last_zoom: Cell::new(1.0),
        full_screen: Cell::new(false),
        themes: crate::themes::Themes::load(
            crate::themes::Roots::none(),
            crate::themes::ThemeChoice::System,
        ),
        theme_checked: None,
        chrome: std::cell::RefCell::new(Vec::new()),
        replay: None,
        client: None,
        jobs: Vec::new(),
        claims: crate::claims::Claims::default(),
        preview: None,
        pending_commits: Vec::new(),
        preview_revision: None,
        md_scroll: HashMap::new(),
        spinner: 0,
        waker: std::sync::Arc::new(std::sync::Mutex::new(None)),
        doc_import: crate::app::doc_import::DocImport::new(std::sync::Arc::new(
            std::sync::Mutex::new(None),
        )),
        gesture: None,
        suppress_pointer_drag: false,
        hold_preview_ready: false,
        space_held: false,
        space_pan: None,
        file_viewport: Viewport::default(),
        fits_opened_drawings: false,
        fit_pending: false,
        pending_connector: None,
        armed_stencil: None,
        snap_guides: Vec::new(),
        laser_trail: Vec::new(),
        flow: Box::default(),
        images: Default::default(),
        images_open: false,
        image_thumbs: Default::default(),
        saved_revision: 0,
        lease: None,
        lease_notice: None,
        lease_checked: None,
        lease_path_checked: None,
        workspace_leases: crate::app::workspace_leases::WorkspaceLeases::in_root(
            std::env::temp_dir().join(format!(
                "crtalo-test-leases-{}",
                uuid::Uuid::new_v4().simple()
            )),
        ),
        persistence: None,
        collab: Default::default(),
        merge: None,
        merge_notice: None,
        drop_path: None,
        tx,
        rx,
    }
}

/// Starts a running AI job for `session` over the whole drawing, as a submit would leave it, so a
/// test can send it events. Returns its claim.
fn start_job_for(s: &mut AppState, session: &str) -> u64 {
    start_job_in(s, session, crate::claims::Area::Whole)
}

/// Starts a running AI job for `session` over `area`, holding its claim.
pub(crate) fn start_job_in(s: &mut AppState, session: &str, area: crate::claims::Area) -> u64 {
    use crate::claims::Holder;
    let claim = s
        .claims
        .request(
            &s.store.document,
            Holder::Run {
                session: session.to_owned(),
            },
            area.clone(),
            "test",
            true,
        )
        .expect("a queued claim is always taken");
    let mut job = super::jobs::Job::new(
        claim,
        super::jobs::JobHolder::Run,
        ai::Mode::Draw,
        "test".to_owned(),
        area,
    );
    job.session = Some(session.to_owned());
    job.base = Some(s.store.document.clone());
    job.state = super::jobs::JobState::Running;
    job.started = Some(Instant::now());
    s.jobs.push(job);
    claim
}

/// The session of the newest job still working, as the old single-run field showed it.
fn active_of(s: &AppState) -> Option<&str> {
    s.jobs
        .iter()
        .rev()
        .find(|j| j.working())
        .and_then(|j| j.session.as_deref())
}

#[test]
fn architecture_editor_insert_edit_and_undo() {
    let mut s = state();
    s.insert_lanes(crate::scene::LaneOrientation::Horizontal, 3);
    assert_eq!(s.store.document.elements.len(), 3);
    assert!(s.store.document.elements.iter().all(|e| e.kind == "lane"));
    s.undo(false);
    assert!(
        s.store.document.elements.is_empty(),
        "three lanes are one undo step"
    );
    s.insert("database");
    assert_eq!(s.store.document.elements[0].kind, "database");
    s.insert_erd();
    let id = s.selected[0].clone();
    let initial = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == id)
        .unwrap();
    assert_eq!(initial.table.as_ref().unwrap().rows[0][0], "Entity");
    s.edit_id = Some(id.clone());
    s.edit = TextEdit::new("Accounts\n#2 name | text | \n#1 id | uuid | PK");
    s.modal = Modal::Text;
    s.finish_text(false);
    let table = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == id)
        .unwrap()
        .table
        .as_ref()
        .unwrap();
    assert_eq!(table.rows[0][0], "Accounts");
    assert_eq!(table.rows[1][0], "name");
    s.undo(false);
    assert_eq!(
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .table
            .as_ref()
            .unwrap()
            .rows[0][0],
        "Entity"
    );
}

#[test]
fn erd_editor_keeps_text_open_when_a_replacement_would_remove_a_bound_field() {
    use crate::scene::{Anchor, Bindings};
    let mut s = state();
    s.insert_erd();
    let id = s.selected[0].clone();
    let mut target = rect_at("target", 800.0, 300.0);
    target.id = "target".into();
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    arrow.id = "rel".into();
    arrow.bindings = Some(Bindings {
        start_id: Some(id.clone()),
        start_anchor: Some(Anchor::Row(1)),
        end_id: Some("target".into()),
        ..Default::default()
    });
    s.store.document.elements.extend([target, arrow]);
    let before = s.store.document.clone();
    s.edit_id = Some(id.clone());
    s.edit = TextEdit::new("Entity\n+ unrelated | text | FK\n#2 name | text |");
    s.modal = Modal::Text;
    s.finish_text(false);
    assert!(s.modal == Modal::Text);
    assert!(s.error.as_deref().unwrap_or("").contains("relationship"));
    assert!(s.edit.text.contains("unrelated"));
    assert_eq!(s.store.document, before);
    s.edit = TextEdit::new("Entity\n#2 renamed_name | text |\n#1 renamed_id | uuid | PK");
    s.finish_text(false);
    assert!(s.modal == Modal::None);
    assert!(s.error.is_none());
    assert_eq!(
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == "rel")
            .unwrap()
            .bindings
            .as_ref()
            .unwrap()
            .start_anchor,
        Some(Anchor::Row(2))
    );
}

#[test]
fn architecture_drag_adopts_a_shape_and_lane_drag_carries_it() {
    let mut s = state();
    let mut lane = crate::architecture::lane(
        550.0,
        375.0,
        crate::scene::LaneOrientation::Horizontal,
        "Team",
    );
    lane.id = "lane".into();
    s.store.document.elements.push(lane);
    s.store
        .document
        .elements
        .push(rect_at("node", 300.0, 160.0));
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 210.0);
    rt.pointer_move(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    let node = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "node")
        .unwrap();
    assert_eq!(node.parent.as_deref(), Some("lane"));
    let node_x = node.x;
    let lane_x = rt.state.store.document.elements[0].x;
    rt.pointer_down(lane_x + 40.0, 375.0);
    rt.pointer_move(lane_x + 140.0, 375.0);
    rt.pointer_up(lane_x + 140.0, 375.0);
    rt.frame(0.04);
    let lane = &rt.state.store.document.elements[0];
    let node = &rt.state.store.document.elements[1];
    assert!((lane.x - lane_x).abs() > 20.0);
    assert!((node.x - node_x - (lane.x - lane_x)).abs() < 0.01);
}

#[test]
fn dragging_an_arrow_from_an_erd_field_binds_its_row() {
    let mut s = state();
    let fields = vec![crate::architecture::Field {
        id: "key".into(),
        name: "id".into(),
        field_type: "uuid".into(),
        key: "PK".into(),
    }];
    let mut table = crate::architecture::erd("Users", &fields, 430.0, 350.0).unwrap();
    table.id = "table".into();
    let layout = crate::geometry::table_layout(&table).unwrap();
    let row_y = (layout.rows[1] + layout.rows[2]) / 2.0;
    let row_x = table.x + table.w - 8.0;
    s.store.document.elements.push(table);
    s.store
        .document
        .elements
        .push(rect_at("target", 760.0, 300.0));
    s.tool = Tool::Arrow;
    let mut rt = rt_for(s);
    rt.pointer_down(row_x, row_y);
    rt.pointer_move(780.0, 350.0);
    rt.pointer_up(780.0, 350.0);
    rt.frame(0.02);
    let arrow = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.kind == "arrow")
        .unwrap();
    let b = arrow.bindings.as_ref().unwrap();
    assert_eq!(b.start_id.as_deref(), Some("table"));
    assert_eq!(b.start_anchor, Some(crate::scene::Anchor::Row(1)));
    assert_eq!(b.end_id.as_deref(), Some("target"));
}

fn key(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

fn on_screen(rt: &Runtime<AppState>, key: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
}

fn rect_on_screen(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is not on screen"))
        .rect
}

fn test_directory(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("crtalo-{name}-{}", uuid::Uuid::new_v4().simple()))
}

fn visible_files(directory: &std::path::Path) -> usize {
    std::fs::read_dir(directory)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .count()
}

#[test]
fn startup_is_blank_unless_a_document_was_explicitly_requested() {
    let (document, file, error) = startup_document(None);
    assert_eq!(document, new_drawing());
    assert!(file.is_none() && error.is_none());

    let dir = test_directory("startup");
    let path = dir.join("existing.json");
    let mut existing = Document::default();
    existing.elements.push(Element::new("rect", 100.0, 100.0));
    persistence::create_new(&path, &existing).unwrap().unwrap();
    let (loaded, file, error) = startup_document(Some(path.clone()));
    // A drawing from an older build opens as one that embeds its images, which is not an edit.
    assert_eq!(
        loaded,
        Document {
            embed_assets: true,
            ..existing
        }
    );
    assert_eq!(file.unwrap().0, path);
    assert!(error.is_none());
    let (blank, file, error) = startup_document(Some(dir.join("missing.json")));
    assert_eq!(blank, new_drawing());
    assert!(file.is_none() && error.is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn default_save_uses_date_and_unique_index_then_autosaves() {
    let dir = test_directory("default-save");
    std::fs::create_dir_all(&dir).unwrap();
    let existing = dir.join("2026-12-03-1.rune-canvas.json");
    std::fs::write(&existing, b"unrelated file").unwrap();
    let mut s = state();
    s.insert("rect");
    assert!(s.file.is_none() && s.persistence.is_none());
    assert_eq!(s.status, UNSAVED_STATUS);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

    s.save_default_in(&dir, "2026-12-03").unwrap();
    let first = dir.join("2026-12-03-2.rune-canvas.json");
    assert_eq!(s.file.as_ref(), Some(&first));
    assert_eq!(persistence::load(&first).unwrap().0, s.store.document);
    assert_eq!(std::fs::read(&existing).unwrap(), b"unrelated file");

    s.insert("ellipse");
    s.persistence.as_ref().unwrap().flush().unwrap();
    assert_eq!(persistence::load(&first).unwrap().0, s.store.document);
    s.save_current().unwrap();
    assert_eq!(s.file.as_ref(), Some(&first));
    assert_eq!(visible_files(&dir), 2);

    let mut other = state();
    other.save_default_in(&dir, "2026-12-03").unwrap();
    assert_eq!(other.file, Some(dir.join("2026-12-03-3.rune-canvas.json")));
    drop(other);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_first_save_stays_unsaved_and_never_activates_autosave() {
    let dir = test_directory("failed-save");
    std::fs::create_dir_all(&dir).unwrap();
    let not_a_directory = dir.join("file");
    std::fs::write(&not_a_directory, b"keep me").unwrap();
    let mut s = state();
    s.insert("rect");
    assert!(s.save_default_in(&not_a_directory, "2026-12-03").is_err());
    assert!(s.file.is_none() && s.persistence.is_none());
    assert_eq!(std::fs::read(&not_a_directory).unwrap(), b"keep me");
    close(&mut s, &mut Tx::default());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_as_preserves_original_and_switches_autosave_only_on_success() {
    let dir = test_directory("save-as");
    let first = dir.join("first.json");
    let second = dir.join("second.json");
    let occupied = dir.join("occupied.json");
    let mut s = state();
    s.insert("rect");
    s.save_named(first.clone()).unwrap();
    let before = persistence::load(&first).unwrap().0;
    std::fs::write(&occupied, b"keep me").unwrap();
    assert!(s.save_named(occupied.clone()).is_err());
    assert_eq!(s.file.as_ref(), Some(&first));
    assert_eq!(std::fs::read(&occupied).unwrap(), b"keep me");

    s.save_named(second.clone()).unwrap();
    s.insert("ellipse");
    s.persistence.as_ref().unwrap().flush().unwrap();
    assert_eq!(persistence::load(&first).unwrap().0, before);
    assert_eq!(persistence::load(&second).unwrap().0, s.store.document);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_as_recovers_from_an_external_conflict() {
    let dir = test_directory("save-conflict");
    let original = dir.join("original.json");
    let copy = dir.join("copy.json");
    let mut s = state();
    s.insert("rect");
    s.save_named(original.clone()).unwrap();
    let mut external = Document::default();
    external.meta.title = "External".into();
    std::fs::write(&original, serde_json::to_vec(&external).unwrap()).unwrap();
    s.insert("ellipse");
    assert!(s.save_current().is_err());
    s.save_named(copy.clone()).unwrap();
    assert_eq!(persistence::load(&original).unwrap().0, external);
    assert_eq!(persistence::load(&copy).unwrap().0, s.store.document);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn newly_saved_file_tracks_the_current_revision_for_external_changes() {
    let dir = test_directory("external-revision");
    let path = dir.join("drawing.json");
    let mut s = state();
    s.insert("rect");
    s.insert("ellipse");
    s.save_named(path.clone()).unwrap();
    let mut external = s.store.document.clone();
    external.meta.title = "External".into();
    std::fs::write(&path, serde_json::to_vec(&external).unwrap()).unwrap();
    assert!(matches!(
        s.persistence
            .as_ref()
            .unwrap()
            .events
            .recv_timeout(Duration::from_secs(4))
            .unwrap(),
        SaveEvent::External { base_revision, .. } if base_revision == s.store.revision
    ));
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn new_keeps_the_other_drawing_and_does_not_autosave_the_new_canvas() {
    let dir = test_directory("new");
    let path = dir.join("saved.json");
    let mut s = state();
    s.insert("rect");
    let unsaved = s.store.document.clone();
    s.new_document();
    assert_eq!(s.modal, Modal::None);
    assert_eq!(s.image_count(), 2);
    assert!(s.image_dirty(0));
    s.close_image(0);
    assert_eq!(s.modal, Modal::ConfirmDiscard);
    assert_eq!(s.store.document, unsaved);
    s.cancel_document_action();
    assert_eq!(s.active_image(), 1);
    assert_eq!(s.image_count(), 2);
    s.close_image(0);
    s.confirm_document_action(false);
    assert_eq!(s.image_count(), 1);
    assert_eq!(s.store.document, new_drawing());
    assert!(s.persistence.is_none() && s.file.is_none());

    s.insert("rect");
    s.save_named(path.clone()).unwrap();
    s.insert("ellipse");
    let saved = s.store.document.clone();
    s.new_document();
    assert_eq!(persistence::load(&path).unwrap().0, saved);
    assert_eq!(s.store.document, new_drawing());
    assert!(s.persistence.is_none() && s.file.is_none());
    s.insert("rect");
    close(&mut s, &mut Tx::default());
    assert_eq!(persistence::load(&path).unwrap().0, saved);
    assert_eq!(visible_files(&dir), 1);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn spinner_advances_by_elapsed_time_not_poll_frequency() {
    let mut s = state();
    let start = Instant::now();
    start_job_for(&mut s, "ses_spin");
    s.jobs[0].started = Some(start);
    for _ in 0..100 {
        assert!(!s.advance_spinner(start + Duration::from_millis(349)));
    }
    assert_eq!(s.spinner, 0);
    assert!(s.advance_spinner(start + Duration::from_millis(350)));
    assert_eq!(s.spinner, 1);
    assert!(!s.advance_spinner(start + Duration::from_millis(699)));
    assert!(s.advance_spinner(start + Duration::from_millis(700)));
    assert_eq!(s.spinner, 2);
    assert!(s.advance_spinner(start + Duration::from_millis(1400)));
    assert_eq!(s.spinner, 0);
}

#[test]
fn keyboard_and_dialogs_route_new_open_and_save_as() {
    let dir = test_directory("shortcuts");
    let drawings = dir.join("Drawings");
    let target = drawings.join("named.rune-canvas.json");
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    let command = |c: char, shift: bool| KeyEvent {
        key: Key::Command(c),
        mods: Mods {
            cmd: true,
            shift,
            ..Default::default()
        },
    };
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(key(Key::Text("r".into())));
    rt.frame(0.016);
    rt.key(command('s', true));
    rt.frame(0.016);
    // Save As is Crtalo's own dialog; the desktop chooser is not asked.
    assert!(rt.state.modal == Modal::Files);
    assert!(rt.file_dialog().is_none());
    assert_eq!(
        rt.state.files.as_ref().unwrap().mode,
        files::FilesMode::Save
    );
    let folder = dir.clone();
    rt.update(move |s, _| {
        s.files_go(folder.clone());
        s.files.as_mut().unwrap().name = TextEdit::new("named");
    });
    rt.frame(0.016);
    rt.key(key(Key::Enter));
    rt.frame(0.016);
    assert!(rt.state.modal == Modal::None);
    assert_eq!(rt.state.file.as_ref(), Some(&target));
    assert!(target.exists());
    // The saved drawing and its folder are now the most recent.
    assert_eq!(rt.state.recents.files[0].path, target);
    assert_eq!(rt.state.recents.folders[0].path, drawings);
    rt.key(command('n', false));
    rt.frame(0.016);
    assert_eq!(rt.state.store.document, new_drawing());
    assert!(rt.state.file.is_none());
    rt.key(key(Key::Text("o".into())));
    rt.frame(0.016);
    rt.key(command('o', false));
    rt.frame(0.016);
    assert!(rt.state.modal == Modal::Files);
    {
        let dialog = rt.state.files.as_ref().unwrap();
        assert_eq!(dialog.mode, files::FilesMode::Open);
        // A new drawing starts in the most recent folder, with the recent drawing previewed.
        assert_eq!(dialog.folder, drawings);
        assert_eq!(dialog.previews[0].path, target);
        assert!(!dialog.previews[0].missing);
        assert_eq!(dialog.entries[0].path, target);
    }
    // The existing file is focused, leaving the unsaved ellipse in its own tab.
    rt.key(key(Key::Down));
    rt.frame(0.016);
    rt.key(key(Key::Enter));
    rt.frame(0.016);
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.files.is_none());
    assert_eq!(rt.state.image_count(), 2);
    assert_eq!(rt.state.active_image(), 0);
    assert!(rt.state.image_dirty(1));
    rt.state.switch_image(1);
    assert_eq!(rt.state.store.document.elements[0].kind, "ellipse");
    rt.key(command('o', false));
    rt.frame(0.016);
    let open = target.clone();
    rt.update(move |s, _| s.files_open(open.clone()));
    rt.frame(0.016);
    assert_eq!(rt.state.image_count(), 2);
    assert_eq!(rt.state.store.document.elements[0].kind, "rect");
    assert_eq!(rt.state.file.as_ref(), Some(&target));
    drop(rt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_files_dialog_browses_folders_refuses_taken_names_and_closes_on_escape() {
    let dir = test_directory("files-dialog");
    std::fs::create_dir_all(dir.join("inner")).unwrap();
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(key(Key::Text("r".into())));
    rt.frame(0.016);
    let folder = dir.clone();
    rt.update(move |s, tx| {
        s.save_as(tx);
        s.files_go(folder.clone());
    });
    rt.frame(0.016);
    assert!(on_screen(&rt, "files-dialog"));
    assert!(on_screen(&rt, "files-row-0"));
    // A folder row opens on one click; Back returns.
    let [x, y, w, h] = rect_on_screen(&rt, "files-row-0");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.016);
    assert_eq!(rt.state.files.as_ref().unwrap().folder, dir.join("inner"));
    rt.update(|s, _| s.files_back());
    rt.frame(0.016);
    assert_eq!(rt.state.files.as_ref().unwrap().folder, dir);
    // The first save in a folder is free; the second with the same name is refused in the dialog.
    rt.update(|s, _| s.files.as_mut().unwrap().name = TextEdit::new("plan"));
    rt.update(|s, _| s.files_confirm());
    rt.frame(0.016);
    assert!(rt.state.modal == Modal::None);
    let first = dir.join("Drawings").join("plan.rune-canvas.json");
    assert_eq!(rt.state.file.as_ref(), Some(&first));
    let before = std::fs::read(&first).unwrap();
    rt.update(|s, tx| s.save_as(tx));
    rt.frame(0.016);
    // It offers a free name, not the drawing's own.
    assert_eq!(rt.state.files.as_ref().unwrap().name.text, "plan-2");
    rt.update(|s, _| s.files.as_mut().unwrap().name = TextEdit::new("plan"));
    rt.frame(0.016);
    assert!(on_screen(&rt, "files-name-taken"));
    rt.update(|s, _| s.files_confirm());
    rt.frame(0.016);
    assert!(rt.state.modal == Modal::Files);
    assert!(rt.state.files.as_ref().unwrap().error.is_some());
    assert_eq!(std::fs::read(&first).unwrap(), before);
    // A new folder is made in place and opened.
    rt.update(|s, tx| {
        s.files_begin_new_folder(tx);
        s.files.as_mut().unwrap().new_folder = Some(TextEdit::new("made"));
        s.files_confirm();
    });
    rt.frame(0.016);
    assert!(dir.join("Drawings").join("made").is_dir());
    assert_eq!(
        rt.state.files.as_ref().unwrap().folder,
        dir.join("Drawings").join("made")
    );
    // A typed path goes to a folder; Escape first leaves the path, then closes the dialog.
    let typed = dir.display().to_string();
    rt.update(move |s, tx| {
        s.files_edit_path(tx);
        s.files.as_mut().unwrap().path_edit = Some(TextEdit::new(typed.clone()));
        s.files_submit_path();
    });
    rt.frame(0.016);
    assert_eq!(rt.state.files.as_ref().unwrap().folder, dir);
    rt.update(|s, tx| s.files_edit_path(tx));
    rt.frame(0.016);
    rt.key(key(Key::Escape));
    rt.frame(0.016);
    assert!(rt.state.files.as_ref().unwrap().path_edit.is_none());
    rt.key(key(Key::Escape));
    rt.frame(0.016);
    assert!(rt.state.modal == Modal::None && rt.state.files.is_none());
    drop(rt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_export_of_a_saved_drawing_starts_in_its_exports_folder() {
    let dir = test_directory("export-folder");
    let drawings = dir.join("Drawings");
    std::fs::create_dir_all(&drawings).unwrap();
    let file = drawings.join("plan.rune-canvas.json");
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.frame(0.0);
    rt.update(move |s, _| {
        s.save_named(file.clone()).unwrap();
        s.open_export(ExportFormat::Png);
    });
    rt.frame(0.016);
    rt.update(|s, tx| s.start_export(tx));
    let (kind, options) = rt.file_dialog().expect("the export asks where to save");
    assert_eq!(kind, rune::FileDialogKind::Save);
    assert_eq!(options.directory, Some(dir.join("Exports")));
    assert!(dir.join("Exports").is_dir());
    drop(rt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_missing_recent_drawing_can_be_removed_and_the_file_menu_lists_recents() {
    let dir = test_directory("files-recents");
    std::fs::create_dir_all(&dir).unwrap();
    let kept = dir.join("kept.rune-canvas.json");
    let gone = dir.join("gone.rune-canvas.json");
    let mut s = state();
    s.insert("rect");
    s.save_named(kept.clone()).unwrap();
    s.remember_recent(&gone);
    let mut rt = Runtime::new(
        s,
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.update(|s, tx| s.open_file(tx));
    rt.frame(0.016);
    {
        let previews = &rt.state.files.as_ref().unwrap().previews;
        assert_eq!(previews[0].path, gone);
        assert!(previews[0].missing && previews[0].thumb.get().is_none());
        assert!(!previews[1].missing);
    }
    assert!(on_screen(&rt, "files-recent-remove-0"));
    let [x, y, w, h] = rect_on_screen(&rt, "files-recent-remove-0");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.016);
    assert!(rt.state.recents.files.iter().all(|r| r.path != gone));
    assert_eq!(rt.state.files.as_ref().unwrap().previews.len(), 1);
    rt.update(|s, _| s.close_files());
    rt.update(|s, _| s.open_file_menu());
    rt.frame(0.016);
    assert!(on_screen(&rt, "menu-recent-0"));
    assert!(!on_screen(&rt, "menu-recent-1"));
    drop(rt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn selecting_a_folder_on_the_left_refreshes_the_folder_previews_on_the_right() {
    let dir = test_directory("files-folder-previews");
    let folder_a = dir.join("alpha");
    let folder_b = dir.join("beta");
    let empty_folder = dir.join("empty");
    std::fs::create_dir_all(&folder_a).unwrap();
    std::fs::create_dir_all(&folder_b).unwrap();
    std::fs::create_dir_all(&empty_folder).unwrap();

    let file_a = folder_a.join("a.rune-canvas.json");
    let file_b = folder_b.join("b.rune-canvas.json");
    let file_b_extra = folder_b.join("b2.rune-canvas.json");

    let mut s = state();
    s.insert("rect");
    s.store.document.meta.title = "Beta Overview".into();
    s.save_named(file_b.clone()).unwrap();

    // Save a second drawing in beta that is not in recents, to verify folder listings also load titles.
    std::fs::write(
        &file_b_extra,
        r#"{"meta":{"title":"Beta Extra"},"elements":[]}"#,
    )
    .unwrap();

    // Save alpha second so alpha starts at the top of recents, while beta and empty are in the sidebar.
    s.store.document.meta.title = "Alpha Diagram".into();
    s.save_named(file_a.clone()).unwrap();
    s.recents.folders.push(crate::app::files::RecentItem {
        path: empty_folder.clone(),
        at: 1,
        title: None,
    });
    s.file = None;

    let mut rt = Runtime::new(
        s,
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.update(|s, tx| s.open_file(tx));
    rt.frame(0.016);

    {
        let d = rt.state.files.as_ref().unwrap();
        assert_eq!(d.folder, folder_a);
        assert_eq!(d.folder_previews.len(), 1);
        assert_eq!(d.folder_previews[0].path, file_a);
        assert_eq!(d.folder_previews[0].label, "Alpha Diagram");
    }
    assert!(on_screen(&rt, "files-drawing-0"));
    assert!(!on_screen(&rt, "files-drawing-1"));
    assert!(on_screen(&rt, "files-recent-folder-1"));

    // Click beta in RECENT FOLDERS on the left.
    let [x, y, w, h] = rect_on_screen(&rt, "files-recent-folder-1");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.016);

    {
        let d = rt.state.files.as_ref().unwrap();
        assert_eq!(d.folder, folder_b);
        assert_eq!(d.folder_previews.len(), 2);
        let paths: Vec<_> = d.folder_previews.iter().map(|p| p.path.clone()).collect();
        assert!(paths.contains(&file_b));
        assert!(paths.contains(&file_b_extra));
        let labels: Vec<_> = d.folder_previews.iter().map(|p| p.label.as_str()).collect();
        assert!(labels.contains(&"Beta Overview"));
        assert!(labels.contains(&"Beta Extra"));
    }
    assert!(on_screen(&rt, "files-drawing-0"));
    assert!(on_screen(&rt, "files-drawing-1"));
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Beta Overview"))
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Beta Extra"))
    );

    // Click empty folder on the left: folder previews clear.
    let [x, y, w, h] = rect_on_screen(&rt, "files-recent-folder-2");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.016);
    {
        let d = rt.state.files.as_ref().unwrap();
        assert_eq!(d.folder, empty_folder);
        assert!(d.folder_previews.is_empty());
    }
    assert!(!on_screen(&rt, "files-drawing-0"));

    // Back returns to beta and restores its previews.
    rt.update(|s, _| s.files_back());
    rt.frame(0.016);
    {
        let d = rt.state.files.as_ref().unwrap();
        assert_eq!(d.folder, folder_b);
        assert_eq!(d.folder_previews.len(), 2);
    }
    assert!(on_screen(&rt, "files-drawing-0"));
    assert!(on_screen(&rt, "files-drawing-1"));

    drop(rt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_file_menu_names_each_recent_drawing_by_its_title() {
    let dir = test_directory("menu-titles");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("drawing.rune-canvas.json");
    let title = "DigiDiggers — Construction Coloring App Tour";
    let mut s = state();
    s.insert("rect");
    s.store.document.meta.title = title.into();
    s.save_named(path.clone()).unwrap();
    s.remember_recent(&path);
    assert_eq!(s.recents.files[0].title.as_deref(), Some(title));
    let mut rt = Runtime::new(
        s,
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.update(|s, _| s.open_file_menu());
    rt.frame(0.016);
    assert!(on_screen(&rt, "menu-recent-0"));
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some(title))
    );
    drop(rt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn opening_the_file_menu_fills_in_titles_that_old_recent_entries_lack() {
    let dir = test_directory("menu-old-titles");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("drawing.rune-canvas.json");
    let mut s = state();
    s.insert("rect");
    s.store.document.meta.title = "Old tour".into();
    s.save_named(path.clone()).unwrap();
    s.recents = crate::app::files::Recents {
        files: vec![crate::app::files::RecentItem {
            path: path.clone(),
            at: 5,
            title: None,
        }],
        folders: Vec::new(),
    };
    s.open_file_menu();
    assert_eq!(s.recents.files[0].title.as_deref(), Some("Old tour"));
    assert_eq!(s.menu_previews[0].label, "Old tour");
    assert!(s.popover == Some(Popover::FileMenu));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn save_shortcut_commits_an_active_text_label() {
    let dir = test_directory("save-text");
    let path = dir.join("drawing.json");
    let mut s = state();
    s.save_named(path.clone()).unwrap();
    let mut rt = Runtime::new(
        s,
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(key(Key::Text("t".into())));
    rt.frame(0.016);
    rt.key(key(Key::Text("Label in progress".into())));
    rt.frame(0.016);
    rt.key(KeyEvent {
        key: Key::Command('s'),
        mods: Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.frame(0.016);
    assert!(rt.state.modal == Modal::None);
    assert_eq!(
        persistence::load(&path).unwrap().0.elements[0]
            .label
            .as_deref(),
        Some("Label in progress")
    );
    drop(rt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn headless_cursor_anchored_insert_and_undo() {
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.pointer_move(430.0, 340.0);
    rt.frame(0.016);
    rt.key(key(Key::Text("r".into())));
    rt.frame(0.016);
    assert_eq!(rt.state.store.document.elements.len(), 1);
    let e = &rt.state.store.document.elements[0];
    assert!((e.x + e.w / 2.0 - 430.0).abs() < 0.1);
    assert!((e.y + e.h / 2.0 - 340.0).abs() < 0.1);
    rt.key(KeyEvent {
        key: Key::Command('z'),
        mods: Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.frame(0.016);
    assert!(rt.state.store.document.elements.is_empty());
}

#[test]
fn prompt_input_receives_typing_without_triggering_canvas_hotkeys() {
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Command('k'),
        mods: Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.frame(0.016);
    assert!(rt.state.ai_panel.open);
    rt.key(key(Key::Text("r".into())));
    rt.frame(0.016);
    assert_eq!(rt.state.prompt.text, "r");
    assert!(rt.state.store.document.elements.is_empty());
}

#[test]
fn cancelling_new_text_does_not_change_history() {
    let mut s = state();
    s.open_text();
    s.edit.replace_text("temporary");
    s.finish_text(true);
    assert!(s.store.document.elements.is_empty());
    assert!(!s.store.undo());
}

#[test]
fn native_input_path_draws_one_undoable_stroke() {
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(key(Key::Text("d".into())));
    rt.pointer_down(220.0, 260.0);
    rt.pointer_move(270.0, 280.0);
    rt.pointer_move(340.0, 300.0);
    rt.pointer_up(340.0, 300.0);
    rt.frame(0.016);
    assert_eq!(rt.state.store.document.elements.len(), 1);
    assert_eq!(rt.state.store.document.elements[0].kind, "freehand");
    assert!(rt.state.store.undo());
    assert!(rt.state.store.document.elements.is_empty());
}

#[test]
fn pointer_can_select_pen_and_draw_a_stroke() {
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.frame(0.0);
    rt.frame(1.0);
    let pen = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("tool-pen"))
        .expect("tool-pen");
    let [x, y, w, h] = pen.rect;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(cx, cy);
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(0.016);
    assert!(rt.state.tool == Tool::Pen);
    rt.pointer_move(300.0, 300.0);
    rt.pointer_down(300.0, 300.0);
    rt.pointer_move(350.0, 330.0);
    rt.pointer_move(400.0, 360.0);
    rt.pointer_up(400.0, 360.0);
    rt.frame(0.016);
    assert_eq!(rt.state.store.document.elements.len(), 1);
    assert_eq!(rt.state.store.document.elements[0].kind, "freehand");
    assert!(rt.state.store.undo());
    assert!(rt.state.store.document.elements.is_empty());
}

#[test]
fn canvas_edits_do_not_move_or_fade_the_toolbar() {
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.frame(1.0);
    let rects = |rt: &Runtime<AppState>| {
        [
            "tool-select",
            "tool-rect",
            "tool-ellipse",
            "tool-arrow",
            "open-ai",
            "file-menu-trigger",
        ]
        .into_iter()
        .map(|key| {
            let e = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .expect(key);
            (key, e.rect, e.opacity)
        })
        .collect::<Vec<_>>()
    };
    let before = rects(&rt);
    let check = |rt: &mut Runtime<AppState>| {
        for _ in 0..15 {
            rt.frame(1.0 / 60.0);
            for ((name, old, _), (_, rect, opacity)) in before.iter().zip(rects(rt)) {
                assert!(
                    old.iter().zip(rect).all(|(a, b)| (a - b).abs() < 0.05),
                    "{name} moved: {old:?} -> {rect:?}"
                );
                assert!(opacity > 0.99, "{name} faded to {opacity}");
            }
        }
    };
    rt.pointer_move(610.0, 200.0);
    rt.frame(0.0);
    rt.key(key(Key::Text("r".into())));
    check(&mut rt);
    rt.key(KeyEvent {
        key: Key::Command('z'),
        mods: Mods {
            cmd: true,
            ..Default::default()
        },
    });
    check(&mut rt);
    rt.key(KeyEvent {
        key: Key::Command('z'),
        mods: Mods {
            cmd: true,
            shift: true,
            ..Default::default()
        },
    });
    check(&mut rt);
    rt.key(key(Key::Text("d".into())));
    rt.frame(0.016);
    rt.pointer_down(300.0, 500.0);
    rt.pointer_move(350.0, 520.0);
    rt.frame(0.016);
    rt.pointer_up(350.0, 520.0);
    check(&mut rt);
    rt.key(key(Key::Escape));
    check(&mut rt);
}

#[test]
fn tracking_pointer_does_not_rebuild_the_view() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static BUILDS: AtomicUsize = AtomicUsize::new(0);
    fn counted_view(s: &AppState, cx: &mut rune::Cx<AppState>) -> rune::El {
        BUILDS.fetch_add(1, Ordering::SeqCst);
        view::view(s, cx)
    }
    BUILDS.store(0, Ordering::SeqCst);
    let mut rt = Runtime::new(
        state(),
        counted_view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.frame(0.016);
    let before = BUILDS.load(Ordering::SeqCst);
    rt.pointer_move(450.0, 300.0);
    rt.frame(0.016);
    rt.pointer_move(470.0, 315.0);
    rt.frame(0.016);
    assert_eq!(
        BUILDS.load(Ordering::SeqCst),
        before,
        "pointer tracking alone rebuilt the view"
    );
    rt.key(key(Key::Text("r".into())));
    rt.frame(0.016);
    let e = &rt.state.store.document.elements[0];
    assert_eq!([e.x + e.w / 2.0, e.y + e.h / 2.0], [470.0, 315.0]);
}

#[test]
fn switching_documents_invalidates_queued_ai_results() {
    let mut s = state();
    start_job_for(&mut s, "ses_old");
    let patch = crate::scene::Patch {
        base_revision: 0,
        operation_id: "old".into(),
        summary: "old".into(),
        delete_ids: vec![],
        upsert_elements: vec![Element::new("rect", 100.0, 100.0)],
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    };
    s.tx.send(Event::Finished {
        session_id: "ses_old".into(),
        patch: Some(patch),
    })
    .unwrap();
    let mut other = new_drawing();
    other.meta.title = "Other".into();
    let path = std::env::temp_dir().join(format!(
        "crtalo-switch-{}.json",
        uuid::Uuid::new_v4().simple()
    ));
    s.perform_document_action(DocumentAction::Open {
        path,
        document: other.clone(),
        bytes: None,
    })
    .unwrap();
    s.poll(&mut Tx::default());
    assert_eq!(s.store.document, other);
    assert!(s.working_jobs() == 0);
}

#[test]
fn ai_completion_during_a_gesture_lands_when_the_gesture_ends() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("frozen", 100.0, 100.0));
    s.store = Store::new(doc.clone()).unwrap();
    let ids = vec![doc.elements[0].id.clone()];
    let cache = gesture::MoveCache::new(&doc, &ids, false);
    s.gesture = Some(Gesture::Move {
        before: doc.clone(),
        ids,
        origin: [0.0, 0.0],
        cache,
    });
    s.store.document.elements[0].x += 50.0;
    start_job_for(&mut s, "ses_old");
    let patch = crate::scene::Patch {
        base_revision: 0,
        operation_id: "p".into(),
        summary: "p".into(),
        delete_ids: vec![],
        upsert_elements: vec![rect_at("ai-new", 300.0, 100.0)],
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    };
    s.tx.send(Event::Finished {
        session_id: "ses_old".into(),
        patch: Some(patch),
    })
    .unwrap();
    s.poll(&mut Tx::default());
    assert_eq!(
        s.store.document.elements.len(),
        1,
        "the result waits for the gesture"
    );
    assert_eq!(s.pending_commits.len(), 1);
    assert!(
        s.jobs[0].base.is_none(),
        "the run itself is over; its result waits"
    );

    s.cancel_gesture();
    s.poll(&mut Tx::default());
    assert!(s.pending_commits.is_empty());
    assert_eq!(s.working_jobs(), 0, "the result landed and the job is done");
    let ids: Vec<&str> = s
        .store
        .document
        .elements
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(ids, ["frozen", "ai-new"]);
    assert!(s.store.undo());
    assert_eq!(s.store.document, doc, "the result is one undo step");
    assert!(!s.store.undo());
}

#[test]
fn wheel_during_cancelled_move_never_persists_intermediate_geometry() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(Element::new("rect", 100.0, 100.0));
    s.store = Store::new(doc.clone()).unwrap();
    let dir = std::env::temp_dir().join(format!("crtalo-move-{}", uuid::Uuid::new_v4().simple()));
    let path = dir.join("drawing.json");
    s.persistence = Some(Persistence::start(path.clone(), None, s.waker.clone()));
    s.persistence.as_ref().unwrap().save(doc.clone(), 0);
    s.persistence.as_ref().unwrap().flush().unwrap();
    let ids = vec![doc.elements[0].id.clone()];
    let cache = gesture::MoveCache::new(&doc, &ids, false);
    s.gesture = Some(Gesture::Move {
        before: doc.clone(),
        ids,
        origin: [0.0, 0.0],
        cache,
    });
    s.store.document.elements[0].x += 80.0;
    s.wheel(WheelEvent::new(0.0, 50.0));
    s.cancel_gesture();
    s.persistence.as_ref().unwrap().flush().unwrap();
    assert_eq!(persistence::load(&path).unwrap().0, doc);
    drop(s);
    // The persistent document lock lives alongside the file.
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn text_validation_keeps_the_editor_and_clearing_a_label_commits() {
    let mut s = state();
    let mut e = Element::new("rect", 100.0, 100.0);
    e.label = Some("Old".into());
    s.store.document.elements.push(e.clone());
    s.modal = Modal::Text;
    s.edit_id = Some(e.id);
    s.edit = TextEdit::new("x".repeat(50_001));
    s.finish_text(false);
    assert!(s.modal == Modal::Text);
    assert_eq!(s.edit.text.len(), 50_001);
    assert_eq!(s.store.document.elements[0].label.as_deref(), Some("Old"));
    s.edit = TextEdit::new("");
    s.finish_text(false);
    assert!(s.modal == Modal::None);
    assert_eq!(s.store.document.elements[0].label, None);
}

#[test]
fn modal_backdrop_prevents_toolbar_edits() {
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.state.modal = Modal::Help;
    rt.frame(0.0);
    rt.pointer_down(445.0, 42.0);
    rt.pointer_up(445.0, 42.0);
    rt.frame(0.016);
    assert!(rt.state.store.document.elements.is_empty());
    assert!(rt.state.modal == Modal::Help);
}

#[test]
fn toolbar_pointer_movement_preserves_last_canvas_position() {
    let mut s = state();
    s.track_canvas_cursor(500.0, 350.0);
    s.track_canvas_cursor(445.0, 42.0);
    s.insert("rect");
    let e = &s.store.document.elements[0];
    assert_eq!([e.x + e.w / 2.0, e.y + e.h / 2.0], [500.0, 350.0]);
}

#[test]
fn resizing_a_freehand_path_scales_its_points() {
    let mut s = state();
    let mut path = Element::new("freehand", 0.0, 0.0);
    path.x = 300.0;
    path.y = 250.0;
    path.w = 100.0;
    path.h = 80.0;
    path.points = vec![[0.0, 0.0], [100.0, 80.0]];
    s.selected = vec![path.id.clone()];
    s.store.document.elements.push(path);
    let mut rt = Runtime::new(
        s,
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.frame(0.0);
    rt.pointer_down(400.0, 330.0);
    rt.pointer_move(460.0, 380.0);
    rt.pointer_up(460.0, 380.0);
    rt.frame(0.016);
    let e = &rt.state.store.document.elements[0];
    assert_eq!(e.points[1], [160.0, 130.0]);
}

fn png(side: u32) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(side, side)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

/// Add an image the way paste will: bytes first, then one commit.
fn place_image(s: &mut AppState, side: u32) -> String {
    let added = s.assets.add_bytes(&png(side)).unwrap();
    let mut e = Element::new("image", 100.0, 100.0);
    e.image = Some(crate::scene::ImageData {
        asset: added.name.clone(),
        natural: added.natural,
        ..Default::default()
    });
    let mut next = s.store.document.clone();
    next.elements.push(e);
    s.commit(next);
    added.name
}

#[test]
fn images_move_into_the_file_on_first_save_and_save_as() {
    let dir = test_directory("image-save");
    let cache = dir.join("embedded-assets");
    crate::assets::EMBEDDED_FOLDER.with(|f| *f.borrow_mut() = Some(cache.clone()));
    let mut s = state();
    let name = place_image(&mut s, 4);
    let session = s.assets.folder().to_path_buf();
    assert!(session.join(&name).is_file() && !session.starts_with(&dir));
    s.save_default_in(&dir, "2026-12-03").unwrap();
    let first = dir.join("2026-12-03-1.rune-canvas.json");
    assert!(
        !dir.join("2026-12-03-1.assets").exists(),
        "no images folder is made"
    );
    assert!(!session.exists(), "the session folder is gone");
    assert_eq!(s.assets.folder(), cache);
    let saved: Document = serde_json::from_str(&std::fs::read_to_string(&first).unwrap()).unwrap();
    assert!(saved.embedded_assets.contains_key(&name));

    // A later image joins the file on the next save, and autosave keeps working.
    let second = place_image(&mut s, 5);
    s.save_current().unwrap();
    let saved: Document = serde_json::from_str(&std::fs::read_to_string(&first).unwrap()).unwrap();
    assert!(
        saved.embedded_assets.contains_key(&name) && saved.embedded_assets.contains_key(&second)
    );

    // One that is only in the undo history stays in the shared folder, but not in the copy.
    s.undo(false);
    s.save_named(dir.join("copy.rune-canvas.json")).unwrap();
    assert!(cache.join(&second).is_file());
    let copy: Document =
        serde_json::from_str(&std::fs::read_to_string(dir.join("copy.rune-canvas.json")).unwrap())
            .unwrap();
    assert!(
        copy.embedded_assets.contains_key(&name) && !copy.embedded_assets.contains_key(&second)
    );
    s.undo(true);
    s.save_current().unwrap();
    assert!(crate::assets::missing_in(&s.store.document, std::slice::from_ref(&cache)).is_empty());

    // A drawing without images leaves no folder behind.
    let mut plain = state();
    plain.insert("rect");
    plain.save_named(dir.join("plain.json")).unwrap();
    assert!(!dir.join("plain.assets").exists());
    drop((s, plain));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_save_never_refers_to_a_missing_image() {
    // Sizes no other test uses: an image is encoded once per process, so a shared one would
    // still save after its file is gone.
    let dir = test_directory("image-missing");
    let mut s = state();
    let name = place_image(&mut s, 61);
    std::fs::remove_file(s.assets.folder().join(&name)).unwrap();
    let path = dir.join("drawing.json");
    assert!(s.save_named(path.clone()).is_err());
    assert!(!path.exists() && s.file.is_none());
    assert!(s.save_default_in(&dir, "2026-12-03").is_err());
    s.undo(false);
    s.save_named(path.clone()).unwrap();
    // Autosave refuses a new reference without its file, and the file on disk keeps its state.
    s.undo(true);
    assert!(s.save_current().is_err());
    assert!(persistence::load(&path).unwrap().0.elements.is_empty());
    drop(s);

    // Losing an image pauses later saves too, and the existing file is left untouched.
    let path = dir.join("lost.json");
    let mut lost = state();
    place_image(&mut lost, 62);
    lost.save_named(path.clone()).unwrap();
    // The picture is lost before any save encodes it, then a drawing refers to it.
    let added = lost.assets.add_bytes(&png(63)).unwrap();
    std::fs::remove_file(lost.assets.folder().join(&added.name)).unwrap();
    let mut e = Element::new("image", 100.0, 100.0);
    e.image = Some(crate::scene::ImageData {
        asset: added.name.clone(),
        natural: added.natural,
        ..Default::default()
    });
    let mut next = lost.store.document.clone();
    next.elements.push(e);
    lost.commit(next);
    assert!(lost.save_current().is_err());
    assert_eq!(persistence::load(&path).unwrap().0.elements.len(), 1);
    assert!(
        persistence::save_recovery(
            &dir.join("recovery"),
            &lost.store.document,
            Some(&lost.assets)
        )
        .is_err()
    );
    drop(lost);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_existing_name_is_refused_before_any_image_is_copied() {
    let dir = test_directory("image-taken");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("taken.json"), b"keep me").unwrap();
    let mut s = state();
    place_image(&mut s, 4);
    assert!(s.save_named(dir.join("taken.json")).is_err());
    assert!(!dir.join("taken.assets").exists());
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_new_drawing_saves_its_pictures_in_its_one_file_and_makes_no_images_folder() {
    let dir = test_directory("one-file-save");
    std::fs::create_dir_all(&dir).unwrap();
    let cache = dir.join("embedded-assets");
    crate::assets::EMBEDDED_FOLDER.with(|f| *f.borrow_mut() = Some(cache.clone()));
    let mut s = state();
    assert!(
        s.store.document.embed_assets,
        "a new drawing embeds its images"
    );
    let name = place_image(&mut s, 4);
    let bytes = s.assets.load(&name).unwrap();

    // Save As writes one file that carries the picture, and no folder is made beside it.
    let path = dir.join("a.rune-canvas.json");
    s.save_named(path.clone()).unwrap();
    assert!(s.error.is_none(), "{:?}", s.error);
    assert!(
        !dir.join("a.assets").exists(),
        "no images folder beside the drawing"
    );
    let saved: Document = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(saved.embed_assets && saved.embedded_assets.contains_key(&name));
    assert_eq!(saved.version, crate::scene::EMBEDDED_VERSION);

    // Plain Ctrl+S keeps it that way.
    s.save_drawing();
    s.persistence.as_ref().unwrap().flush().unwrap();
    assert!(s.error.is_none(), "{:?}", s.error);
    assert!(
        !dir.join("a.assets").exists(),
        "Ctrl+S makes no images folder either"
    );
    let saved: Document = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(saved.embedded_assets.contains_key(&name));

    // Only the JSON file is copied: once the shared copy is gone, opening the copy restores the picture.
    std::fs::remove_file(cache.join(&name)).unwrap();
    let other = dir.join("moved");
    std::fs::create_dir_all(&other).unwrap();
    let copy = other.join("a.rune-canvas.json");
    std::fs::copy(&path, &copy).unwrap();
    let (loaded, _) = persistence::load(&copy).unwrap();
    assert!(crate::assets::missing_in(&loaded, std::slice::from_ref(&cache)).is_empty());
    assert_eq!(std::fs::read(cache.join(&name)).unwrap(), bytes);
    assert!(!other.join("a.assets").exists());
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_version_two_drawing_with_an_images_folder_opens_with_its_pictures_and_saves_as_one_file() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let dir = test_directory("legacy-migrate");
    std::fs::create_dir_all(&dir).unwrap();
    let cache = dir.join("embedded-assets");
    crate::assets::EMBEDDED_FOLDER.with(|f| *f.borrow_mut() = Some(cache.clone()));

    // A version 2 drawing as an older build wrote it: its picture sits in name.assets beside it.
    let mut made = state();
    let name = place_image(&mut made, 4);
    let bytes = made.assets.load(&name).unwrap();
    let mut legacy = made.store.document.clone();
    legacy.embed_assets = false;
    legacy.version = crate::scene::VERSION;
    drop(made);
    let path = dir.join("old.rune-canvas.json");
    let sidecar = dir.join("old.assets");
    std::fs::create_dir_all(&sidecar).unwrap();
    std::fs::write(sidecar.join(&name), &bytes).unwrap();
    std::fs::write(&path, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();
    let names_in = |folder: &std::path::Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let sidecar_names = names_in(&sidecar);
    let sidecar_bytes = std::fs::read(sidecar.join(&name)).unwrap();
    let old_file = std::fs::read(&path).unwrap();

    // It opens with its picture, and the migration is not an undo step.
    let (document, file_bytes) = persistence::load(&path).unwrap();
    assert!(!document.embed_assets);
    let mut s = state();
    s.perform_document_action(DocumentAction::Open {
        path: path.clone(),
        document,
        bytes: file_bytes,
    })
    .unwrap();
    assert!(
        s.store.document.embed_assets,
        "the drawing now embeds its images"
    );
    assert!(!s.store.can_undo(), "the migration is not an undo step");
    assert_eq!(s.assets.load(&name).unwrap(), bytes, "the picture shows");

    // The next save writes one self-contained version 3 file with the picture's bytes in it.
    s.save_drawing();
    s.persistence.as_ref().unwrap().flush().unwrap();
    assert!(s.error.is_none(), "{:?}", s.error);
    let saved: Document = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.version, crate::scene::EMBEDDED_VERSION);
    assert_eq!(
        saved.embedded_assets.get(&name).map(String::as_str),
        Some(STANDARD.encode(&bytes).as_str())
    );

    // The old folder is untouched.
    assert_eq!(names_in(&sidecar), sidecar_names);
    assert_eq!(std::fs::read(sidecar.join(&name)).unwrap(), sidecar_bytes);
    assert_ne!(std::fs::read(&path).unwrap(), old_file);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_save_keys_keep_their_jobs_and_the_old_single_file_keys_do_nothing() {
    let dir = test_directory("save-keys");
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = state();
    s.insert("rect");
    s.save_named(dir.join("a.rune-canvas.json")).unwrap();
    let mut tx = rune::Tx::default();
    let mods = |cmd: bool, alt: bool, shift: bool| Mods {
        cmd,
        alt,
        shift,
        ..Default::default()
    };
    let mut press = |s: &mut AppState, c: char, m: Mods| {
        on_key(
            s,
            &KeyEvent {
                key: Key::Command(c),
                mods: m,
            },
            &mut tx,
        )
    };

    // The old Save as single file (Ctrl+Alt+Shift+S) and Embed images (Ctrl+Shift+I) keys do nothing.
    for (c, m) in [
        ('s', mods(true, true, true)),
        ('i', mods(true, false, true)),
    ] {
        assert!(!press(&mut s, c, m), "Ctrl+{c} with {m:?} should be free");
        assert!(s.files.is_none() && s.modal == Modal::None);
        assert!(s.store.document.embed_assets);
        assert!(s.error.is_none(), "{:?}", s.error);
    }
    let versions = super::history::history_folder(&dir.join("a.rune-canvas.json"));
    assert!(
        super::history::list(&versions).is_empty(),
        "no version was saved"
    );

    // Ctrl+Alt+S still saves a named version.
    assert!(press(&mut s, 's', mods(true, true, false)));
    assert!(s.error.is_none(), "{:?}", s.error);
    assert_eq!(super::history::list(&versions).len(), 1);
    assert!(s.files.is_none());

    // Ctrl+Shift+S still opens Save As.
    assert!(press(&mut s, 's', mods(true, false, true)));
    let dialog = s.files.as_ref().expect("Save As is open");
    assert_eq!(dialog.mode, super::files::FilesMode::Save);
    s.close_files();
    s.persistence.as_ref().unwrap().flush().unwrap();
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn opening_and_starting_drawings_switch_the_image_folder() {
    let dir = test_directory("image-open");
    let cache = dir.join("embedded-assets");
    crate::assets::EMBEDDED_FOLDER.with(|f| *f.borrow_mut() = Some(cache.clone()));
    let mut s = state();
    place_image(&mut s, 4);
    s.save_named(dir.join("a.json")).unwrap();
    s.new_document();
    assert!(!s.assets.folder().starts_with(&dir));
    s.perform_document_action(DocumentAction::Open {
        path: dir.join("a.json"),
        document: Document::default(),
        bytes: None,
    })
    .unwrap();
    assert_eq!(s.assets.folder(), cache);
    assert!(!dir.join("a.assets").exists());
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_pen_records_timing_and_the_person() {
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(key(Key::Text("p".into())));
    rt.pointer_down(220.0, 260.0);
    // Rune dispatches queued drag events during a frame, not at pointer_move().
    rt.frame(0.016);
    for i in 1..6 {
        std::thread::sleep(Duration::from_millis(3));
        rt.pointer_move(220.0 + i as f32 * 20.0, 280.0);
        rt.frame(0.016);
    }
    rt.pointer_up(320.0, 280.0);
    rt.frame(0.016);
    let e = &rt.state.store.document.elements[0];
    assert_eq!(e.time_ms.len(), e.points.len());
    assert_eq!(e.time_ms[0], 0);
    assert!(e.time_ms.windows(2).all(|t| t[0] <= t[1]));
    assert!(*e.time_ms.last().unwrap() >= 10);
    assert!(e.pressure.is_empty(), "no pressure is invented");
    assert_eq!(e.author, Some(crate::scene::Author::User));
    assert_eq!(e.brush, Some(crate::scene::Brush::Ink));
    assert_eq!(e.style.stroke, "auto");
    rt.state.store.document.validate().unwrap();
}

#[test]
fn what_a_person_adds_is_theirs() {
    let mut s = state();
    s.insert("rect");
    s.open_text();
    s.edit.replace_text("Hello");
    s.finish_text(false);
    let elements = &s.store.document.elements;
    assert_eq!(elements.len(), 2);
    assert!(
        elements
            .iter()
            .all(|e| e.author == Some(crate::scene::Author::User))
    );
    assert_eq!(elements[1].style.stroke, "auto");
}

#[test]
fn zoom_buttons_keep_the_middle_of_the_window_still() {
    let mut s = state();
    s.store.document.viewport.pan_x = -130.0;
    s.store.document.viewport.pan_y = 40.0;
    let middle = s.screen_to_world(600.0, 400.0);
    for factor in [1.2, 1.2, 1.0 / 1.2, 100.0, 1e-6] {
        s.zoom_by(factor);
        let now = s.world_to_screen(middle[0], middle[1]);
        let off = (now[0] - 600.0).abs() + (now[1] - 400.0).abs();
        assert!(off < 0.01, "{factor}: {off}");
    }
    assert_eq!(s.store.document.viewport.zoom, 0.00001);
    on_key(
        &mut s,
        &KeyEvent {
            key: Key::Command('0'),
            mods: Mods {
                cmd: true,
                ..Default::default()
            },
        },
        &mut Tx::default(),
    );
    assert_eq!(s.store.document.viewport.zoom, 1.0);
    let now = s.screen_to_world(600.0, 400.0);
    // At extreme zoom-out, f32 pan precision limits the recovered world coordinate.
    assert!((now[0] - middle[0]).abs() < 4.0);
}

#[test]
fn shift_one_fits_everything_and_shift_two_the_selection() {
    let mut s = state();
    let before = s.store.document.viewport.clone();
    s.fit(false);
    assert_eq!(s.store.document.viewport, before, "nothing to fit");
    let mut doc = Document::default();
    for (x, y) in [(0.0, 0.0), (6_000.0, 2_000.0)] {
        doc.elements.push(Element::new("rect", x, y));
    }
    s.selected = vec![doc.elements[1].id.clone()];
    s.store = Store::new(doc.clone()).unwrap();
    let press = |s: &mut AppState, text: &str| {
        let event = KeyEvent {
            key: Key::Text(text.into()),
            mods: Mods {
                shift: true,
                ..Default::default()
            },
        };
        assert!(on_key(s, &event, &mut Tx::default()));
    };
    press(&mut s, "!");
    for e in &doc.elements {
        let [x, y] = s.world_to_screen(e.x, e.y);
        let [r, b] = s.world_to_screen(e.x + e.w, e.y + e.h);
        assert!(x > 0.0 && y > 0.0 && r < 1200.0 && b < 800.0);
    }
    press(&mut s, "@");
    let e = &doc.elements[1];
    let [x, y] = s.world_to_screen(e.x + e.w / 2.0, e.y + e.h / 2.0);
    assert!((x - 600.0).abs() < 1.0 && (y - 400.0).abs() < 1.0);
    assert_eq!(s.store.document.viewport.zoom, 4.0);
    assert!(!s.store.undo(), "moving the view is not an edit");
}

#[test]
fn fit_all_handles_the_largest_supported_world() {
    let mut s = state();
    s.canvas_size = [420.0, 350.0];
    let mut doc = Document::default();
    for (x, y) in [(-999_000.0, -999_000.0), (999_000.0, 999_000.0)] {
        doc.elements.push(Element::new("rect", x, y));
    }
    s.store = Store::new(doc.clone()).unwrap();
    s.fit(false);
    assert!(s.store.document.viewport.zoom < 0.001);
    for e in &doc.elements {
        let [x, y] = s.world_to_screen(e.x, e.y);
        let [right, bottom] = s.world_to_screen(e.x + e.w, e.y + e.h);
        assert!(x > 0.0 && y > 0.0 && right < 420.0 && bottom < 350.0);
    }
    s.store.document.validate().unwrap();
}

/// A colour the person picks on an old plan's element is their choice: it survives a reload.
#[test]
fn a_colour_picked_on_an_old_plan_element_survives_a_reload() {
    let mut plan_element = crate::scene::Element::new("ellipse", 100.0, 100.0);
    plan_element.id = "s_body".into();
    plan_element.author = None;
    let mut s = state();
    s.store = Store::new(crate::scene::Document {
        elements: vec![plan_element],
        ..crate::scene::Document::default()
    })
    .unwrap();
    s.selected = vec!["s_body".into()];
    s.set_fill("#eeebff");
    let dir = std::env::temp_dir().join(format!("crtalo-picked-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("picked.rune-canvas.json");
    crate::persistence::write_private(&path, &s.store.document).unwrap();
    let (loaded, _) = crate::persistence::load(&path).unwrap();
    assert_eq!(loaded.elements[0].style.fill, "#eeebff");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_document_becomes_version_two_when_first_edited() {
    let mut old = Document {
        version: 1,
        ..Document::default()
    };
    old.elements.push(Element::new("rect", 100.0, 100.0));
    let mut pen = Element::new("freehand", 100.0, 100.0);
    pen.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 0.0]];
    pen.style.fill = "#eeebff".into();
    old.elements.push(pen);
    let mut s = state();
    s.store = Store::new(old.clone()).unwrap();
    s.zoom_by(1.2);
    s.set_fill("#eeebff");
    assert_eq!(
        s.store.document.version, 1,
        "looking and no-ops are not edits"
    );
    s.commit(s.store.document.clone());
    assert_eq!(s.store.document.version, 1);
    s.insert("ellipse");
    assert_eq!(s.store.document.version, 2);
    assert_eq!(s.store.document.elements[1].style.fill, "transparent");

    // Callers of the transactional store get the same upgrade, including AI patches.
    let mut direct = Store::new(old.clone()).unwrap();
    assert!(!direct.commit(old.clone()).unwrap());
    let mut invalid = old.clone();
    invalid.version = 999;
    assert!(direct.commit(invalid).is_err());
    let mut edited = old.clone();
    edited.elements[0].x += 10.0;
    direct.commit(edited).unwrap();
    assert_eq!(direct.document.version, 2);
    assert_eq!(direct.document.elements[1].style.fill, "transparent");
    let mut store = Store::new(old).unwrap();
    let patch = crate::scene::Patch {
        base_revision: 0,
        operation_id: "p".into(),
        summary: "p".into(),
        delete_ids: vec![],
        upsert_elements: vec![Element::new("rect", 300.0, 100.0)],
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    };
    store.patch(&patch, &[], true).unwrap();
    assert_eq!(store.document.version, 2);
}

pub(crate) fn rt_for(s: AppState) -> Runtime<AppState> {
    let mut rt = Runtime::new(
        s,
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

pub(crate) fn rect_at(id: &str, x: f32, y: f32) -> Element {
    let mut e = Element::new("rect", x + 80.0, y + 50.0);
    e.id = id.into();
    e.x = x;
    e.y = y;
    e.w = 160.0;
    e.h = 100.0;
    e
}

fn cmd(key: char, mods: Mods) -> KeyEvent {
    KeyEvent {
        key: Key::Command(key),
        mods: Mods { cmd: true, ..mods },
    }
}

#[test]
fn marquee_selects_touching_elements_or_only_fully_enclosed_ones_by_direction() {
    let mut s = state();
    let mut a = rect_at("a", 300.0, 300.0);
    a.w = 60.0;
    a.h = 60.0;
    s.store.document.elements.push(a);
    let mut b = rect_at("b", 340.0, 300.0);
    b.w = 60.0;
    b.h = 60.0;
    s.store.document.elements.push(b);
    let mut rt = rt_for(s);
    rt.pointer_down(290.0, 290.0);
    rt.pointer_move(370.0, 370.0);
    rt.pointer_up(370.0, 370.0);
    rt.frame(0.02);
    let mut selected = rt.state.selected.clone();
    selected.sort();
    assert_eq!(
        selected,
        ["a", "b"],
        "a drag left to right selects anything it touches"
    );

    rt.state.selected.clear();
    rt.frame(0.04);
    rt.pointer_down(370.0, 370.0);
    rt.pointer_move(290.0, 290.0);
    rt.pointer_up(290.0, 290.0);
    rt.frame(0.06);
    assert_eq!(
        rt.state.selected,
        ["a"],
        "a drag right to left keeps only what is fully enclosed"
    );
}

#[test]
fn shift_click_adds_and_removes_and_ctrl_a_selects_everything_visible() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 600.0, 300.0));
    let mut hidden = rect_at("c", 900.0, 300.0);
    hidden.hidden = true;
    s.store.document.elements.push(hidden);
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    assert_eq!(rt.state.selected, ["a"]);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    rt.pointer_down(680.0, 350.0);
    rt.pointer_up(680.0, 350.0);
    rt.frame(0.04);
    let mut selected = rt.state.selected.clone();
    selected.sort();
    assert_eq!(selected, ["a", "b"], "shift-click adds to the selection");
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.06);
    assert_eq!(
        rt.state.selected,
        ["b"],
        "shift-click on a selected element removes it"
    );
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
    rt.key(cmd('a', Mods::default()));
    rt.frame(0.08);
    let mut selected = rt.state.selected.clone();
    selected.sort();
    assert_eq!(selected, ["a", "b"], "select all skips hidden elements");
}

#[test]
fn groups_select_together_and_a_double_click_enters_one_member() {
    let mut s = state();
    let mut a = rect_at("a", 300.0, 300.0);
    a.group = Some("g1".into());
    let mut b = rect_at("b", 500.0, 300.0);
    b.group = Some("g1".into());
    s.store.document.elements.push(a);
    s.store.document.elements.push(b);
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    let mut selected = rt.state.selected.clone();
    selected.sort();
    assert_eq!(
        selected,
        ["a", "b"],
        "clicking a grouped element selects the whole group"
    );
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.05);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.08);
    assert_eq!(rt.state.selected, ["a"], "a double-click enters the group");
}

#[test]
fn locked_elements_cannot_be_clicked_or_marqueed() {
    let mut s = state();
    let mut a = rect_at("a", 300.0, 300.0);
    a.locked = true;
    s.store.document.elements.push(a);
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    assert!(
        rt.state.selected.is_empty(),
        "a locked element does not take a click"
    );
    rt.pointer_down(290.0, 290.0);
    rt.pointer_move(500.0, 420.0);
    rt.pointer_up(500.0, 420.0);
    rt.frame(0.04);
    assert!(rt.state.selected.is_empty(), "nor a marquee over it");
}

#[test]
fn tab_cycles_through_visible_unlocked_elements_in_document_order() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    let mut locked = rect_at("b", 500.0, 300.0);
    locked.locked = true;
    s.store.document.elements.push(locked);
    s.store.document.elements.push(rect_at("c", 700.0, 300.0));
    let mut rt = rt_for(s);
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.02);
    assert_eq!(rt.state.selected, ["a"]);
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(0.04);
    assert_eq!(rt.state.selected, ["c"], "tab skips the locked element");
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    });
    rt.frame(0.06);
    assert_eq!(rt.state.selected, ["a"], "shift-tab cycles backward");
}

#[test]
fn resize_handle_keeps_ratio_with_shift_and_scales_from_the_centre_with_alt() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let mut rt = rt_for(s);
    // The south-east handle sits at the bottom-right corner, 300+160, 300+100.
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    rt.pointer_down(460.0, 400.0);
    rt.pointer_move(620.0, 420.0);
    rt.pointer_up(620.0, 420.0);
    rt.frame(0.02);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
    let e = &rt.state.store.document.elements[0];
    assert!(
        (e.w / e.h - 1.6).abs() < 0.01,
        "shift keeps the original 160x100 ratio: {:?}",
        (e.w, e.h)
    );
    assert_eq!(e.x, 300.0, "the opposite (north-west) corner stays put");
    assert_eq!(e.y, 300.0);

    let mut s2 = state();
    s2.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s2.selected = vec!["a".into()];
    let mut rt2 = rt_for(s2);
    rt2.physical_input(rune::PhysicalInput::Modifiers(Mods {
        alt: true,
        ..Mods::default()
    }));
    rt2.pointer_down(460.0, 400.0);
    rt2.pointer_move(500.0, 420.0);
    rt2.pointer_up(500.0, 420.0);
    rt2.frame(0.02);
    rt2.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
    let e = &rt2.state.store.document.elements[0];
    let cx = e.x + e.w / 2.0;
    let cy = e.y + e.h / 2.0;
    assert!(
        (cx - 380.0).abs() < 0.1,
        "alt keeps the centre at the original 380: {cx}"
    );
    assert!((cy - 350.0).abs() < 0.1);
}

#[test]
fn rotate_handle_turns_the_selection_around_its_centre() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let mut rt = rt_for(s);
    // The rotate handle sits above the top-centre, 380, 300 - 26.
    rt.pointer_down(380.0, 274.0);
    rt.pointer_move(680.0, 350.0);
    rt.pointer_up(680.0, 350.0);
    rt.frame(0.02);
    let e = &rt.state.store.document.elements[0];
    assert!(e.rotation.abs() > 1.0, "rotation changed: {}", e.rotation);
    let cx = e.x + e.w / 2.0;
    let cy = e.y + e.h / 2.0;
    assert!(
        (cx - 380.0).abs() < 0.5 && (cy - 350.0).abs() < 0.5,
        "the centre does not move"
    );
}

#[test]
fn rotating_a_lane_turns_its_members_and_bound_arrows_in_one_undo_step() {
    let mut s = state();
    let mut lane = crate::architecture::lane(
        500.0,
        380.0,
        crate::scene::LaneOrientation::Horizontal,
        "Sales",
    );
    lane.id = "lane".into();
    (lane.x, lane.y, lane.w, lane.h) = (300.0, 300.0, 400.0, 160.0);
    let mut member = rect_at("member", 540.0, 350.0);
    member.parent = Some("lane".into());
    let target = rect_at("target", 760.0, 60.0);
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    arrow.id = "rel".into();
    arrow.points = vec![[0.0, 0.0], [10.0, 10.0]];
    arrow.bindings = Some(crate::scene::Bindings {
        start_id: Some("member".into()),
        end_id: Some("target".into()),
        ..Default::default()
    });
    s.store
        .document
        .elements
        .extend([lane, member, target, arrow]);
    s.selected = vec!["lane".into()];
    let before = s.store.document.clone();
    let arrow_before = crate::geometry::connector_vertices(
        &before,
        before.elements.iter().find(|e| e.id == "rel").unwrap(),
    );
    let mut rt = rt_for(s);
    // The lane's rotate handle sits 26 above its top centre, (500, 300).
    rt.pointer_down(500.0, 274.0);
    rt.pointer_move(900.0, 380.0);
    rt.pointer_up(900.0, 380.0);
    rt.frame(0.02);
    let doc = rt.state.store.document.clone();
    let find = |id: &str| doc.elements.iter().find(|e| e.id == id).unwrap();
    let lane = find("lane");
    assert!(
        (lane.rotation - 90.0).abs() < 0.5,
        "lane turns: {}",
        lane.rotation
    );
    let member = find("member");
    assert_eq!(member.parent.as_deref(), Some("lane"), "membership is kept");
    assert!((member.rotation - 90.0).abs() < 0.5, "member turns with it");
    // The member's centre was (620, 400), 120 right and 20 below the lane centre (500, 380);
    // a quarter turn about that centre puts it 20 left and 120 below: (480, 500).
    let c = crate::geometry::centre(member);
    assert!(
        (c[0] - 480.0).abs() < 0.5 && (c[1] - 500.0).abs() < 0.5,
        "member centre turns about the lane centre: {c:?}"
    );
    let arrow = find("rel");
    let arrow_after = crate::geometry::connector_vertices(&doc, arrow);
    assert_ne!(
        arrow_after[0], arrow_before[0],
        "the bound start follows the member"
    );
    let b = arrow.bindings.as_ref().unwrap();
    assert_eq!(b.start_id.as_deref(), Some("member"));
    assert_eq!(b.end_id.as_deref(), Some("target"));
    assert!(
        (arrow_after[0][0] - c[0]).hypot(arrow_after[0][1] - c[1]) < 100.0,
        "the start sits on the turned member"
    );
    rt.state.undo(false);
    assert_eq!(
        rt.state.store.document, before,
        "one undo restores the lane and its members"
    );
}

#[test]
fn multi_selection_resize_scales_every_element_with_the_group() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 500.0, 350.0));
    s.selected = vec!["a".into(), "b".into()];
    let mut rt = rt_for(s);
    // Union bounds are 300,300 to 660,450; drag the south-east handle out to double the size.
    rt.pointer_down(660.0, 450.0);
    rt.pointer_move(1020.0, 600.0);
    rt.pointer_up(1020.0, 600.0);
    rt.frame(0.02);
    let a = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "a")
        .unwrap();
    let b = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "b")
        .unwrap();
    assert!((a.w - 320.0).abs() < 1.0, "a scaled too: {}", a.w);
    assert!(
        (b.x - 700.0).abs() < 1.0,
        "b kept its place relative to the group: {}",
        b.x
    );
}

#[test]
fn arrow_keys_nudge_the_selection_and_shift_moves_ten_at_a_time() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let mut rt = rt_for(s);
    rt.key(KeyEvent {
        key: Key::Right,
        mods: Mods::default(),
    });
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.elements[0].x, 301.0);
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    });
    rt.frame(0.04);
    assert_eq!(rt.state.store.document.elements[0].y, 310.0);
    assert!(rt.state.store.undo() && rt.state.store.undo());
    assert_eq!(rt.state.store.document.elements[0].x, 300.0);
}

#[test]
fn alt_drag_duplicates_the_selection_in_one_undo_step() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let revision = s.store.revision;
    let mut rt = rt_for(s);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
        alt: true,
        ..Mods::default()
    }));
    rt.pointer_down(380.0, 350.0);
    rt.pointer_move(480.0, 420.0);
    rt.pointer_up(480.0, 420.0);
    rt.frame(0.02);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
    assert_eq!(rt.state.store.document.elements.len(), 2);
    assert_ne!(rt.state.selected, ["a"]);
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .any(|e| e.id == "a" && e.x == 300.0),
        "the original stays behind"
    );
    assert_eq!(rt.state.store.revision, revision + 1, "one undo step");
    assert!(rt.state.store.undo());
    assert_eq!(rt.state.store.document.elements.len(), 1);
}

#[test]
fn dragging_a_connector_endpoint_rebinds_it_to_a_new_shape() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 700.0, 300.0));
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    arrow.id = "arrow".into();
    arrow.x = 460.0;
    arrow.y = 350.0;
    arrow.w = 100.0;
    arrow.h = 0.0;
    arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
    s.store.document.elements.push(arrow);
    s.selected = vec!["arrow".into()];
    let mut rt = rt_for(s);
    rt.pointer_down(560.0, 350.0);
    rt.pointer_move(700.0, 350.0);
    rt.pointer_up(700.0, 350.0);
    rt.frame(0.02);
    let arrow = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "arrow")
        .unwrap();
    assert_eq!(
        arrow.bindings.as_ref().and_then(|b| b.end_id.clone()),
        Some("b".to_owned()),
        "the dragged end binds to the shape it was dropped on"
    );
}

#[test]
fn group_and_ungroup_are_each_one_undo_step() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 500.0, 300.0));
    s.selected = vec!["a".into(), "b".into()];
    let mut tx = Tx::default();
    let before = s.store.revision;
    s.run(Command::Group, &mut tx);
    assert_eq!(s.store.revision, before + 1);
    let group = s.store.document.elements[0].group.clone();
    assert!(group.is_some() && group == s.store.document.elements[1].group);
    s.run(Command::Ungroup, &mut tx);
    assert_eq!(s.store.revision, before + 2);
    assert!(s.store.document.elements[0].group.is_none());
}

#[test]
fn lock_excludes_an_element_from_a_fresh_click_and_unlock_restores_it() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let mut tx = Tx::default();
    s.run(Command::Lock, &mut tx);
    assert!(s.store.document.elements[0].locked);
    assert!(s.selected.is_empty(), "locking drops the selection");
    assert!(!s.can(&Command::Lock));
    s.selected = vec!["a".into()];
    s.run(Command::Unlock, &mut tx);
    assert!(!s.store.document.elements[0].locked);
}

#[test]
fn order_commands_move_the_selection_through_the_stack() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 500.0, 300.0));
    s.store.document.elements.push(rect_at("c", 700.0, 300.0));
    let mut tx = Tx::default();
    s.selected = vec!["a".into()];
    s.run(Command::BringToFront, &mut tx);
    assert_eq!(ids(&s), ["b", "c", "a"]);
    s.run(Command::SendToBack, &mut tx);
    assert_eq!(ids(&s), ["a", "b", "c"]);
    s.run(Command::BringForward, &mut tx);
    assert_eq!(ids(&s), ["b", "a", "c"]);
    s.run(Command::SendBackward, &mut tx);
    assert_eq!(ids(&s), ["a", "b", "c"]);
}

fn ids(s: &AppState) -> Vec<String> {
    s.store
        .document
        .elements
        .iter()
        .map(|e| e.id.clone())
        .collect()
}

#[test]
fn align_and_distribute_move_the_selection_but_not_the_rest() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 500.0, 320.0));
    s.store.document.elements.push(rect_at("c", 900.0, 340.0));
    s.selected = vec!["a".into(), "b".into()];
    let mut tx = Tx::default();
    s.run(Command::Align(Align2::Left), &mut tx);
    assert_eq!(s.store.document.elements[1].x, 300.0);
    s.selected = vec!["a".into(), "b".into(), "c".into()];
    s.run(Command::DistributeHorizontal, &mut tx);
    let b = s.store.document.elements[1].x;
    assert!(
        b > s.store.document.elements[0].x && b < s.store.document.elements[2].x,
        "b lands strictly between a and c: {b}"
    );
}

#[test]
fn match_size_and_flip_change_geometry_in_one_step_each() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    let mut b = rect_at("b", 600.0, 300.0);
    b.w = 60.0;
    b.h = 40.0;
    s.store.document.elements.push(b);
    s.selected = vec!["a".into(), "b".into()];
    let mut tx = Tx::default();
    let before = s.store.revision;
    s.run(Command::MatchSize, &mut tx);
    assert_eq!(s.store.revision, before + 1);
    assert_eq!(s.store.document.elements[1].w, 160.0);
    assert_eq!(s.store.document.elements[1].h, 100.0);

    let mut line = Element::new("line", 0.0, 0.0);
    line.id = "l".into();
    line.x = 1000.0;
    line.y = 300.0;
    line.w = 100.0;
    line.h = 50.0;
    line.points = vec![[0.0, 0.0], [100.0, 50.0]];
    s.store.document.elements.push(line);
    s.selected = vec!["l".into()];
    let before = s.store.revision;
    s.run(Command::FlipHorizontal, &mut tx);
    assert_eq!(s.store.revision, before + 1);
    assert_eq!(s.store.document.elements[2].points[1], [0.0, 50.0]);
}

#[test]
fn copy_then_cut_is_one_undo_step_and_the_clipboard_holds_our_format() {
    let clipboard = rune::clipboard::memory();
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let mut rt = rt_for(s);
    rt.use_clipboard(&clipboard);
    rt.key(cmd('c', Mods::default()));
    rt.frame(0.02);
    let copied = clipboard.text().expect("copy wrote to the clipboard");
    assert!(copied.contains("crtalo-clipboard") && copied.contains("\"a\""));
    assert_eq!(
        rt.state.store.document.elements.len(),
        1,
        "copy does not touch the document"
    );
    let revision = rt.state.store.revision;
    rt.key(cmd('x', Mods::default()));
    rt.frame(0.04);
    assert!(rt.state.store.document.elements.is_empty());
    assert_eq!(
        rt.state.store.revision,
        revision + 1,
        "cut is one undo step"
    );
    assert!(rt.state.store.undo());
    assert_eq!(rt.state.store.document.elements.len(), 1);
}

#[test]
fn pasting_our_own_format_inserts_fresh_ids_and_remaps_groups_and_bindings() {
    let mut a = rect_at("a", 300.0, 300.0);
    a.group = Some("g1".into());
    let mut b = rect_at("b", 500.0, 300.0);
    b.group = Some("g1".into());
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    arrow.id = "arrow".into();
    arrow.points = vec![[0.0, 0.0], [10.0, 0.0]];
    arrow.bindings = Some(crate::scene::Bindings {
        start_id: Some("a".into()),
        end_id: Some("outside".into()),
        ..Default::default()
    });
    let json = serde_json::to_string(&serde_json::json!({
        "magic": "crtalo-clipboard",
        "version": 1,
        "elements": [a, b, arrow],
    }))
    .unwrap();
    let mut rt = rt_for(state());
    rt.pointer_move(700.0, 500.0);
    rt.frame(0.0);
    rt.paste_content(rune::ClipboardContent::new(json));
    rt.frame(0.02);
    assert_eq!(
        rt.state.store.document.elements.len(),
        3,
        "every pasted element arrives"
    );
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .all(|e| e.id != "a" && e.id != "b" && e.id != "arrow"),
        "ids are fresh"
    );
    let new_group = rt.state.store.document.elements[0].group.clone();
    assert!(
        new_group.is_some() && new_group == rt.state.store.document.elements[1].group,
        "the group is kept, under a fresh id"
    );
    let pasted_arrow = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.kind == "arrow")
        .unwrap();
    let bindings = pasted_arrow.bindings.as_ref().unwrap();
    assert!(
        bindings.start_id.is_some(),
        "a binding to something also being pasted is remapped"
    );
    assert!(
        bindings.end_id.is_none(),
        "a binding to something outside the paste is dropped"
    );
}

#[test]
fn paste_in_place_keeps_position_and_paste_style_copies_only_the_style() {
    let mut source = rect_at("a", 300.0, 300.0);
    source.style.stroke = "#ff0000".into();
    let json = serde_json::to_string(&serde_json::json!({
        "magic": "crtalo-clipboard",
        "version": 1,
        "elements": [source],
    }))
    .unwrap();
    let mut s = state();
    s.store
        .document
        .elements
        .push(rect_at("target", 800.0, 300.0));
    let mut rt = rt_for(s);
    rt.state.paste_intent = PasteIntent::InPlace;
    rt.paste_content(rune::ClipboardContent::new(json.clone()));
    rt.frame(0.02);
    let pasted = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id != "target")
        .unwrap();
    assert_eq!(
        pasted.x, 300.0,
        "paste in place keeps the original position"
    );

    rt.state.selected = vec!["target".into()];
    rt.state.paste_intent = PasteIntent::Style;
    rt.paste_content(rune::ClipboardContent::new(json));
    rt.frame(0.04);
    let target = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "target")
        .unwrap();
    assert_eq!(
        target.style.stroke, "#ff0000",
        "paste style changed only the style"
    );
    assert_eq!(target.x, 800.0, "never its position");
}

#[test]
fn pasting_plain_text_from_another_app_becomes_a_text_element() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 400.0);
    rt.frame(0.0);
    rt.paste("a note from somewhere else");
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.elements.len(), 1);
    let e = &rt.state.store.document.elements[0];
    assert_eq!(e.kind, "text");
    assert_eq!(e.label.as_deref(), Some("a note from somewhere else"));
}

#[test]
fn copy_all_then_paste_round_trips_with_fresh_bound_elements_as_one_undo_step() {
    let clipboard = rune::clipboard::memory();
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 600.0, 300.0));
    let mut arrow = Element::new("arrow", 460.0, 350.0);
    arrow.id = "arrow".into();
    arrow.points = vec![[0.0, 0.0], [140.0, 0.0]];
    arrow.bindings = Some(crate::scene::Bindings {
        start_id: Some("a".into()),
        end_id: Some("b".into()),
        ..Default::default()
    });
    s.store.document.elements.push(arrow);
    let mut rt = rt_for(s);
    rt.use_clipboard(&clipboard);
    rt.key(cmd('a', Mods::default()));
    rt.frame(0.01);
    rt.key(cmd('c', Mods::default()));
    rt.frame(0.02);
    let copied = clipboard
        .text()
        .expect("copy wrote to the clipboard")
        .to_string();
    let revision = rt.state.store.revision;
    rt.pointer_move(1000.0, 600.0);
    rt.frame(0.03);
    rt.paste_content(rune::ClipboardContent::new(copied));
    rt.frame(0.04);

    let doc = &rt.state.store.document;
    assert_eq!(doc.elements.len(), 6, "three more elements arrive");
    assert_eq!(
        rt.state.store.revision,
        revision + 1,
        "paste is one undo step"
    );
    let pasted: Vec<&Element> = doc.elements[3..].iter().collect();
    assert!(
        pasted
            .iter()
            .all(|e| !["a", "b", "arrow"].contains(&e.id.as_str())),
        "fresh ids"
    );
    assert_eq!(
        rt.state.selected.len(),
        3,
        "the pasted elements are selected"
    );
    assert!(
        rt.state
            .selected
            .iter()
            .all(|id| pasted.iter().any(|e| &e.id == id))
    );
    let new_a = pasted.iter().find(|e| e.kind == "rect").unwrap();
    assert!(
        new_a.x != 300.0 || new_a.y != 300.0,
        "offset from the originals"
    );
    let new_arrow = pasted.iter().find(|e| e.kind == "arrow").unwrap();
    let b = new_arrow.bindings.as_ref().unwrap();
    let start = b.start_id.as_ref().expect("start stays bound");
    let end = b.end_id.as_ref().expect("end stays bound");
    assert!(pasted.iter().any(|e| &e.id == start && e.kind == "rect"));
    assert!(pasted.iter().any(|e| &e.id == end && e.kind == "rect"));
    assert!(rt.state.store.undo());
    assert_eq!(
        rt.state.store.document.elements.len(),
        3,
        "undo returns to before the paste"
    );
}

#[test]
fn paste_falls_back_to_the_last_copy_in_this_window_when_the_clipboard_is_empty() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let mut rt = rt_for(s);
    rt.key(cmd('c', Mods::default()));
    rt.frame(0.01);
    rt.pointer_move(900.0, 500.0);
    rt.frame(0.02);
    rt.paste_content(rune::ClipboardContent::new(String::new()));
    rt.frame(0.03);
    assert_eq!(
        rt.state.store.document.elements.len(),
        2,
        "the copied rectangle is pasted"
    );
    assert_eq!(rt.state.selected.len(), 1);
    assert_ne!(rt.state.selected[0], "a");
}

#[test]
fn pasting_mermaid_becomes_one_diagram_block_and_shapes_stay_one_choice_away() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 400.0);
    rt.frame(0.0);
    rt.paste("flowchart LR\n  A[Start] --> B[End]");
    rt.frame(0.02);
    let elements = &rt.state.store.document.elements;
    assert_eq!(elements.len(), 1, "the Mermaid paste is one block");
    let block = &elements[0];
    assert_eq!(block.kind, "diagram");
    assert_eq!(
        block.diagram.as_ref().unwrap().text,
        "flowchart LR\n  A[Start] --> B[End]"
    );
    assert_eq!(rt.state.selected, vec![block.id.clone()]);
    let choice = rt.state.live_paste_choice().expect("the chooser opens");
    assert_eq!(
        choice.chosen,
        crate::import::Format::DiagramBlock(crate::scene::DiagramLang::Mermaid)
    );
    assert_eq!(
        choice
            .alternatives()
            .into_iter()
            .map(|(label, _)| label)
            .collect::<Vec<_>>(),
        ["Diagram block", "Shapes", "Code", "Text"]
    );

    rt.state.choose_paste(crate::import::Format::Mermaid);
    rt.frame(0.04);
    let elements = &rt.state.store.document.elements;
    assert!(
        elements.iter().any(|e| e.kind == "arrow"),
        "the loose Shapes reading draws the arrow"
    );
    assert!(elements.iter().all(|e| e.kind != "diagram"));
    assert!(elements.len() >= 3, "both boxes and the arrow arrive");
    assert_eq!(
        rt.state.selected.len(),
        elements.len(),
        "everything shapes pasted is selected"
    );
    assert!(rt.state.store.undo());
    assert!(
        rt.state.store.document.elements.is_empty(),
        "one undo goes back before the paste"
    );
}

#[test]
fn the_paste_chooser_rereads_the_paste_in_one_undo_step_and_dismisses_on_escape() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 400.0);
    rt.frame(0.0);
    rt.paste("flowchart LR\n  A[Start] --> B[End]");
    rt.frame(0.02);
    let choice = rt
        .state
        .paste_choice
        .clone()
        .expect("the chooser opens after a paste");
    assert_eq!(
        choice.chosen,
        crate::import::Format::DiagramBlock(crate::scene::DiagramLang::Mermaid)
    );
    let rows: Vec<&str> = choice.alternatives().iter().map(|(l, _)| *l).collect();
    assert_eq!(rows, ["Diagram block", "Shapes", "Code", "Text"]);

    rt.state.choose_paste(crate::import::Format::Text);
    rt.frame(0.04);
    assert_eq!(
        rt.state.store.document.elements.len(),
        1,
        "the text reading replaces the shapes"
    );
    assert_eq!(rt.state.store.document.elements[0].kind, "text");
    assert_eq!(
        rt.state.paste_choice.as_ref().unwrap().chosen,
        crate::import::Format::Text
    );
    assert!(rt.state.store.undo());
    assert!(
        rt.state.store.document.elements.is_empty(),
        "one undo goes back to before the paste"
    );

    rt.paste("flowchart LR\n  A[Start] --> B[End]");
    rt.frame(0.06);
    assert!(rt.state.paste_choice.is_some());
    rt.key(key(Key::Escape));
    rt.frame(0.08);
    assert!(
        rt.state.paste_choice.is_none(),
        "Escape dismisses the chooser"
    );
}

#[test]
fn a_reading_that_does_not_fit_leaves_the_paste_in_place() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 400.0);
    rt.frame(0.0);
    // Fill the drawing to one element short of the limit, so a one-element paste still fits.
    rt.state.insert("rect");
    let mut template = rt.state.store.document.elements[0].clone();
    // Clean filler boxes so 9,999 of them do not spend minutes generating hand-ink outlines.
    template.hand = None;
    while rt.state.store.document.elements.len() < 9_999 {
        let mut e = template.clone();
        e.id = format!("filler-{}", rt.state.store.document.elements.len());
        rt.state.store.document.elements.push(e);
    }
    rt.paste("Shopping list for the week");
    rt.frame(0.02);
    let choice = rt
        .state
        .paste_choice
        .clone()
        .expect("the chooser opens after a paste");
    assert_eq!(rt.state.store.document.elements.len(), 10_000);

    // The chooser's source is swapped for a diagram that needs more room than is left. Building
    // 10,000 elements can outlast the chooser's 8 second lifetime on a busy machine, so its clock
    // is set a minute ahead (elapsed time saturates at zero until then): this test is about room,
    // not time, and restarting the clock was not enough when the reading itself ran past it.
    let live = rt.state.paste_choice.as_mut().unwrap();
    live.text = "flowchart LR\n  A[Start] --> B[End]".into();
    live.shown = std::time::Instant::now() + std::time::Duration::from_secs(60);
    rt.state.choose_paste(crate::import::Format::Mermaid);
    rt.frame(0.04);

    assert_eq!(
        rt.state.store.document.elements.len(),
        10_000,
        "a refused reading removes nothing"
    );
    assert!(
        choice
            .ids
            .iter()
            .all(|id| rt.state.store.document.elements.iter().any(|e| &e.id == id)),
        "the pasted element is still there"
    );
    assert_eq!(
        rt.state.error.as_deref(),
        Some("Imported content is invalid"),
        "the refusal is shown"
    );
    let kept = rt
        .state
        .paste_choice
        .as_ref()
        .expect("the chooser stays open on the paste");
    assert_eq!(kept.chosen, choice.chosen);
    assert_eq!(kept.ids, choice.ids);
    assert!(rt.state.live_paste_choice().is_some());
}

#[test]
fn an_edit_after_a_paste_closes_the_chooser() {
    let mut rt = rt_for(state());
    rt.paste("flowchart LR\n  A[Start] --> B[End]");
    rt.frame(0.02);
    assert!(rt.state.paste_choice.is_some());
    rt.state.insert("rect");
    rt.frame(0.04);
    assert!(rt.state.paste_choice.is_none());
}

#[test]
fn a_pasted_picture_is_stored_and_placed_within_the_view_at_its_ratio() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    let image = rune::ClipboardImage::from_png(png(4000)).unwrap();
    rt.paste_content(rune::ClipboardContent::new(String::new()).with_image(image));
    rt.frame(0.02);
    let e = &rt.state.store.document.elements[0];
    let data = e.image.as_ref().expect("an image element");
    assert_eq!(e.kind, "image");
    assert!(
        rt.state.assets.load(&data.asset).is_ok(),
        "the picture is stored beside the drawing"
    );
    assert!(
        e.w <= 1200.0 * 0.7 + 0.5 && e.h <= 800.0 * 0.7 + 0.5,
        "at most 70% of the view"
    );
    assert!((e.w / e.h - 1.0).abs() < 0.001, "the ratio is kept");
    assert_eq!(rt.state.selected, vec![e.id.clone()]);
}

#[test]
fn pasted_or_dropped_files_become_pictures_code_or_a_status_message() {
    let dir = test_directory("paste-files");
    std::fs::create_dir_all(&dir).unwrap();
    let picture = dir.join("shot.png");
    std::fs::write(&picture, png(32)).unwrap();
    let source = dir.join("main.rs");
    std::fs::write(&source, "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
    let binary = dir.join("tool.exe");
    std::fs::write(&binary, b"MZ\0\0").unwrap();
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    rt.paste_content(rune::ClipboardContent::new(String::new()).with_files([picture.clone()]));
    rt.frame(0.02);
    assert_eq!(
        rt.state.store.document.elements.last().unwrap().kind,
        "image"
    );
    rt.state
        .paste_files(std::slice::from_ref(&source), [700.0, 300.0]);
    rt.frame(0.04);
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .any(|e| e.kind == "code"),
        "source becomes a code card"
    );
    let before = rt.state.store.document.elements.len();
    rt.state
        .paste_files(std::slice::from_ref(&binary), [700.0, 300.0]);
    rt.frame(0.06);
    assert_eq!(
        rt.state.store.document.elements.len(),
        before,
        "other files add nothing"
    );
    assert!(
        rt.state.status.contains("tool.exe"),
        "and the status says why"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_chooser_closes_on_undo_redo_document_switch_and_when_its_elements_go() {
    let code = "fn main() {\n    let total: i32 = (1..=10).sum();\n    println!(\"{total}\");\n}";
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 400.0);
    rt.frame(0.0);
    rt.paste(code);
    rt.frame(0.02);
    assert!(rt.state.live_paste_choice().is_some(), "the chooser opens");

    rt.key(cmd('z', Mods::default()));
    rt.frame(0.04);
    assert!(rt.state.live_paste_choice().is_none(), "undo closes it");
    assert!(rt.state.paste_choice.is_none());
    rt.key(cmd('z', Mods::default()));
    rt.frame(0.06);
    assert!(rt.state.store.document.elements.is_empty());

    rt.paste(code);
    rt.frame(0.08);
    rt.state.undo(true);
    rt.frame(0.1);
    assert!(rt.state.paste_choice.is_none(), "redo closes it too");

    rt.state.paste_choice = None;
    rt.paste(code);
    rt.frame(0.12);
    rt.state
        .perform_document_action(DocumentAction::New)
        .unwrap();
    rt.frame(0.14);
    assert!(
        rt.state.paste_choice.is_none(),
        "a document switch closes it"
    );

    rt.paste(code);
    rt.frame(0.16);
    assert!(rt.state.live_paste_choice().is_some());
    rt.state.store.document.elements.clear();
    rt.frame(0.18);
    assert!(
        rt.state.live_paste_choice().is_none(),
        "no elements, no chooser"
    );
}

#[test]
fn the_chooser_expires_on_its_own_clock_without_input() {
    let mut rt = rt_for(state());
    rt.paste("fn main() {\n    let total: i32 = (1..=10).sum();\n    println!(\"{total}\");\n}");
    rt.frame(0.02);
    assert!(rt.state.live_paste_choice().is_some());
    rt.state.paste_choice.as_mut().unwrap().shown -=
        crate::app::paste::CHOOSER_LIFETIME + std::time::Duration::from_millis(1);
    assert!(rt.state.prune_paste_choice(), "the timer closes it");
    assert!(rt.state.paste_choice.is_none());
}

#[test]
fn a_mermaid_pie_becomes_a_block_and_its_chart_reading_is_one_choice_away() {
    let mut rt = rt_for(state());
    rt.paste("pie title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85");
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.elements.len(), 1);
    let e = &rt.state.store.document.elements[0];
    assert_eq!(e.kind, "diagram", "a Mermaid pie pastes as one block");
    let choice = rt.state.live_paste_choice().unwrap();
    let rows: Vec<&str> = choice.alternatives().iter().map(|(l, _)| *l).collect();
    assert_eq!(rows, ["Diagram block", "Shapes", "Code", "Text"]);
    rt.state.choose_paste(crate::import::Format::Mermaid);
    rt.frame(0.04);
    let e = &rt.state.store.document.elements[0];
    assert_eq!(
        e.kind, "chart",
        "the loose Shapes reading is a native chart"
    );
    rt.state.choose_paste(crate::import::Format::Code);
    rt.frame(0.06);
    let e = &rt.state.store.document.elements[0];
    assert_eq!(e.kind, "code");
    let code = e.code.as_ref().unwrap();
    assert_eq!(code.lang.as_deref(), Some("mermaid"));
    assert_eq!(code.title.as_deref(), Some("Mermaid pie"));
}

#[test]
fn a_mermaid_xychart_becomes_a_native_chart_and_its_code_reading_is_one_choice_away() {
    let mut rt = rt_for(state());
    rt.paste("xychart-beta\n    title \"Revenue\"\n    x-axis [jan, feb, mar]\n    y-axis \"Revenue (in $)\" 4000 --> 11000\n    bar [5000, 6000, 7500]\n    line [5200, 6100, 7000]");
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.elements.len(), 1);
    assert_eq!(
        rt.state.store.document.elements[0].kind, "diagram",
        "a Mermaid xychart pastes as one block"
    );
    let choice = rt.state.live_paste_choice().unwrap();
    let rows: Vec<&str> = choice.alternatives().iter().map(|(l, _)| *l).collect();
    assert_eq!(rows, ["Diagram block", "Shapes", "Code", "Text"]);
    rt.state.choose_paste(crate::import::Format::Mermaid);
    rt.frame(0.04);
    assert_eq!(
        rt.state.store.document.elements[0].kind, "chart",
        "the loose Shapes reading is a native chart"
    );
}

#[test]
fn dropping_a_csv_makes_a_table_and_the_chooser_turns_it_into_a_chart_in_one_undo() {
    let dir = test_directory("drop-csv");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("sales.csv");
    std::fs::write(&file, "Month,Sales\nJan,10\nFeb,14\n").unwrap();
    let mut rt = rt_for(state());
    let revision = rt.state.store.revision;
    rt.state
        .paste_files(std::slice::from_ref(&file), [600.0, 400.0]);
    rt.frame(0.02);
    assert_eq!(
        rt.state.store.revision,
        revision + 1,
        "the drop is one step"
    );
    assert_eq!(rt.state.store.document.elements[0].kind, "table");
    rt.state
        .choose_paste(crate::import::Format::Chart(Some(crate::chart::Kind::Line)));
    rt.frame(0.04);
    assert_eq!(rt.state.store.document.elements.len(), 1);
    assert_eq!(rt.state.store.document.elements[0].kind, "chart");
    assert!(rt.state.store.undo());
    assert!(
        rt.state.store.document.elements.is_empty(),
        "one undo goes back before the drop, as it does for a pasted chart"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn dropping_several_files_is_one_undo_step_and_nothing_overlaps() {
    let dir = test_directory("drop-many");
    std::fs::create_dir_all(&dir).unwrap();
    let big = dir.join("big.png");
    std::fs::write(&big, png(900)).unwrap();
    let small = dir.join("small.png");
    std::fs::write(&small, png(40)).unwrap();
    let source = dir.join("main.rs");
    std::fs::write(&source, "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
    let mut rt = rt_for(state());
    let revision = rt.state.store.revision;
    rt.state.paste_files(
        &[big.clone(), small.clone(), source.clone()],
        [600.0, 400.0],
    );
    rt.frame(0.02);
    assert_eq!(
        rt.state.store.revision,
        revision + 1,
        "one drop is one undo step"
    );
    let placed: Vec<Element> = rt.state.store.document.elements.clone();
    assert_eq!(placed.len(), 3);
    assert_eq!(rt.state.selected.len(), 3);
    for (i, a) in placed.iter().enumerate() {
        for b in &placed[i + 1..] {
            let apart =
                a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
            assert!(apart, "{} and {} overlap", a.kind, b.kind);
        }
    }
    assert!(rt.state.store.undo());
    assert!(rt.state.store.document.elements.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_dropped_file_lands_where_it_was_dropped_not_where_the_pointer_last_was() {
    let dir = test_directory("drop-point");
    std::fs::create_dir_all(&dir).unwrap();
    let picture = dir.join("shot.png");
    std::fs::write(&picture, png(32)).unwrap();
    let mut rt = rt_for(state());
    // Panned and zoomed, so a window point and its world point differ.
    rt.update(|s, _| {
        s.store.document.viewport = Viewport {
            pan_x: 100.0,
            pan_y: 50.0,
            zoom: 2.0,
        }
    });
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    // Files from another app never send the pointer anywhere: the drag enters and drops at
    // its own point, while the last pointer event stays at (400, 300).
    rt.drag_files(vec![picture.clone()], Some((800.0, 500.0)));
    rt.drop_files(vec![picture.clone()], Some((800.0, 500.0)));
    rt.frame(1.0 / 60.0);
    let placed = rt.state.store.document.elements.last().unwrap();
    assert_eq!(placed.kind, "image");
    // Centred on the world point of the drop, (350, 225), not of the pointer, (150, 125).
    let centre = [placed.x + placed.w / 2.0, placed.y + placed.h / 2.0];
    assert!(
        (centre[0] - 350.0).abs() < 0.5 && (centre[1] - 225.0).abs() < 0.5,
        "dropped at {centre:?}, expected the drop's world point [350, 225]"
    );
    // A drop the platform gives no position for goes where the pointer last was: (150, 125).
    rt.drop_files(vec![picture.clone()], None);
    rt.frame(1.0 / 60.0);
    let placed = rt.state.store.document.elements.last().unwrap();
    let centre = [placed.x + placed.w / 2.0, placed.y + placed.h / 2.0];
    assert!(
        (centre[0] - 150.0).abs() < 0.5 && (centre[1] - 125.0).abs() < 0.5,
        "without a position, dropped at {centre:?}, expected the pointer's world point [150, 125]"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn covered(rects: &[[f32; 4]], p: [f32; 2]) -> bool {
    rects
        .iter()
        .any(|r| p[0] > r[0] && p[0] < r[2] && p[1] > r[1] && p[1] < r[3])
}

#[test]
fn files_dropped_over_the_toolbar_or_a_panel_land_on_the_canvas_beside_them() {
    let dir = test_directory("drop-over-chrome");
    std::fs::create_dir_all(&dir).unwrap();
    let picture = dir.join("shot.png");
    std::fs::write(&picture, png(32)).unwrap();
    let mut rt = rt_for(state());
    rt.frame(0.0);
    let toolbar = rt.state.chrome.borrow().clone();
    assert!(
        covered(&toolbar, [600.0, 40.0]),
        "the toolbar is not a recorded panel: {toolbar:?}"
    );
    // Dropped on the toolbar, the picture goes beside it, not under it.
    rt.drop_files(vec![picture.clone()], Some((600.0, 40.0)));
    rt.frame(1.0 / 60.0);
    let placed = rt.state.store.document.elements.last().unwrap().clone();
    assert_eq!(placed.kind, "image");
    let centre = rt
        .state
        .world_to_screen(placed.x + placed.w / 2.0, placed.y + placed.h / 2.0);
    let chrome = rt.state.chrome.borrow().clone();
    assert!(
        !covered(&chrome, centre),
        "dropped under the chrome at {centre:?}"
    );
    assert!(
        (centre[0] - 600.0).abs() < 1.0 && (centre[1] - 40.0).abs() < 40.0,
        "far from the drop: {centre:?}"
    );

    // A selected rectangle shows the style panel on the left. Dropped on that panel, the picture
    // goes to the nearest free point beside it.
    rt.update(|s, _| {
        s.store.document.elements.push(rect_at("a", 300.0, 300.0));
        s.selected = vec!["a".into()];
    });
    rt.frame(0.0);
    let panels = rt.state.chrome.borrow().clone();
    assert!(
        panels
            .iter()
            .any(|r| (r[0] - 20.0).abs() < 1.0 && (r[1] - 130.0).abs() < 1.0),
        "no style panel at (20, 130): {panels:?}"
    );
    rt.drop_files(vec![picture.clone()], Some((60.0, 300.0)));
    rt.frame(1.0 / 60.0);
    let placed = rt.state.store.document.elements.last().unwrap().clone();
    let centre = rt
        .state
        .world_to_screen(placed.x + placed.w / 2.0, placed.y + placed.h / 2.0);
    let chrome = rt.state.chrome.borrow().clone();
    assert!(
        !covered(&chrome, centre),
        "dropped under the style panel at {centre:?}"
    );
    // The nearest visible point is in the strip left of the panel here: near the drop, in the window.
    assert!(
        centre[0] >= 0.0 && centre[0] <= 1200.0 && centre[1] >= 0.0 && centre[1] <= 800.0,
        "outside the window: {centre:?}"
    );
    assert!(
        (centre[0] - 60.0).hypot(centre[1] - 300.0) < 80.0,
        "far from the drop: {centre:?}"
    );

    // A drop over open canvas is still placed where it was dropped.
    rt.drop_files(vec![picture.clone()], Some((700.0, 500.0)));
    rt.frame(1.0 / 60.0);
    let placed = rt.state.store.document.elements.last().unwrap().clone();
    let centre = rt
        .state
        .world_to_screen(placed.x + placed.w / 2.0, placed.y + placed.h / 2.0);
    assert!(
        (centre[0] - 700.0).abs() < 0.5 && (centre[1] - 500.0).abs() < 0.5,
        "{centre:?}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn diagonal_freehand(id: &str, x: f32, y: f32) -> Element {
    let mut e = Element::new("freehand", x + 100.0, y);
    e.id = id.into();
    e.x = x;
    e.y = y;
    e.w = 200.0;
    e.h = 0.0;
    e.points = (0..=10).map(|i| [i as f32 * 20.0, 0.0]).collect();
    e
}

#[test]
fn the_eraser_removes_a_whole_stroke_it_touches_in_one_step() {
    let mut s = state();
    s.store
        .document
        .elements
        .push(diagonal_freehand("a", 300.0, 400.0));
    s.store
        .document
        .elements
        .push(diagonal_freehand("b", 300.0, 600.0));
    s.tool = Tool::Eraser;
    let revision = s.store.revision;
    let mut rt = rt_for(s);
    rt.pointer_down(360.0, 400.0);
    rt.pointer_move(380.0, 400.0);
    rt.pointer_up(380.0, 400.0);
    rt.frame(0.02);
    assert_eq!(ids(&rt.state), ["b"]);
    assert_eq!(rt.state.store.revision, revision + 1);
    assert!(rt.state.store.undo());
    assert_eq!(ids(&rt.state).len(), 2);
}

#[test]
fn the_eraser_end_of_a_pen_erases_whatever_tool_is_selected_and_the_tool_stays() {
    let mut s = state();
    s.store
        .document
        .elements
        .push(diagonal_freehand("a", 300.0, 400.0));
    s.tool = Tool::Pen;
    let mut rt = rt_for(s);
    crate::tablet::set_eraser_for_test(Some(true));
    rt.pointer_down(360.0, 400.0);
    rt.pointer_move(380.0, 400.0);
    rt.pointer_up(380.0, 400.0);
    rt.frame(0.02);
    assert!(
        ids(&rt.state).is_empty(),
        "the eraser end removed the stroke"
    );
    assert_eq!(rt.state.tool, Tool::Pen, "the selected tool is unchanged");
    crate::tablet::set_eraser_for_test(None);
    rt.pointer_down(360.0, 600.0);
    rt.pointer_move(380.0, 600.0);
    rt.pointer_up(380.0, 600.0);
    rt.frame(0.02);
    assert_eq!(
        rt.state.store.document.elements.len(),
        1,
        "with the eraser end up, the pen draws again"
    );
}

#[test]
fn shift_held_the_eraser_splits_a_stroke_instead_of_removing_it() {
    let mut s = state();
    s.store
        .document
        .elements
        .push(diagonal_freehand("a", 300.0, 500.0));
    s.tool = Tool::Eraser;
    let revision = s.store.revision;
    let mut rt = rt_for(s);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    rt.pointer_down(400.0, 500.0);
    rt.pointer_up(400.0, 500.0);
    rt.frame(0.02);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
    assert_eq!(
        rt.state.store.document.elements.len(),
        2,
        "the stroke splits in two"
    );
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .all(|e| e.kind == "freehand")
    );
    assert_eq!(rt.state.store.revision, revision + 1, "still one undo step");
}

#[test]
fn the_hand_tool_pans_the_viewport_without_touching_the_document() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.tool = Tool::Hand;
    let revision = s.store.revision;
    let mut rt = rt_for(s);
    rt.pointer_down(400.0, 400.0);
    rt.pointer_move(460.0, 440.0);
    rt.pointer_up(460.0, 440.0);
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.viewport.pan_x, 60.0);
    assert_eq!(rt.state.store.document.viewport.pan_y, 40.0);
    assert_eq!(
        rt.state.store.revision, revision,
        "panning is not an undoable edit"
    );
}

#[test]
fn the_laser_leaves_a_fading_trail_without_touching_the_document() {
    let mut s = state();
    s.quick_start_dismissed = true;
    s.tool = Tool::Laser;
    let revision = s.store.revision;
    let mut rt = rt_for(s);
    rt.pointer_down(400.0, 400.0);
    rt.pointer_move(500.0, 420.0);
    rt.pointer_up(500.0, 420.0);
    rt.frame(0.02);
    assert!(rt.state.laser_trail.len() >= 2);
    assert!(rt.state.store.document.elements.is_empty());
    assert_eq!(rt.state.store.revision, revision);
}

#[test]
fn the_laser_pointer_leaves_a_trail_without_panning_the_view() {
    let mut s = state();
    s.quick_start_dismissed = true;
    s.tool = Tool::Laser;
    let view = s.store.document.viewport.clone();
    let revision = s.store.revision;
    let mut rt = rt_for(s);
    rt.pointer_down(400.0, 400.0);
    rt.pointer_move(500.0, 420.0);
    rt.pointer_move(700.0, 500.0);
    rt.pointer_up(700.0, 500.0);
    rt.frame(0.02);
    assert!(
        rt.state.laser_trail.len() >= 3,
        "the trail follows the pointer drag: {:?}",
        rt.state.laser_trail.len()
    );
    assert_eq!(
        rt.state.store.document.viewport.pan_x, view.pan_x,
        "the laser is a pointer, not the move hand"
    );
    assert_eq!(
        rt.state.store.document.viewport.pan_y, view.pan_y,
        "the laser is a pointer, not the move hand"
    );
    assert_eq!(rt.state.store.revision, revision, "the laser edits nothing");
}

#[test]
fn the_eyedropper_picks_up_an_elements_stroke_colour() {
    let mut s = state();
    let mut a = rect_at("a", 300.0, 300.0);
    a.style.stroke = "#112233".into();
    s.store.document.elements.push(a);
    s.tool = Tool::Eyedropper;
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    assert_eq!(rt.state.defaults.stroke, "#112233");
    assert!(
        rt.state.tool == Tool::Select,
        "the eyedropper is a one-shot pick"
    );
}

#[test]
fn a_pen_stroke_held_still_at_its_end_snaps_to_a_line() {
    let mut s = state();
    s.tool = Tool::Pen;
    // Hold-to-shape is opt-in and off by default; without this the held stroke
    // would stay freehand.
    s.set_hold_to_shape(true);
    let mut rt = rt_for(s);
    rt.pointer_down(300.0, 500.0);
    for x in [
        320.0, 340.0, 360.0, 380.0, 400.0, 420.0, 450.0, 480.0, 500.0,
    ] {
        rt.pointer_move(x, 500.0);
    }
    rt.frame(0.02);
    std::thread::sleep(std::time::Duration::from_millis(480));
    rt.pointer_up(500.0, 500.0);
    rt.frame(0.04);
    assert_eq!(rt.state.store.document.elements.len(), 1);
    assert_eq!(rt.state.store.document.elements[0].kind, "line");
    assert_eq!(
        rt.state.tool,
        Tool::Pen,
        "conversion returns to Pen rather than leaving Select active"
    );
}

#[test]
fn ai_panel_opens_as_draw_or_tidy_and_escape_closes_it_without_stopping_a_run() {
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Command('k'),
        mods: Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.frame(0.016);
    assert!(rt.state.ai_panel.open);
    assert_eq!(rt.state.prompt.text, "", "the prompt starts empty");
    rt.key(key(Key::Escape));
    rt.frame(0.016);
    assert!(!rt.state.ai_panel.open);

    rt.state.show_prompt();
    assert!(rt.state.ai_panel.open);
    assert!(rt.state.prompt.text.is_empty());

    // Escape with a run in progress closes the panel but leaves the run alone.
    start_job_for(&mut rt.state, "ses_running");
    rt.key(key(Key::Escape));
    rt.frame(0.016);
    assert!(!rt.state.ai_panel.open);
    assert_eq!(active_of(&rt.state), Some("ses_running"));
}

#[test]
fn plain_escape_never_stops_ai_jobs_and_shift_escape_stops_the_newest_job() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 0.0, 0.0));
    s.selected = vec!["a".into()];
    s.tool = Tool::Rect;
    let mut rt = Runtime::new(
        s,
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    start_job_in(
        &mut rt.state,
        "ses_one",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );
    start_job_in(
        &mut rt.state,
        "ses_two",
        crate::claims::Area::Region([400.0, 400.0, 550.0, 550.0]),
    );
    assert_eq!(rt.state.working_jobs(), 2);

    // Repeated plain Escape presses clear selection and tool without cancelling AI jobs.
    for _ in 0..4 {
        rt.key(key(Key::Escape));
        rt.frame(0.016);
    }
    assert!(rt.state.selected.is_empty());
    assert_eq!(rt.state.tool, Tool::Select);
    assert_eq!(rt.state.working_jobs(), 2);

    // Shift+Escape stops only the newest working job; a second Shift+Escape stops the other.
    let shift_esc = KeyEvent {
        key: Key::Escape,
        mods: Mods {
            shift: true,
            ..Default::default()
        },
    };
    rt.key(shift_esc.clone());
    rt.frame(0.016);
    assert_eq!(rt.state.working_jobs(), 1);
    assert_eq!(active_of(&rt.state), Some("ses_one"));

    rt.key(shift_esc);
    rt.frame(0.016);
    assert_eq!(rt.state.working_jobs(), 0);
    assert_eq!(active_of(&rt.state), None);
}

#[test]
fn shift_escape_inside_the_ai_prompt_stops_the_job_without_closing_the_panel() {
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.state.show_prompt();
    rt.frame(0.016);
    assert!(rt.state.ai_panel.open);
    assert!(rt.state.prompt.focused);

    start_job_for(&mut rt.state, "ses_focused");
    assert_eq!(rt.state.working_jobs(), 1);

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods {
            shift: true,
            ..Default::default()
        },
    });
    rt.frame(0.016);
    assert!(rt.state.ai_panel.open);
    assert_eq!(rt.state.working_jobs(), 0);
}

#[test]
fn a_run_shows_its_strokes_on_the_canvas_before_it_finishes_and_commits_nothing() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("frozen", 0.0, 0.0));
    s.store = Store::new(doc).unwrap();
    start_job_for(&mut s, "ses_live");
    let mut stroke = rect_at("ai-1", 100.0, 100.0);
    stroke.stage = Some(crate::scene::Stage::Contour);
    s.tx.send(Event::Stage {
        session_id: "ses_live".into(),
        stage: crate::scene::Stage::Construct,
    })
    .unwrap();
    s.tx.send(Event::Strokes {
        session_id: "ses_live".into(),
        elements: vec![stroke.clone()],
        removed_ids: vec![],
        stage: Some(crate::scene::Stage::Contour),
    })
    .unwrap();
    s.tx.send(Event::Look {
        session_id: "ses_live".into(),
        world: [100.0, 100.0, 240.0, 160.0],
    })
    .unwrap();
    s.poll(&mut Tx::default());

    let preview = s
        .preview
        .as_ref()
        .expect("staged strokes show on the canvas");
    assert!(preview.elements.iter().any(|e| e.id == "ai-1"));
    assert!(preview.elements.iter().any(|e| e.id == "frozen"));
    assert_eq!(
        s.store.document.elements.len(),
        1,
        "nothing is committed yet"
    );
    assert_eq!(s.jobs[0].run.stage, Some(crate::scene::Stage::Contour));
    assert_eq!(s.jobs[0].run.looked, Some([100.0, 100.0, 240.0, 160.0]));

    // A later call that changes the same stroke replaces it rather than adding a second one.
    let mut moved = stroke.clone();
    moved.x = 300.0;
    s.tx.send(Event::Strokes {
        session_id: "ses_live".into(),
        elements: vec![moved],
        removed_ids: vec![],
        stage: None,
    })
    .unwrap();
    s.poll(&mut Tx::default());
    let preview = s.preview.as_ref().unwrap();
    assert_eq!(
        preview.elements.iter().filter(|e| e.id == "ai-1").count(),
        1
    );
    assert_eq!(
        preview.elements.iter().find(|e| e.id == "ai-1").unwrap().x,
        300.0
    );

    // Events from another session are ignored.
    s.tx.send(Event::Stage {
        session_id: "ses_other".into(),
        stage: crate::scene::Stage::Finish,
    })
    .unwrap();
    s.poll(&mut Tx::default());
    assert_eq!(s.jobs[0].run.stage, Some(crate::scene::Stage::Contour));

    // Failure ends the run's view: nothing staged is left, and nothing was committed.
    s.tx.send(Event::Failed {
        session_id: "ses_live".into(),
        message: "boom".into(),
    })
    .unwrap();
    s.poll(&mut Tx::default());
    assert!(s.preview.is_none());
    assert!(s.jobs[0].run.staged.is_empty());
    assert_eq!(s.store.document.elements.len(), 1);
}

#[test]
fn stop_and_a_change_to_what_the_run_depends_on_commit_nothing() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("frozen", 0.0, 0.0));
    s.store = Store::new(doc.clone()).unwrap();
    let revision = s.store.revision;

    // Stop: the job's work is dropped, its claim is released and the document keeps its revision.
    let claim = start_job_for(&mut s, "ses_stop");
    s.preview = Some(doc.clone());
    s.stop_job(claim);
    assert_eq!(s.working_jobs(), 0);
    assert!(s.jobs.is_empty());
    assert!(s.claims.iter().next().is_none());
    assert!(s.preview.is_none());
    assert_eq!(s.store.revision, revision);

    // A person's edit outside what the run owns goes ahead while it works.
    let run = start_job_in(
        &mut s,
        "ses_add",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );
    let mut added = s.store.document.clone();
    added.elements.push(rect_at("person", 300.0, 300.0));
    assert!(s.commit(added), "outside the run's region");
    assert_eq!(s.working_jobs(), 1);

    // Moving an element the run owns is refused, the document is unchanged, and the run goes on.
    let mut moved = s.store.document.clone();
    moved.elements[0].x = 500.0;
    assert!(!s.commit(moved));
    assert_eq!(s.error.as_deref(), Some(super::jobs::GUARD_MESSAGE));
    assert_eq!(s.store.document.elements[0].x, 0.0);
    assert_eq!(s.working_jobs(), 1);

    s.stop_job(run);
    assert_eq!(s.status, "AI stopped");
}

#[test]
fn an_edit_elsewhere_during_a_run_keeps_the_run_and_both_changes_land() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("frozen", 0.0, 0.0));
    doc.elements.push(rect_at("other", 500.0, 0.0));
    s.store = Store::new(doc.clone()).unwrap();
    start_job_in(
        &mut s,
        "ses_run",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );

    // The person moves "other" while the run works.
    let mut moved = s.store.document.clone();
    moved.elements[1].x = 600.0;
    s.commit(moved);
    assert_eq!(
        active_of(&s),
        Some("ses_run"),
        "an unrelated edit keeps the run"
    );

    let patch = crate::scene::Patch {
        base_revision: 0,
        operation_id: "p".into(),
        summary: "p".into(),
        delete_ids: vec![],
        upsert_elements: vec![rect_at("ai-new", 300.0, 300.0)],
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    };
    s.tx.send(Event::Finished {
        session_id: "ses_run".into(),
        patch: Some(patch),
    })
    .unwrap();
    s.poll(&mut Tx::default());
    let ids: Vec<&str> = s
        .store
        .document
        .elements
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(ids, ["frozen", "other", "ai-new"]);
    assert_eq!(
        s.store.document.elements[1].x, 600.0,
        "the person's move is kept"
    );
    assert!(s.working_jobs() == 0);
    assert_eq!(s.working_jobs(), 0);
}

#[test]
fn space_pan_does_not_pause_a_running_run() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.tool = Tool::Rect;
    start_job_for(&mut s, "ses_pan");
    let mut rt = rt_for(s);
    rt.key(space());
    rt.frame(0.016);
    rt.pointer_down(400.0, 400.0);
    rt.pointer_move(460.0, 440.0);
    assert_eq!(active_of(&rt.state), Some("ses_pan"));
    rt.pointer_up(460.0, 440.0);
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.viewport.pan_x, 60.0);
    assert_eq!(
        active_of(&rt.state),
        Some("ses_pan"),
        "the run goes on after the pan"
    );
}

#[test]
fn the_run_preview_follows_the_persons_edits_made_during_the_run() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("frozen", 0.0, 0.0));
    doc.elements.push(rect_at("other", 500.0, 0.0));
    s.store = Store::new(doc).unwrap();
    start_job_in(
        &mut s,
        "ses_live",
        crate::claims::Area::Region([-10.0, -10.0, 160.0, 160.0]),
    );
    s.jobs[0].run.staged.push(rect_at("ai-1", 100.0, 100.0));
    s.rebuild_preview();
    s.preview_revision = Some(s.store.revision);

    let mut moved = s.store.document.clone();
    moved.elements[1].x = 600.0;
    s.commit(moved);
    s.poll(&mut Tx::default());

    let preview = s.preview.as_ref().expect("the run is still shown");
    assert_eq!(
        preview.elements.iter().find(|e| e.id == "other").unwrap().x,
        600.0
    );
    assert!(preview.elements.iter().any(|e| e.id == "ai-1"));
}

#[test]
fn follow_up_needs_a_finished_run_and_text() {
    let mut s = state();
    let mut tx = Tx::default();
    s.ai_panel.follow_up = rune::TextEdit::new("make it blue");
    s.send_follow_up(&mut tx);
    assert_eq!(
        s.error.as_deref(),
        Some("Start a request before following up.")
    );
    assert!(s.working_jobs() == 0);
}

#[test]
fn a_follow_up_appears_once_the_run_it_continues_succeeds() {
    let mut s = state();
    start_job_for(&mut s, "ses_ok");
    s.ai_panel.last = Some(("ses_ok".into(), ai::Mode::Tidy));
    assert!(
        !s.can_follow_up(),
        "a working request has nothing to continue yet"
    );
    s.tx.send(Event::Finished {
        session_id: "ses_ok".into(),
        patch: None,
    })
    .unwrap();
    s.poll(&mut Tx::default());
    assert!(s.can_follow_up(), "a finished request can be followed up");
}

#[test]
fn a_failed_run_offers_no_follow_up() {
    let mut s = state();
    start_job_for(&mut s, "ses_broken");
    s.ai_panel.last = Some(("ses_broken".into(), ai::Mode::Tidy));
    s.tx.send(Event::Failed {
        session_id: "ses_broken".into(),
        message: "Cannot discover OpenCode models: OpenCode returned an invalid response".into(),
    })
    .unwrap();
    s.poll(&mut Tx::default());
    assert!(
        !s.can_follow_up(),
        "a failed request leaves nothing to continue; Run is the way back"
    );
}

#[test]
fn take_the_pen_and_pause_do_nothing_without_a_run() {
    let mut s = state();
    s.tool = Tool::Select;
    s.take_over_job(999);
    s.pause_job(999);
    assert_eq!(s.tool, Tool::Select);
    assert!(!s.job_paused(999));
}

#[test]
fn chat_drawing_is_off_by_default_and_the_switch_removes_its_listener_when_off() {
    let mut s = state();
    assert!(s.live.is_none());
    let dir = test_directory("live-switch");
    s.set_live(true, |waker| {
        crate::canvas_api::live::LiveBridge::in_directory(dir.clone(), waker)
    });
    assert!(s.live.as_ref().is_some_and(|l| l.is_enabled()));
    let files = std::fs::read_dir(&dir).unwrap().count();
    assert_eq!(files, 1, "one registration file while on");

    s.set_live(false, |_| unreachable!());
    assert!(s.live.is_none());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_chat_draws_only_while_the_window_is_free_and_its_drawing_commits_once() {
    use crate::canvas_api::live::{LiveEvent, LiveScene};
    use std::sync::mpsc::sync_channel;

    let mut s = state();
    let dir = test_directory("live-chat");
    s.set_live(true, |waker| {
        crate::canvas_api::live::LiveBridge::in_directory(dir.clone(), waker)
    });

    // The chat asks to draw: the window answers with its scene and shows the drawing as a run.
    let (reply, answer) = sync_channel::<Result<LiveScene, String>>(1);
    s.handle_live(LiveEvent::Open {
        draft_id: "draft_1".into(),
        client: "test".into(),
        scope: None,
        wait: false,
        reply,
    });
    assert!(answer.recv().unwrap().is_ok());
    assert!(s.live_drawing());
    assert_eq!(active_of(&s), Some("draft_1"));

    // A second chat is refused while this one draws.
    let (reply, answer) = sync_channel::<Result<LiveScene, String>>(1);
    s.handle_live(LiveEvent::Open {
        draft_id: "draft_2".into(),
        client: "test".into(),
        scope: None,
        wait: false,
        reply,
    });
    assert!(answer.recv().unwrap().is_err());

    // A commit from a drawing that is not the current one changes nothing.
    let (reply, answer) = sync_channel::<Result<u64, String>>(1);
    s.handle_live(LiveEvent::Commit {
        draft_id: "draft_2".into(),
        patch: crate::scene::Patch {
            base_revision: 0,
            operation_id: "op".into(),
            summary: "x".into(),
            delete_ids: vec![],
            upsert_elements: vec![Element::new("rect", 1.0, 1.0)],
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        },
        scope: crate::ai::Scope::default(),
        images: vec![],
        reply,
    });
    assert!(answer.recv().unwrap().is_err());
    assert!(s.store.document.elements.is_empty());

    // Stop ends the chat's drawing and commits nothing.
    s.cancel_ai();
    assert!(!s.live_drawing());
    assert!(s.working_jobs() == 0);
    assert!(s.store.document.elements.is_empty());

    // Switching off while a chat is drawing drops its view.
    let (reply, _answer) = sync_channel::<Result<LiveScene, String>>(1);
    s.handle_live(LiveEvent::Open {
        draft_id: "draft_3".into(),
        client: "test".into(),
        scope: None,
        wait: false,
        reply,
    });
    s.set_live(false, |_| unreachable!());
    assert!(!s.live_drawing());
    assert!(s.working_jobs() == 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_live_library_commit_lands_only_under_the_windows_whole_claim() {
    // The window checks its own claim record at commit, not the scope the
    // commit event carries: a region chat sending a token patch with a
    // whole-drawing scope is refused, a whole chat's identical patch lands.
    use crate::canvas_api::live::{ChatScope, LiveEvent, LiveScene};
    use std::sync::mpsc::sync_channel;

    fn token_patch() -> crate::scene::Patch {
        crate::scene::Patch {
            base_revision: 0,
            operation_id: "chat".into(),
            summary: "token".into(),
            delete_ids: vec![],
            upsert_elements: vec![],
            components: None,
            tokens: Some(vec![crate::components::DesignToken {
                name: "Brand".into(),
                kind: crate::components::TokenKind::Color,
                value: "#112233".into(),
            }]),
            named_styles: None,
            lineage: None,
        }
    }

    let mut s = state();
    s.store = Store::new(Document::default()).unwrap();
    let dir = test_directory("live-library-claim");
    s.set_live(true, |waker| {
        crate::canvas_api::live::LiveBridge::in_directory(dir.clone(), waker)
    });
    let open = |s: &mut AppState, id: &str, scope: Option<ChatScope>| {
        let (reply, answer) = sync_channel::<Result<LiveScene, String>>(1);
        s.handle_live(LiveEvent::Open {
            draft_id: id.into(),
            client: "test".into(),
            scope,
            wait: false,
            reply,
        });
        answer.recv().unwrap().expect("the chat opens");
    };
    let commit = |s: &mut AppState, id: &str| {
        let (reply, answer) = sync_channel::<Result<u64, String>>(1);
        s.handle_live(LiveEvent::Commit {
            draft_id: id.into(),
            patch: token_patch(),
            scope: crate::canvas_api::Scope::everything(),
            images: vec![],
            reply,
        });
        answer.recv().unwrap()
    };

    // A region claim: refused, whatever scope the commit carries.
    open(
        &mut s,
        "draft_region",
        Some(ChatScope::Region([0.0, 0.0, 200.0, 200.0])),
    );
    let refused = commit(&mut s, "draft_region").unwrap_err();
    assert!(refused.contains("whole drawing"), "{refused}");
    assert!(s.store.document.tokens.is_empty(), "nothing landed");
    s.cancel_ai();

    // A whole-drawing claim: the same commit lands as one undo step.
    open(&mut s, "draft_whole", None);
    commit(&mut s, "draft_whole").expect("a whole claim commits the library");
    assert_eq!(s.store.document.tokens.len(), 1);
    assert!(s.store.undo());
    assert!(s.store.document.tokens.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_saved_stamp_is_placed_at_the_pointer_with_fresh_ids() {
    let dir = test_directory("stamp-place");
    let mut s = state();
    s.stamp_dir = Some(dir.clone());
    let mut e = Element::new("rect", 0.0, 0.0);
    e.id = "original".into();
    (e.x, e.y, e.w, e.h) = (300.0, 300.0, 60.0, 40.0);
    s.selected = vec!["original".into()];
    let mut doc = s.store.document.clone();
    doc.elements.push(e);
    s.commit(doc);
    s.selected = vec!["original".into()];

    s.begin_save_stamp();
    assert!(s.modal == Modal::StampName);
    s.stamp_name = rune::TextEdit::new("Box");
    s.confirm_stamp_name();
    assert!(s.modal == Modal::None && s.error.is_none(), "{:?}", s.error);
    assert_eq!(s.stamps.len(), 1);
    let slug = s.stamps[0].slug.clone();

    // Place it at the pointer, with the canvas's own copy left alone.
    s.cursor = Some([500.0, 400.0]);
    let before = s.store.document.elements.len();
    s.insert_stamp(&slug);
    assert_eq!(s.store.document.elements.len(), before + 1);
    let placed = s.store.document.elements.last().expect("placed");
    assert_ne!(placed.id, "original", "fresh id");
    assert_eq!(s.selected, vec![placed.id.clone()]);
    assert!((placed.x + placed.w / 2.0 - 500.0).abs() < 1.0);
    assert!((placed.y + placed.h / 2.0 - 400.0).abs() < 1.0);

    // Rename and delete from the list.
    s.begin_rename_stamp(&slug);
    s.stamp_name = rune::TextEdit::new("Crate");
    s.confirm_stamp_name();
    assert_eq!(s.stamps[0].name, "Crate");
    s.delete_stamp(&s.stamps[0].slug.clone());
    assert!(s.stamps.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_mermaid_diagram_that_cannot_be_shapes_offers_a_picture_row() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 400.0);
    rt.frame(0.0);
    rt.paste("gantt\n  title Plan\n  section Build\n  Design :a1, 2026-01-01, 3d");
    rt.frame(0.02);
    let choice = rt.state.paste_choice.clone().expect("the chooser opens");
    assert_eq!(choice.chosen, crate::import::Format::Code);
    let rows: Vec<&str> = choice.alternatives().iter().map(|(l, _)| *l).collect();
    assert_eq!(rows, ["Picture", "Code", "Text"]);
    assert_eq!(
        crate::app::paste::PasteChoice::row_of(crate::import::Format::Picture),
        "Picture"
    );
}

#[test]
fn a_flowchart_offers_shapes_not_a_picture() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 400.0);
    rt.frame(0.0);
    rt.paste("flowchart LR\n  A[Start] --> B[End]");
    rt.frame(0.02);
    let choice = rt.state.paste_choice.clone().expect("the chooser opens");
    assert_eq!(
        choice.chosen,
        crate::import::Format::DiagramBlock(crate::scene::DiagramLang::Mermaid)
    );
    let rows: Vec<&str> = choice.alternatives().iter().map(|(l, _)| *l).collect();
    assert_eq!(rows, ["Diagram block", "Shapes", "Code", "Text"]);
}

#[test]
fn a_picture_that_cannot_be_drawn_leaves_the_paste_as_it_was() {
    // The drawing runs this program in its picture mode; under the test harness that fails, and
    // the paste must stay a code card with its error shown, not half replaced.
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 400.0);
    rt.frame(0.0);
    rt.paste("pie showData\n  \"Dogs\" : 386\n  \"Cats\" : 85");
    rt.frame(0.02);
    let before = rt.state.store.document.elements.clone();
    rt.state.choose_paste(crate::import::Format::Picture);
    rt.frame(0.04);
    assert_eq!(rt.state.store.document.elements, before);
    assert!(rt.state.error.is_some());
}

#[test]
fn a_video_segment_is_blank_before_its_first_frame_and_the_replay_from_it() {
    let mut document = Document::default();
    let mut stroke = Element::new("freehand", 100.0, 100.0);
    stroke.id = "stroke".into();
    stroke.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]];
    document.elements.push(stroke);
    let plan = crate::replay::ReplayPlan::new(&document, Some(2.0), None);
    assert!(!plan.moment(&document, 1.0, false).elements.is_empty());
    let frame = 1.0 / 30.0;
    // The frame before the segment's first is blank, and keeps the document's paper and viewport.
    let blank = replay_frame(
        &plan,
        None,
        &document,
        1.0 - frame as f32,
        false,
        Some(1.0),
        [1200.0, 800.0],
    );
    assert!(blank.elements.is_empty());
    assert_eq!(blank.meta, document.meta);
    assert_eq!(blank.viewport, document.viewport);
    assert_eq!(blank.version, document.version);
    // From the segment's first frame on, each frame is the replay's own, as a single run draws it.
    for seconds in [1.0, 1.0 + frame as f32, 1.5] {
        let own = plan.moment(&document, seconds, false);
        assert_eq!(
            replay_frame(
                &plan,
                None,
                &document,
                seconds,
                false,
                Some(1.0),
                [1200.0, 800.0]
            ),
            own
        );
        assert_eq!(
            replay_frame(
                &plan,
                None,
                &document,
                seconds,
                false,
                None,
                [1200.0, 800.0]
            ),
            own
        );
    }
    // A clock a rounding error short of the first frame's time is that frame.
    assert_eq!(
        replay_frame(
            &plan,
            None,
            &document,
            1.0 - 1e-5,
            false,
            Some(1.0),
            [1200.0, 800.0]
        ),
        plan.moment(&document, 1.0 - 1e-5, false)
    );
}

#[test]
fn a_timeline_opens_for_editing_and_keeps_its_editor_open_on_error() {
    let mut s = state();
    s.insert_timeline();
    let id = s.selected[0].clone();
    assert!(s.modal == Modal::Text);
    assert_eq!(s.edit_id.as_deref(), Some(id.as_str()));
    s.edit = TextEdit::new("lane a A\ntrack x X\n1990 start x zz");
    s.finish_text(false);
    assert!(s.modal == Modal::Text);
    assert!(
        s.error
            .as_deref()
            .unwrap_or("")
            .contains("line 3: lane zz is not declared")
    );
    s.edit = TextEdit::new("lane a A\ntrack x X\n1990 start x a Born");
    s.finish_text(false);
    assert!(s.modal == Modal::None);
    assert!(s.error.is_none());
    let text = |s: &AppState| {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.timeline.as_ref())
            .map(|t| t.text.clone())
    };
    assert_eq!(
        text(&s).as_deref(),
        Some("lane a A\ntrack x X\n1990 start x a Born")
    );
    assert!(s.store.undo());
    assert_eq!(text(&s).as_deref(), Some(crate::timeline::EXAMPLE));
}

/// A Markdown card at (100, 100) whose text is far taller than the card.
fn long_card(id: &str) -> Element {
    let mut e = Element::new("markdown", 0.0, 0.0);
    e.id = id.into();
    (e.x, e.y, e.w, e.h) = (100.0, 100.0, 420.0, 200.0);
    let text = (0..40)
        .map(|i| format!("Line {i} of the note.\n\n"))
        .collect();
    e.markdown = Some(crate::scene::MarkdownData { text, plain: false });
    e
}

fn wheel_state() -> AppState {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(long_card("md"));
    doc.elements.push(rect_at("box", 700.0, 100.0));
    s.store = Store::new(doc).unwrap();
    s
}

#[test]
fn wheel_over_a_long_markdown_card_scrolls_the_card_and_not_the_canvas() {
    let mut s = wheel_state();
    let before = s.store.document.viewport.clone();
    assert!(s.wheel(WheelEvent::new(0.0, -40.0).at(200.0, 180.0)));
    assert_eq!(s.store.document.viewport, before, "the canvas must not pan");
    assert_eq!(
        s.md_scroll.get("md"),
        Some(&40.0),
        "a negative dy shows what lies lower"
    );
    assert!(!s.store.undo(), "scrolling is not an edit");
    let json = serde_json::to_string(&s.store.document).unwrap();
    assert!(!json.contains("scroll"), "the document keeps no scroll");
}

#[test]
fn wheel_over_a_short_card_or_empty_canvas_pans_as_before() {
    let mut s = wheel_state();
    assert!(s.wheel(WheelEvent::new(5.0, -40.0).at(800.0, 150.0)));
    assert_eq!(s.store.document.viewport.pan_y, -40.0);
    assert_eq!(s.store.document.viewport.pan_x, 5.0);
    assert!(s.md_scroll.is_empty());
    assert!(s.wheel(WheelEvent::new(0.0, 25.0).at(10.0, 10.0)));
    assert_eq!(s.store.document.viewport.pan_y, -15.0);
}

#[test]
fn settings_has_a_connect_button_for_each_agent_on_the_path_and_none_for_opencode() {
    // Only the detected agents get a row. Nothing is pressed, so no agent command can run here.
    let mut rt = rt_for({
        let mut s = state();
        s.guide.testing = false;
        s.modal = Modal::Settings;
        s.settings_section = 3; // Agent connections
        s.setup.agents = vec![crate::agents::Agent::Claude, crate::agents::Agent::Codex];
        s
    });
    rt.frame(0.016);
    assert!(on_screen(&rt, "connect-claude"));
    assert!(on_screen(&rt, "connect-codex"));
    assert!(!on_screen(&rt, "connect-gemini"));
    assert!(!on_screen(&rt, "connect-opencode"));
    assert!(on_screen(&rt, "live-switch"));
}

#[test]
fn the_wheel_scrolls_an_open_dialog_and_leaves_the_canvas_still() {
    let mut s = wheel_state();
    s.modal = Modal::Settings;
    let before = s.store.document.viewport.clone();
    assert!(!s.wheel(WheelEvent::new(0.0, -40.0).at(200.0, 180.0)));
    assert_eq!(
        s.store.document.viewport, before,
        "the dialog takes the wheel"
    );
}

#[test]
fn the_wheel_scrolls_presentation_settings_and_leaves_the_canvas_still() {
    let mut s = wheel_state();
    s.popover = Some(Popover::PresentationSettings);
    let before = s.store.document.viewport.clone();
    assert!(!s.wheel(WheelEvent::new(0.0, -40.0).at(200.0, 180.0)));
    assert_eq!(
        s.store.document.viewport, before,
        "presentation settings takes the wheel"
    );
}

#[test]
fn a_wheel_over_a_side_panel_scrolls_the_panel_and_not_the_canvas() {
    let mut s = wheel_state();
    s.chrome.borrow_mut().push([600.0, 0.0, 900.0, 400.0]);
    let before = s.store.document.viewport.clone();
    assert!(!s.wheel(WheelEvent::new(0.0, -40.0).at(700.0, 200.0)));
    assert_eq!(
        s.store.document.viewport, before,
        "the panel takes the wheel"
    );
    assert!(s.wheel(WheelEvent::new(0.0, -40.0).at(10.0, 10.0)));
    assert_eq!(
        s.store.document.viewport.pan_y, -40.0,
        "the canvas outside still pans"
    );
}

#[test]
fn a_card_at_its_end_lets_the_wheel_pan_the_canvas() {
    let mut s = wheel_state();
    let max = crate::geometry::markdown_max_scroll(&s.store.document.elements[0]);
    s.md_scroll.insert("md".into(), max);
    assert!(s.wheel(WheelEvent::new(0.0, -40.0).at(200.0, 180.0)));
    assert_eq!(s.md_scroll.get("md"), Some(&max), "already at the end");
    assert_eq!(
        s.store.document.viewport.pan_y, -40.0,
        "the canvas moves instead"
    );
    s.md_scroll.insert("md".into(), 0.0);
    assert!(s.wheel(WheelEvent::new(0.0, 40.0).at(200.0, 180.0)));
    assert_eq!(
        s.store.document.viewport.pan_y, 0.0,
        "at the top, scrolling up pans"
    );
}

#[test]
fn ctrl_wheel_zooms_even_over_a_markdown_card() {
    let mut s = wheel_state();
    let zoom = s.store.document.viewport.zoom;
    let mods = Mods {
        ctrl: true,
        ..Default::default()
    };
    assert!(s.wheel(WheelEvent::new(0.0, -100.0).at(200.0, 180.0).mods(mods)));
    assert!(s.store.document.viewport.zoom != zoom, "ctrl+wheel zooms");
    assert!(s.md_scroll.is_empty());
}

#[test]
fn wheel_forgets_the_scroll_of_deleted_cards_and_does_nothing_outside_the_window() {
    let mut s = wheel_state();
    s.md_scroll.insert("gone".into(), 30.0);
    s.wheel(WheelEvent::new(0.0, -10.0).at(200.0, 180.0));
    assert!(!s.md_scroll.contains_key("gone"));
    s.canvas_only = true;
    assert!(!s.scrolls_markdown(), "a headless picture shows the top");
    s.canvas_only = false;
    s.preview = Some(s.store.document.clone());
    assert!(!s.scrolls_markdown(), "a suggested change shows the top");
    s.preview = None;
    assert!(s.scrolls_markdown());
}

fn double_click_at(rt: &mut Runtime<AppState>, x: f32, y: f32) {
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.05);
}

fn labelled_rect(label: &str) -> AppState {
    let mut s = state();
    let mut rect = rect_at("box", 100.0, 100.0);
    rect.label = Some(label.into());
    s.store.document.elements.push(rect);
    s
}

#[test]
fn escape_cancels_an_inline_label_edit_and_closes_the_editor() {
    let mut rt = rt_for(labelled_rect("Old"));
    double_click_at(&mut rt, 180.0, 150.0);
    assert!(
        matches!(rt.state.modal, Modal::Text),
        "a double-click opens the label editor"
    );
    rt.key(key(Key::Text("x".into())));
    rt.frame(0.016);
    assert_eq!(rt.state.edit.text, "Oldx");
    rt.key(key(Key::Escape));
    rt.frame(0.016);
    assert!(
        !matches!(rt.state.modal, Modal::Text),
        "Escape closes the label editor"
    );
    assert_eq!(
        rt.state.store.document.elements[0].label.as_deref(),
        Some("Old")
    );
}

#[test]
fn ctrl_enter_saves_an_inline_label_edit_and_closes_the_editor() {
    let mut rt = rt_for(labelled_rect("Old"));
    double_click_at(&mut rt, 180.0, 150.0);
    assert!(
        matches!(rt.state.modal, Modal::Text),
        "a double-click opens the label editor"
    );
    rt.key(key(Key::Text("x".into())));
    rt.frame(0.016);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods {
            ctrl: true,
            ..Default::default()
        },
    });
    rt.frame(0.016);
    assert!(
        !matches!(rt.state.modal, Modal::Text),
        "Ctrl+Enter closes the label editor"
    );
    assert_eq!(
        rt.state.store.document.elements[0].label.as_deref(),
        Some("Oldx")
    );
}

#[test]
fn double_click_on_a_connector_end_label_edits_only_that_label() {
    let mut s = state();
    let mut arrow = crate::scene::Element::new("arrow", 100.0, 200.0);
    arrow.id = "rel".into();
    (arrow.x, arrow.y, arrow.w, arrow.h) = (100.0, 200.0, 240.0, 0.0);
    arrow.points = vec![[0.0, 0.0], [240.0, 0.0]];
    arrow.style.arrow_start = Some(crate::scene::Arrowhead::None);
    arrow.style.arrow_end = Some(crate::scene::Arrowhead::None);
    arrow.connector = Some(crate::scene::ConnectorExtras {
        relation: None,
        start_label: Some("1".into()),
        end_label: Some("0..*".into()),
    });
    s.store.document.elements.push(arrow);
    s.selected = vec!["rel".into()];
    let mut rt = rt_for(s);
    let (world, width, height) = {
        let doc = &rt.state.store.document;
        let index = crate::geometry::Index::new(doc);
        let target = doc.elements.iter().find(|e| e.id == "rel").unwrap();
        let path = crate::geometry::arrow_points(doc, target);
        let (_, _, placed) = crate::geometry::connector_end_labels(target, Some(&index), &path)
            .into_iter()
            .find(|(end, _, _)| *end == 1)
            .expect("the end label is placed");
        (
            [
                placed.at[0] + placed.width / 2.0,
                placed.at[1] + placed.height() / 2.0,
            ],
            placed.width,
            placed.height(),
        )
    };
    let _ = (width, height);
    let [sx, sy] = rt.state.world_to_screen(world[0], world[1]);
    double_click_at(&mut rt, sx, sy);
    assert!(matches!(rt.state.modal, Modal::Text));
    assert_eq!(
        rt.state.edit_connector_label,
        Some(ConnectorLabelEnd::End),
        "the end label is the edit target, not the connector's centre label"
    );
    assert_eq!(rt.state.edit.text, "0..*");
    rt.key(key(Key::Text("!".into())));
    rt.frame(0.016);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(0.016);
    assert!(!matches!(rt.state.modal, Modal::Text));
    let arrow = &rt.state.store.document.elements[0];
    let extras = arrow.connector.as_ref().expect("extras remain");
    assert_eq!(extras.start_label.as_deref(), Some("1"));
    assert_eq!(extras.end_label.as_deref(), Some("0..*!"));
    assert_eq!(arrow.label, None, "the centre label is untouched");
}

#[test]
fn escape_cancels_an_inline_markdown_source_edit() {
    let mut s = state();
    let mut card = long_card("md");
    card.markdown.as_mut().unwrap().text = "# Old".into();
    card.h = 120.0;
    s.store.document.elements.push(card);
    let mut rt = rt_for(s);
    double_click_at(&mut rt, 300.0, 160.0);
    assert!(
        matches!(rt.state.modal, Modal::Text),
        "a double-click opens the source"
    );
    rt.key(key(Key::Text("x".into())));
    rt.frame(0.016);
    rt.key(key(Key::Escape));
    rt.frame(0.016);
    assert!(
        !matches!(rt.state.modal, Modal::Text),
        "Escape closes the source editor"
    );
    assert_eq!(
        rt.state.store.document.elements[0]
            .markdown
            .as_ref()
            .unwrap()
            .text,
        "# Old",
        "Escape keeps the source as it was"
    );
}

#[test]
fn a_markdown_card_opens_its_source_on_double_click_and_saves_it_as_typed() {
    let mut s = state();
    let mut card = long_card("md");
    card.markdown.as_mut().unwrap().text = "# Old".into();
    card.h = 120.0;
    s.store.document.elements.push(card);
    let mut rt = rt_for(s);
    rt.pointer_down(300.0, 160.0);
    rt.pointer_up(300.0, 160.0);
    rt.frame(0.02);
    rt.pointer_down(300.0, 160.0);
    rt.pointer_up(300.0, 160.0);
    rt.frame(0.05);
    assert!(
        matches!(rt.state.modal, Modal::Text),
        "a double-click opens the editor"
    );
    assert_eq!(rt.state.edit.text, "# Old", "the editor holds the source");
    rt.update(|s, _| s.edit = TextEdit::new("  indented\n\n## New"));
    rt.update(|s, _| s.finish_text(false));
    let saved = rt.state.store.document.elements[0]
        .markdown
        .clone()
        .unwrap();
    assert_eq!(
        saved.text, "  indented\n\n## New",
        "the source is kept as typed"
    );
    assert!(rt.state.store.undo(), "saving is one undo step");
    assert_eq!(
        rt.state.store.document.elements[0]
            .markdown
            .as_ref()
            .unwrap()
            .text,
        "# Old"
    );
}

#[test]
fn cancelling_a_markdown_edit_keeps_the_source() {
    let mut s = wheel_state();
    s.edit_id = Some("md".into());
    s.edit = TextEdit::new("Changed");
    s.modal = Modal::Text;
    s.finish_text(true);
    assert!(matches!(s.modal, Modal::None));
    assert!(
        s.store.document.elements[0]
            .markdown
            .as_ref()
            .unwrap()
            .text
            .starts_with("Line 0")
    );
    assert!(!s.store.undo(), "a cancelled edit leaves no step");
}

#[test]
fn insert_markdown_makes_one_card_in_the_middle_and_opens_its_source() {
    let mut s = state();
    s.canvas_size = [800.0, 600.0];
    s.insert_markdown();
    assert_eq!(s.store.document.elements.len(), 1);
    let card = s.store.document.elements[0].clone();
    assert_eq!(card.kind, "markdown");
    let source = "# Title\n\nWrite **markdown** here.";
    assert_eq!(card.markdown.as_ref().unwrap().text, source);
    let (cx, cy) = (card.x + card.w / 2.0, card.y + card.h / 2.0);
    assert!(
        (cx - 400.0).abs() < 0.01 && (cy - 300.0).abs() < 0.01,
        "{cx} {cy}"
    );
    assert_eq!(s.selected, std::slice::from_ref(&card.id));
    assert_eq!(s.edit_id.as_deref(), Some(card.id.as_str()));
    assert!(matches!(s.modal, Modal::Text));
    assert_eq!(s.edit.text, source);
    assert!(s.store.undo());
    assert!(s.store.document.elements.is_empty());
}

#[test]
fn text_and_markdown_files_become_notes_and_csv_and_tsv_become_tables() {
    let dir = test_directory("paste-text-files");
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let readme = write("readme.md", b"# Title\n\nWrite **markdown**.");
    let notes = write("notes.txt", b"# not a heading\n- kept *as* written");
    let csv = write("data.csv", b"name,qty\napple,2\npear,3");
    let tsv = write("data.tsv", b"a\tb\n1\t2");
    let not_utf8 = write("bad.md", b"# \xff\xfe");
    let unknown = write("tool.exe", b"MZ");
    let mut s = state();
    s.paste_files(std::slice::from_ref(&readme), [300.0, 300.0]);
    let note = s.store.document.elements.last().unwrap().clone();
    assert_eq!(note.kind, "markdown");
    assert_eq!(note.w, 520.0, "a note is 520 units wide");
    assert!((120.0..=640.0).contains(&note.h), "{}", note.h);
    assert!(!note.markdown.as_ref().unwrap().plain);
    s.paste_files(std::slice::from_ref(&notes), [300.0, 300.0]);
    let plain = s
        .store
        .document
        .elements
        .last()
        .unwrap()
        .markdown
        .clone()
        .unwrap();
    assert!(plain.plain, "a text file is a plain note");
    assert_eq!(plain.text, "# not a heading\n- kept *as* written");
    s.paste_files(std::slice::from_ref(&csv), [300.0, 300.0]);
    assert_eq!(
        s.store.document.elements.last().unwrap().kind,
        "table",
        "CSV is a table"
    );
    s.paste_files(std::slice::from_ref(&tsv), [300.0, 300.0]);
    assert_eq!(
        s.store.document.elements.last().unwrap().kind,
        "table",
        "TSV is a table"
    );
    let before = s.store.document.elements.len();
    s.paste_files(std::slice::from_ref(&not_utf8), [300.0, 300.0]);
    assert_eq!(
        s.store.document.elements.len(),
        before,
        "non-UTF-8 text adds nothing"
    );
    assert!(s.status.contains("not UTF-8 text"), "{}", s.status);
    s.paste_files(std::slice::from_ref(&unknown), [300.0, 300.0]);
    assert!(s.status.contains("tool.exe"), "{}", s.status);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pasted_markdown_becomes_a_note_first_and_the_chooser_offers_it() {
    let text = "# Project\n\nA small tool.\n\n- one\n- two\n\nSee [the docs](https://example.com).";
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 400.0);
    rt.frame(0.0);
    rt.paste(text);
    rt.frame(0.02);
    assert_eq!(
        rt.state.store.document.elements.last().unwrap().kind,
        "markdown"
    );
    let choice = rt.state.live_paste_choice().expect("the chooser opens");
    assert_eq!(choice.chosen, crate::import::Format::Markdown);
    assert!(
        choice
            .alternatives()
            .iter()
            .any(|(label, _)| *label == "Markdown")
    );
    assert_eq!(
        rt.state
            .store
            .document
            .elements
            .last()
            .unwrap()
            .markdown
            .as_ref()
            .unwrap()
            .text,
        text
    );
}

#[test]
fn dragging_a_markdown_card_moves_the_card() {
    let mut s = state();
    s.store.document.elements.push(long_card("md"));
    let mut rt = rt_for(s);
    let before = rt.state.store.document.elements[0].x;
    rt.pointer_down(300.0, 160.0);
    rt.pointer_move(360.0, 200.0);
    rt.pointer_move(400.0, 240.0);
    rt.pointer_up(400.0, 240.0);
    rt.frame(0.02);
    let moved = &rt.state.store.document.elements[0];
    assert!(
        moved.x - before > 50.0,
        "the card follows the pointer: {before} -> {}",
        moved.x
    );
    assert!(rt.state.md_scroll.is_empty(), "a drag is not a scroll");
}

fn space() -> KeyEvent {
    key(Key::Text(" ".into()))
}

#[test]
fn space_held_drag_pans_the_view_and_releasing_space_returns_to_the_tool() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.tool = Tool::Rect;
    let revision = s.store.revision;
    let mut rt = rt_for(s);
    rt.key(space());
    rt.frame(0.016);
    rt.pointer_down(400.0, 400.0);
    rt.pointer_move(460.0, 440.0);
    rt.pointer_up(460.0, 440.0);
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.viewport.pan_x, 60.0);
    assert_eq!(rt.state.store.document.viewport.pan_y, 40.0);
    assert_eq!(
        rt.state.store.revision, revision,
        "panning is not an undoable edit"
    );
    assert_eq!(
        rt.state.store.document.elements.len(),
        1,
        "a rectangle drag with Space held pans instead of drawing"
    );
    assert!(rt.key_up(space()));
    rt.frame(0.016);
    assert!(!rt.state.space_held);
    assert!(rt.state.tool == Tool::Rect, "the tool is what it was");
    rt.pointer_down(400.0, 400.0);
    rt.pointer_move(460.0, 440.0);
    rt.pointer_up(460.0, 440.0);
    rt.frame(0.02);
    assert_eq!(
        rt.state.store.document.viewport.pan_x, 60.0,
        "a drag after release does not pan"
    );
    assert_eq!(
        rt.state.store.document.elements.len(),
        2,
        "the rectangle tool draws again"
    );
}

#[test]
fn losing_window_focus_ends_a_held_space() {
    let mut s = state();
    assert!(crate::app::on_key(
        &mut s,
        &space(),
        &mut rune::Tx::default()
    ));
    assert!(s.pan_cursor().is_some());
    s.window_focus(false);
    assert!(
        s.pan_cursor().is_none(),
        "a Space released elsewhere does not stay held"
    );
}

#[test]
fn holding_space_without_dragging_does_nothing() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    let revision = s.store.revision;
    let mut rt = rt_for(s);
    rt.key(space());
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.state.space_held);
    assert_eq!(rt.state.store.document.viewport.pan_x, 0.0);
    assert_eq!(rt.state.store.revision, revision);
    assert!(rt.key_up(space()));
    rt.frame(0.016);
    assert!(!rt.state.space_held);
}

#[test]
fn space_does_not_pan_while_a_text_field_or_the_inline_editor_has_focus() {
    let mut rt = Runtime::new(
        state(),
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Command('k'),
        mods: Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.frame(0.016);
    assert!(rt.state.ai_panel.open);
    rt.key(space());
    rt.frame(0.016);
    assert!(
        !rt.state.space_held,
        "Space typed into the prompt does not start a pan"
    );
    rt.pointer_down(400.0, 400.0);
    rt.pointer_move(460.0, 440.0);
    rt.pointer_up(460.0, 440.0);
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.viewport.pan_x, 0.0);

    let mut s = state();
    s.modal = Modal::Text;
    s.edit = TextEdit::new("");
    s.edit.focused = true;
    let mut rt = rt_for(s);
    rt.key(space());
    rt.frame(0.016);
    assert!(!rt.state.space_held);
    rt.pointer_down(400.0, 400.0);
    rt.pointer_move(460.0, 440.0);
    rt.pointer_up(460.0, 440.0);
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.viewport.pan_x, 0.0);
}

#[test]
fn space_keeps_its_replay_meaning_while_the_replay_is_open() {
    let mut s = state();
    s.modal = Modal::Replay;
    let mut rt = rt_for(s);
    rt.key(space());
    rt.frame(0.016);
    assert!(
        !rt.state.space_held,
        "Space plays or pauses the replay, it does not pan"
    );
    rt.pointer_down(400.0, 400.0);
    rt.pointer_move(460.0, 440.0);
    rt.pointer_up(460.0, 440.0);
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.viewport.pan_x, 0.0);
}

#[test]
fn click_click_with_the_arrow_tool_binds_a_connector_in_one_undo_step() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 700.0, 300.0));
    s.tool = Tool::Arrow;
    let before = s.store.document.clone();
    let mut rt = rt_for(s);
    // The first click, inside a, starts the connector and commits nothing.
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    assert!(rt.state.connector_pending());
    assert_eq!(rt.state.store.document, before);
    // The waiting connector follows the pointer and highlights the shape it would bind to.
    rt.pointer_move(780.0, 350.0);
    rt.frame(0.02);
    let draft = rt
        .state
        .connector_draft()
        .expect("a waiting connector has a draft");
    assert!(draft.pending);
    assert_eq!(draft.start_id.as_deref(), Some("a"));
    assert_eq!(draft.end_id.as_deref(), Some("b"));
    assert_eq!(
        rt.state.store.document, before,
        "the preview is not the document"
    );
    // The second click, inside b, ends it.
    rt.pointer_down(780.0, 350.0);
    rt.pointer_up(780.0, 350.0);
    rt.frame(0.02);
    assert!(!rt.state.connector_pending());
    let arrows: Vec<&Element> = rt
        .state
        .store
        .document
        .elements
        .iter()
        .filter(|e| e.kind == "arrow")
        .collect();
    assert_eq!(arrows.len(), 1);
    let bindings = arrows[0].bindings.as_ref().unwrap();
    assert_eq!(bindings.start_id.as_deref(), Some("a"));
    assert_eq!(bindings.end_id.as_deref(), Some("b"));
    // The arrow tool stays active, so the next arrow needs no tool pick; the new one stays selected.
    assert_eq!(
        rt.state.tool,
        Tool::Arrow,
        "the arrow tool stays active after a click"
    );
    assert_eq!(rt.state.selected, vec![arrows[0].id.clone()]);
    // One undo removes the connector and nothing else.
    rt.state.undo(false);
    assert_eq!(rt.state.store.document, before);
}

#[test]
fn click_click_on_one_point_creates_nothing() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.tool = Tool::Line;
    let before = s.store.document.clone();
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    assert_eq!(rt.state.store.document, before);
    assert!(!rt.state.connector_pending());
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .all(|e| e.kind != "line")
    );
}

#[test]
fn esc_cancels_a_waiting_connector_with_no_change() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 700.0, 300.0));
    s.tool = Tool::Arrow;
    let before = s.store.document.clone();
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    rt.pointer_move(780.0, 350.0);
    rt.frame(0.02);
    rt.key(key(Key::Escape));
    rt.frame(0.02);
    assert!(!rt.state.connector_pending());
    assert!(rt.state.connector_draft().is_none());
    assert_eq!(rt.state.store.document, before);
    // The next click starts a new connector rather than finishing the cancelled one.
    rt.pointer_down(780.0, 350.0);
    rt.pointer_up(780.0, 350.0);
    rt.frame(0.02);
    assert!(rt.state.connector_pending());
    assert_eq!(rt.state.store.document, before);
}

#[test]
fn switching_tools_cancels_a_waiting_connector() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 700.0, 300.0));
    s.tool = Tool::Arrow;
    let before = s.store.document.clone();
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    rt.state.set_tool(Tool::Rect);
    rt.state.set_tool(Tool::Arrow);
    rt.frame(0.02);
    assert!(!rt.state.connector_pending());
    rt.pointer_down(780.0, 350.0);
    rt.pointer_up(780.0, 350.0);
    rt.frame(0.02);
    assert!(
        rt.state.store.document == before,
        "no connector was made from the cancelled start"
    );
}

#[test]
fn q_selects_the_laser_and_y_the_eyedropper_as_the_toolbar_says() {
    let mut rt = rt_for(state());
    rt.key(key(Key::Text("q".into())));
    rt.frame(0.016);
    assert_eq!(rt.state.tool, Tool::Laser);
    rt.key(key(Key::Text("y".into())));
    rt.frame(0.016);
    assert_eq!(rt.state.tool, Tool::Eyedropper);
    rt.key(key(Key::Text("q".into())));
    rt.frame(0.016);
    assert_eq!(rt.state.tool, Tool::Laser, "Q is still the laser");
}

#[test]
fn the_image_tool_opens_the_portal_chooser_and_places_the_file_at_the_pointer() {
    let dir = test_directory("image-import");
    std::fs::create_dir_all(&dir).unwrap();
    let picture = dir.join("shot.png");
    std::fs::write(&picture, png(40)).unwrap();

    let mut rt = rt_for(state());
    rt.pointer_move(300.0, 250.0);
    rt.frame(0.016);
    rt.key(key(Key::Text("i".into())));
    rt.frame(0.016);
    let (kind, options) = rt.file_dialog().expect("I asks for an image file");
    assert_eq!(kind, rune::FileDialogKind::Open);
    assert_eq!(options.filters[0].0, "Images");
    assert!(
        options.filters[0].1.iter().any(|e| e == "png"),
        "the chooser offers picture files"
    );
    rt.resolve_file_dialog(Some(picture)).unwrap();
    rt.frame(0.02);

    let placed = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.kind == "image")
        .expect("the chosen picture is placed")
        .clone();
    assert!((placed.x + placed.w / 2.0 - 300.0).abs() < 0.01);
    assert!((placed.y + placed.h / 2.0 - 250.0).abs() < 0.01);
    assert_eq!(rt.state.selected, std::slice::from_ref(&placed.id));
    assert_eq!(rt.state.tool, Tool::Select);
    let asset = placed.image.as_ref().unwrap().asset.clone();
    assert!(
        rt.state.assets.folder().join(asset).is_file(),
        "the picture is stored as a document asset"
    );
    drop(rt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_image_chooser_refuses_a_file_that_is_not_a_picture() {
    let dir = test_directory("image-import-bad");
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("fake.png");
    std::fs::write(&fake, b"this is text, not a picture").unwrap();

    let mut rt = rt_for(state());
    rt.key(key(Key::Text("i".into())));
    rt.frame(0.016);
    rt.resolve_file_dialog(Some(fake.clone())).unwrap();
    rt.frame(0.02);
    assert!(
        rt.state.store.document.elements.is_empty(),
        "a file named .png is still checked"
    );
    assert!(
        rt.state
            .error
            .as_deref()
            .is_some_and(|e| e.contains("fake.png") && e.contains("Not a PNG")),
        "the error names the file and the real problem: {:?}",
        rt.state.error
    );
    drop(rt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_edit_command_opens_timeline_erd_and_markdown_sources() {
    let mut s = state();
    let mut tx = Tx::default();
    s.store.document.elements.push(rect_at("box", 300.0, 300.0));
    s.selected = vec!["box".into()];
    assert!(!s.can(&Command::EditSource));
    s.run(Command::EditSource, &mut tx);
    assert!(s.modal == Modal::None, "a plain rectangle has no source");

    s.insert_erd();
    let erd = s.selected[0].clone();
    let erd_source = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == erd)
        .and_then(crate::architecture::editor_text)
        .unwrap();
    assert!(s.can(&Command::EditSource));
    s.run(Command::EditSource, &mut tx);
    assert!(s.modal == Modal::Text);
    assert_eq!(s.edit_id.as_deref(), Some(erd.as_str()));
    assert_eq!(s.edit.text, erd_source);
    s.finish_text(true);

    s.insert_timeline();
    s.finish_text(true);
    let timeline = s.selected[0].clone();
    s.run(Command::EditSource, &mut tx);
    assert!(s.modal == Modal::Text);
    assert_eq!(s.edit_id.as_deref(), Some(timeline.as_str()));
    assert_eq!(s.edit.text, crate::timeline::EXAMPLE);
    s.finish_text(true);

    let mut card = Element::new("markdown", 400.0, 300.0);
    card.markdown.as_mut().unwrap().text = "# Note".into();
    let markdown = card.id.clone();
    s.store.document.elements.push(card);
    s.selected = vec![markdown.clone()];
    s.run(Command::EditSource, &mut tx);
    assert!(s.modal == Modal::Text);
    assert_eq!(s.edit_id.as_deref(), Some(markdown.as_str()));
    assert_eq!(s.edit.text, "# Note");
    s.finish_text(true);

    s.store
        .document
        .elements
        .iter_mut()
        .find(|e| e.id == markdown)
        .unwrap()
        .locked = true;
    s.selected = vec![markdown];
    assert!(!s.can(&Command::EditSource), "a locked element stays shut");
}

#[test]
fn ctrl_e_opens_the_selected_markdown_source_and_double_click_still_does() {
    let mut s = state();
    let mut card = Element::new("markdown", 0.0, 0.0);
    card.id = "md".into();
    (card.x, card.y, card.w, card.h) = (100.0, 100.0, 420.0, 200.0);
    card.markdown.as_mut().unwrap().text = "# Old".into();
    s.store.document.elements.push(card);
    s.selected = vec!["md".into()];
    let mut rt = rt_for(s);
    rt.key(cmd('e', Mods::default()));
    rt.frame(0.016);
    assert!(matches!(rt.state.modal, Modal::Text));
    assert_eq!(rt.state.edit.text, "# Old");
    rt.update(|s, _| s.finish_text(true));
    rt.frame(0.02);

    rt.pointer_down(300.0, 160.0);
    rt.pointer_up(300.0, 160.0);
    rt.frame(0.02);
    rt.pointer_down(300.0, 160.0);
    rt.pointer_up(300.0, 160.0);
    rt.frame(0.05);
    assert!(
        matches!(rt.state.modal, Modal::Text),
        "double-click still opens the source"
    );
}

#[test]
fn a_drag_with_a_connector_tool_still_binds_and_drops_a_waiting_click() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 700.0, 300.0));
    s.tool = Tool::Arrow;
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_up(380.0, 350.0);
    rt.frame(0.02);
    assert!(rt.state.connector_pending());
    rt.pointer_down(380.0, 350.0);
    rt.pointer_move(600.0, 350.0);
    rt.pointer_move(780.0, 350.0);
    rt.pointer_up(780.0, 350.0);
    rt.frame(0.02);
    assert!(!rt.state.connector_pending());
    let arrow = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.kind == "arrow")
        .unwrap();
    let bindings = arrow.bindings.as_ref().unwrap();
    assert_eq!(bindings.start_id.as_deref(), Some("a"));
    assert_eq!(bindings.end_id.as_deref(), Some("b"));
    assert_eq!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .filter(|e| e.kind == "arrow")
            .count(),
        1,
        "one drag, one connector"
    );
}

/// On a native window Rune ends a held drag when a held key repeats, and a held Space repeats.
/// Escape ends a drag the same way in the test runtime. The pan goes on while Space and the
/// button stay down, and stops when the button comes up.
#[test]
fn a_space_pan_goes_on_after_the_toolkit_ends_its_drag() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    let mut rt = rt_for(s);
    rt.key(space());
    rt.frame(0.016);
    rt.pointer_down(600.0, 600.0);
    rt.pointer_move(580.0, 590.0);
    rt.frame(0.016);
    rt.key(key(Key::Escape));
    rt.frame(0.016);
    assert!(rt.state.gesture.is_none(), "the drag was ended");
    rt.pointer_move(500.0, 550.0);
    rt.frame(0.016);
    rt.pointer_move(350.0, 450.0);
    rt.frame(0.016);
    let viewport = &rt.state.store.document.viewport;
    assert_eq!((viewport.pan_x, viewport.pan_y), (-250.0, -150.0));
    rt.pointer_up(350.0, 450.0);
    rt.frame(0.016);
    rt.pointer_move(300.0, 400.0);
    rt.frame(0.016);
    let viewport = &rt.state.store.document.viewport;
    assert_eq!(
        (viewport.pan_x, viewport.pan_y),
        (-250.0, -150.0),
        "moving with the button up does not pan"
    );
    assert!(rt.state.space_pan.is_none());
}

#[test]
fn code_and_table_source_commit_in_place_and_a_refused_table_keeps_its_text() {
    let mut s = state();
    let mut code = crate::scene::Element::new("code", 0.0, 0.0);
    code.code = Some(crate::scene::CodeData {
        text: "a\nb".into(),
        ..Default::default()
    });
    let code_id = code.id.clone();
    let mut table = crate::scene::Element::new("table", 300.0, 0.0);
    (table.w, table.h) = (300.0, 80.0);
    table.table = Some(crate::scene::TableData {
        rows: vec![vec!["H1".into(), "H2".into()], vec!["x".into(), "y".into()]],
        header: true,
        row_ids: Vec::new(),
    });
    let table_id = table.id.clone();
    let mut next = s.store.document.clone();
    next.elements.extend([code, table]);
    s.commit(next);

    s.edit_id = Some(code_id.clone());
    s.edit = TextEdit::new("fn main() {}\nprintln!(1);");
    s.modal = Modal::Text;
    s.finish_text(false);
    assert!(
        s.modal == Modal::None,
        "a valid code edit closes the editor"
    );
    let code = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == code_id)
        .unwrap();
    assert_eq!(
        code.code.as_ref().unwrap().text,
        "fn main() {}\nprintln!(1);"
    );

    s.edit_id = Some(table_id.clone());
    s.edit = TextEdit::new("| H1 | H2 |\n| --- | --- |\n| x | y | extra |");
    s.modal = Modal::Text;
    s.finish_text(false);
    assert!(
        s.modal == Modal::Text,
        "a refused table keeps its editor open"
    );
    assert!(
        s.error.as_deref().is_some_and(|e| e.contains("columns")),
        "{:?}",
        s.error
    );
    assert_eq!(
        s.edit.text, "| H1 | H2 |\n| --- | --- |\n| x | y | extra |",
        "what was typed is still there"
    );
    let table = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == table_id)
        .unwrap();
    assert_eq!(
        table.table.as_ref().unwrap().rows[1],
        vec!["x".to_owned(), "y".into()]
    );

    s.edit = TextEdit::new("| H1 | H2 |\n| --- | --- |\n| x \\| z | 5 |\n| new | row |");
    s.finish_text(false);
    assert!(s.modal == Modal::None && s.error.is_none());
    let table = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == table_id)
        .unwrap();
    assert_eq!(
        table.table.as_ref().unwrap().rows,
        vec![
            vec!["H1".to_owned(), "H2".into()],
            vec!["x | z".into(), "5".into()],
            vec!["new".into(), "row".into()],
        ]
    );
    s.undo(false);
    let table = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == table_id)
        .unwrap();
    assert_eq!(
        table.table.as_ref().unwrap().rows.len(),
        2,
        "the table edit is one undo step"
    );
}

#[test]
fn code_and_table_source_editors_open_on_double_click_and_keep_the_element() {
    use crate::scene::{Bindings, CodeData, TableData};

    let mut s = state();
    let mut frame = Element::new("frame", 0.0, 0.0);
    frame.id = "frame".into();
    (frame.x, frame.y, frame.w, frame.h) = (0.0, 0.0, 800.0, 600.0);
    let mut code = Element::new("code", 0.0, 0.0);
    code.id = "code".into();
    (code.x, code.y, code.w, code.h) = (60.0, 60.0, 300.0, 120.0);
    code.parent = Some("frame".into());
    code.group = Some("bits".into());
    code.bindings = Some(Bindings {
        start_id: Some("frame".into()),
        ..Default::default()
    });
    code.code = Some(CodeData {
        text: "a\nb".into(),
        lang: Some("text".into()),
        title: Some("old.txt".into()),
        highlight: vec![2],
        ..Default::default()
    });
    let mut table = Element::new("table", 0.0, 0.0);
    table.id = "grid".into();
    (table.x, table.y, table.w, table.h) = (420.0, 60.0, 300.0, 120.0);
    table.parent = Some("frame".into());
    table.bindings = Some(Bindings {
        start_id: Some("frame".into()),
        ..Default::default()
    });
    table.table = Some(TableData {
        rows: vec![
            vec!["Name".into(), "Notes".into()],
            vec!["a | b".into(), "  padded  ".into()],
        ],
        header: true,
        row_ids: Vec::new(),
    });
    let mut arrow = Element::new("arrow", 900.0, 700.0);
    arrow.id = "link".into();
    arrow.bindings = Some(Bindings {
        end_id: Some("grid".into()),
        ..Default::default()
    });
    let mut document = Document::default();
    document.elements.extend([frame, code, table, arrow]);
    s.store = Store::new(document).unwrap();
    let mut rt = rt_for(s);

    // Double-click the code card: the editor holds its source, and the card keeps everything else.
    let code_centre = rt.state.world_to_screen(210.0, 120.0);
    rt.pointer_down(code_centre[0], code_centre[1]);
    rt.pointer_up(code_centre[0], code_centre[1]);
    rt.frame(0.02);
    rt.pointer_down(code_centre[0], code_centre[1]);
    rt.pointer_up(code_centre[0], code_centre[1]);
    rt.frame(0.05);
    assert!(matches!(rt.state.modal, Modal::Text));
    assert_eq!(rt.state.edit.text, "a\nb");
    let before_code = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "code")
        .unwrap()
        .clone();
    // Shortening the source below a highlighted line is refused, and the editor stays open.
    rt.update(|s, _| s.edit = TextEdit::new("only one line"));
    rt.update(|s, _| s.finish_text(false));
    assert!(matches!(rt.state.modal, Modal::Text));
    assert!(
        rt.state
            .error
            .as_deref()
            .is_some_and(|e| e.contains("Highlighted line 2")),
        "{:?}",
        rt.state.error
    );
    assert_eq!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "code")
            .unwrap(),
        &before_code,
        "a refused code edit changes nothing"
    );
    rt.update(|s, _| s.edit = TextEdit::new("one\ntwo\nthree"));
    rt.update(|s, _| s.finish_text(false));
    assert!(matches!(rt.state.modal, Modal::None));
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
    let mut expected_code = before_code.clone();
    expected_code.code.as_mut().unwrap().text = "one\ntwo\nthree".into();
    let code = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "code")
        .unwrap();
    assert_eq!(
        code, &expected_code,
        "the code card is the same element with new source"
    );

    let before_table = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "grid")
        .unwrap()
        .clone();
    let source = crate::content::table_source(before_table.table.as_ref().unwrap());
    let revision = rt.state.store.revision;
    // A fresh click sequence: the code editor's double-click is still the runtime's last click.
    rt.frame(1.0);
    let table_centre = rt.state.world_to_screen(
        before_table.x + before_table.w / 2.0,
        before_table.y + before_table.h / 2.0,
    );
    assert_eq!(
        rt.state
            .store
            .document
            .hit(table_centre[0], table_centre[1])
            .as_deref(),
        Some("grid"),
        "the table is under the click"
    );
    rt.pointer_down(table_centre[0], table_centre[1]);
    rt.pointer_up(table_centre[0], table_centre[1]);
    rt.frame(0.08);
    assert_eq!(
        rt.state.selected,
        vec!["grid".to_owned()],
        "the first click selects the table"
    );
    rt.pointer_down(table_centre[0], table_centre[1]);
    rt.pointer_up(table_centre[0], table_centre[1]);
    rt.frame(0.10);
    assert!(
        matches!(rt.state.modal, Modal::Table),
        "double-clicking a table opens in-place cell editing: {:?}",
        rt.state.modal
    );
    rt.update(|s, _| s.table_edit_source());
    assert!(
        matches!(rt.state.modal, Modal::Text),
        "selected {:?}, error {:?}",
        rt.state.selected,
        rt.state.error
    );
    assert_eq!(
        rt.state.edit.text, source,
        "the source editor shows the table as Markdown"
    );

    // A row with the wrong number of cells is refused, and what was typed stays in the editor.
    rt.update(|s, _| s.edit = TextEdit::new("| Name | Notes |\n| --- | --- |\n| x | y | extra |"));
    rt.update(|s, _| s.finish_text(false));
    assert!(matches!(rt.state.modal, Modal::Text));
    assert!(
        rt.state
            .error
            .as_deref()
            .is_some_and(|e| e.contains("columns")),
        "{:?}",
        rt.state.error
    );
    assert_eq!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "grid")
            .unwrap(),
        &before_table,
        "a refused table changes nothing"
    );
    assert_eq!(
        rt.state.store.revision, revision,
        "a refused table is no undo step"
    );

    // Cancel leaves the table and the revision alone too.
    rt.update(|s, _| s.finish_text(true));
    assert!(matches!(rt.state.modal, Modal::None));
    assert_eq!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "grid")
            .unwrap(),
        &before_table
    );
    assert_eq!(
        rt.state.store.revision, revision,
        "a cancel is no undo step"
    );

    // Awkward cells survive the source round trip, and the whole edit is one undo step.
    rt.frame(1.0);
    rt.pointer_down(table_centre[0], table_centre[1]);
    rt.pointer_up(table_centre[0], table_centre[1]);
    rt.frame(0.12);
    rt.pointer_down(table_centre[0], table_centre[1]);
    rt.pointer_up(table_centre[0], table_centre[1]);
    rt.frame(0.14);
    assert!(matches!(rt.state.modal, Modal::Table));
    rt.update(|s, _| s.table_edit_source());
    assert!(matches!(rt.state.modal, Modal::Text));
    rt.update(|s, _| {
        s.edit = TextEdit::new(
            "| Name | Notes |\n| --- | --- |\n| a \\| b | \\s\\spadded\\s\\s |\n| line1\\nline2 | back\\\\slash |",
        )
    });
    rt.update(|s, _| s.finish_text(false));
    assert!(matches!(rt.state.modal, Modal::None));
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
    let mut expected_table = before_table.clone();
    expected_table.table.as_mut().unwrap().rows = vec![
        vec!["Name".into(), "Notes".into()],
        vec!["a | b".into(), "  padded  ".into()],
        vec!["line1\nline2".into(), "back\\slash".into()],
    ];
    expected_table.h = 180.0;
    let table = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "grid")
        .unwrap();
    assert_eq!(
        table, &expected_table,
        "the table keeps its id, parent and bindings"
    );
    assert_eq!(
        rt.state.store.revision,
        revision + 1,
        "one table edit is one undo step"
    );
    assert_eq!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "link")
            .unwrap()
            .bindings,
        Some(Bindings {
            end_id: Some("grid".into()),
            ..Default::default()
        }),
        "an arrow bound to the table stays bound"
    );
    assert!(rt.state.store.undo());
    let table = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "grid")
        .unwrap();
    assert_eq!(
        table, &before_table,
        "undo returns the whole table in one step"
    );
}

fn press_key(rt: &mut Runtime<AppState>, key: &str) {
    let [x, y, w, h] = rect_on_screen(rt, key);
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
}

fn first_run_state() -> AppState {
    let mut s = state();
    s.snapshot_only = false;
    s.guide.testing = false;
    s.guide.welcome_seen = false;
    s.guide.evidence = false;
    s.guide.existing_work = false;
    s
}

#[test]
fn welcome_waits_for_recovery_and_never_covers_existing_work_or_scripted_runs() {
    let mut s = first_run_state();
    s.auto_welcome();
    assert_eq!(s.modal, Modal::Welcome, "a blank first start is welcomed");
    assert!(
        !s.guide.welcome_seen,
        "showing the welcome is not an answer yet"
    );

    // A waiting recovery copy is a decision for the person: the welcome must not cover it.
    s.modal = Modal::None;
    s.guide.welcome_seen = false;
    s.recovery.offer = Some(super::recovery::Offer {
        path: PathBuf::from("/tmp/recovery-copy.rune-canvas.json"),
        when: chrono::NaiveDateTime::default(),
    });
    s.auto_welcome();
    assert_eq!(s.modal, Modal::None, "recovery is handled first");
    assert!(
        !s.guide.welcome_seen,
        "recovery pre-empting the welcome does not record an answer"
    );

    // Clearing or answering the recovery offer still takes precedence over the welcome.
    s.recovery.offer = None;
    s.auto_welcome();
    assert_eq!(
        s.modal,
        Modal::None,
        "a recovery response wins over a later welcome"
    );
    assert!(!s.guide.welcome_seen);

    // Existing content and an opened document are never interrupted.
    s.guide.recovery_seen = false;
    s.store
        .document
        .elements
        .push(rect_at("keep", 100.0, 100.0));
    s.auto_welcome();
    assert_eq!(s.modal, Modal::None, "an existing drawing is left alone");

    let mut s = first_run_state();
    s.file = Some(PathBuf::from("/tmp/drawing.rune-canvas.json"));
    s.auto_welcome();
    assert_eq!(s.modal, Modal::None, "an opened document is left alone");

    // A returning user is not a new user just because settings are missing.
    let mut s = first_run_state();
    s.guide.evidence = true;
    s.auto_welcome();
    assert_eq!(s.modal, Modal::None, "evidence of an existing user wins");

    // Every scripted or headless invocation stays quiet.
    let mut s = first_run_state();
    s.guide.scripted = true;
    s.auto_welcome();
    assert_eq!(s.modal, Modal::None, "a scripted run is quiet");
    s.guide.scripted = false;
    s.snapshot_only = true;
    s.auto_welcome();
    assert_eq!(
        s.modal,
        Modal::None,
        "--snap/--tree/--video/--script are quiet"
    );
    s.snapshot_only = false;
    s.canvas_only = true;
    s.auto_welcome();
    assert_eq!(s.modal, Modal::None, "--canvas-only is quiet");
    s.canvas_only = false;
    s.headless.size = Some([1200.0, 800.0]);
    s.auto_welcome();
    assert_eq!(s.modal, Modal::None, "headless document flags are quiet");
}

#[test]
fn the_welcome_card_can_start_the_tour_or_be_skipped_without_editing() {
    let mut s = first_run_state();
    s.auto_welcome();
    assert_eq!(s.modal, Modal::Welcome);
    assert!(!s.guide.welcome_seen);
    let mut rt = rt_for(s);
    rt.frame(0.016);
    for key in ["guide-welcome", "guide-welcome-start", "guide-welcome-skip"] {
        assert!(on_screen(&rt, key), "{key} is on the welcome");
    }
    assert!(rt.state.store.document.elements.is_empty());
    let revision = rt.state.store.revision;

    press_key(&mut rt, "guide-welcome-skip");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.guide.tour.is_none());
    assert!(
        rt.state.guide.welcome_seen,
        "answering the welcome records it as seen"
    );
    assert_eq!(rt.state.store.revision, revision, "the welcome never edits");
    assert!(rt.state.store.document.elements.is_empty());

    let mut s = first_run_state();
    s.auto_welcome();
    let mut rt = rt_for(s);
    rt.frame(0.016);
    press_key(&mut rt, "guide-welcome-start");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.guide.welcome_seen);
    assert!(
        rt.state.guide.tour.as_ref().is_some_and(|t| t.is_welcome()),
        "Take the tour opens the welcome tour"
    );
    assert_eq!(rt.state.store.revision, revision, "starting never edits");
}

#[test]
fn the_welcome_focus_trap_stays_in_the_dialog_and_escape_skips_it() {
    let mut s = first_run_state();
    s.auto_welcome();
    let mut rt = rt_for(s);
    rt.set_full_keyboard_access(true);
    rt.frame(0.016);

    // Background controls are inert and cannot be clicked through the modal.
    let pen = rect_on_screen(&rt, "tool-pen");
    rt.pointer_down(pen[0] + pen[2] / 2.0, pen[1] + pen[3] / 2.0);
    rt.pointer_up(pen[0] + pen[2] / 2.0, pen[1] + pen[3] / 2.0);
    rt.frame(0.016);
    assert_eq!(rt.state.tool, Tool::Select);
    assert_eq!(rt.state.modal, Modal::Welcome);

    // Tab stays inside the welcome card's answers.
    for _ in 0..4 {
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        rt.frame(0.016);
        let focused = rt
            .elements()
            .into_iter()
            .find(|e| e.focused)
            .and_then(|e| e.key);
        assert!(
            matches!(
                focused.as_deref(),
                Some("guide-welcome-start") | Some("guide-welcome-skip")
            ),
            "focus stays in the welcome dialog, got {focused:?}"
        );
    }

    // Escape takes the quiet way out and records the answer.
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.016);
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.guide.welcome_seen);
}

#[test]
fn the_tour_uses_real_toolbar_and_canvas_controls_and_repositions_from_layout() {
    let mut s = state();
    s.guide.testing = false;
    s.start_tour();
    let mut rt = rt_for(s);
    rt.frame(0.016);

    let pen = rect_on_screen(&rt, "tool-pen");
    let spotlight = rect_on_screen(&rt, "guide-spotlight-0");
    assert!(
        spotlight[0] <= pen[0]
            && spotlight[1] <= pen[1]
            && spotlight[0] + spotlight[2] >= pen[0] + pen[2]
            && spotlight[1] + spotlight[3] >= pen[1] + pen[3],
        "the spotlight follows tool-pen's real layout: {spotlight:?} vs {pen:?}"
    );
    let card = rect_on_screen(&rt, "guide-card");
    assert!(
        card[1] >= spotlight[1] + spotlight[3],
        "the card sits below the spotlight, never over it: {card:?} vs {spotlight:?}"
    );

    // The shade does not cover the highlighted button: the real Pen control still works.
    press_key(&mut rt, "tool-pen");
    assert_eq!(rt.state.tool, Tool::Pen);
    assert!(rt.state.guide.tour.is_some(), "the tour stays open");

    // The real canvas is usable while the tour is open. One stroke is one new mark.
    rt.pointer_down(300.0, 300.0);
    rt.pointer_move(350.0, 330.0);
    rt.pointer_move(420.0, 360.0);
    rt.pointer_up(420.0, 360.0);
    rt.frame(0.016);
    assert_eq!(rt.state.store.document.elements.len(), 1);
    assert_eq!(rt.state.store.document.elements[0].kind, "freehand");
    let tour = rt.state.guide.tour.as_ref().unwrap();
    assert!(
        tour.is_done(0),
        "the pen stroke completed the hands-on step"
    );

    press_key(&mut rt, "guide-next");
    assert_eq!(rt.state.guide.tour.as_ref().unwrap().step, 1);

    // The shape step spotlights the real Rectangle control and accepts a real drag.
    let rect_button = rect_on_screen(&rt, "tool-rect");
    let shape_spot = rect_on_screen(&rt, "guide-spotlight-0");
    assert!(
        shape_spot[0] <= rect_button[0] && shape_spot[1] <= rect_button[1],
        "the shape step follows tool-rect"
    );
    press_key(&mut rt, "tool-rect");
    rt.pointer_down(520.0, 380.0);
    rt.pointer_move(650.0, 500.0);
    rt.pointer_up(650.0, 500.0);
    rt.frame(0.016);
    assert_eq!(rt.state.store.document.elements.len(), 2);
    assert!(rt.state.guide.tour.as_ref().unwrap().is_done(1));

    // Keyboard Escape leaves the tour without touching the drawing or its settings.
    let before_settings = rt.state.settings.clone();
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.016);
    assert!(rt.state.guide.tour.is_none());
    assert_eq!(rt.state.settings.model, before_settings.model);
    assert_eq!(rt.state.store.document.elements.len(), 2);
}

#[test]
fn next_is_never_trapped_while_real_pen_and_shape_marks_still_count() {
    let mut s = state();
    s.guide.testing = false;
    s.start_tour();
    assert!(
        s.guide_can_advance(),
        "Next works on the untried first step"
    );
    s.guide_next(); // clicked through without drawing: nobody is trapped
    assert_eq!(s.guide.tour.as_ref().unwrap().step, 1);
    s.guide_back();
    assert_eq!(s.guide.tour.as_ref().unwrap().step, 0);

    // A real pen mark still marks the step, even though it was never required.
    s.tool = Tool::Pen;
    let mut marked = s.store.document.clone();
    marked.elements.push(rect_at("pen-mark", 60.0, 60.0));
    assert!(s.commit(marked));
    s.guide_tick();
    assert!(s.guide.tour.as_ref().unwrap().is_done(0));
    s.guide_next();
    assert_eq!(s.guide.tour.as_ref().unwrap().step, 1);

    // The shape step counts a real new element too.
    let mut shaped = s.store.document.clone();
    shaped.elements.push(rect_at("shape-mark", 200.0, 200.0));
    assert!(s.commit(shaped));
    s.guide_tick();
    assert!(s.guide.tour.as_ref().unwrap().is_done(1));
}

#[test]
fn help_and_settings_offer_a_usable_start_tutorial_entry() {
    let mut rt = rt_for({
        let mut s = state();
        s.guide.testing = false;
        s.modal = Modal::Help;
        s
    });
    rt.frame(0.016);
    assert!(on_screen(&rt, "help-tour"));
    press_key(&mut rt, "help-tour");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.guide.tour.is_some());

    let mut rt = rt_for({
        let mut s = state();
        s.guide.testing = false;
        s.modal = Modal::Settings;
        s
    });
    rt.frame(0.016);
    assert!(on_screen(&rt, "settings-tour"));
    press_key(&mut rt, "settings-tour");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.guide.tour.is_some());
}

#[test]
fn the_empty_canvas_hint_is_hidden_while_the_tour_is_open() {
    let mut s = state();
    s.guide.testing = false;
    let mut rt = rt_for(s);
    rt.frame(0.016);
    assert!(
        on_screen(&rt, "empty-hint"),
        "a blank canvas hints at the next move"
    );

    rt.update(|s, _| s.start_tour());
    rt.frame(0.016);
    assert!(
        !on_screen(&rt, "empty-hint"),
        "the tour card replaces the hint instead of stacking on it"
    );
    assert!(on_screen(&rt, "guide-card"));

    rt.update(|s, _| s.finish_tour());
    rt.frame(0.016);
    assert!(
        on_screen(&rt, "empty-hint"),
        "the hint returns once the tour is gone"
    );
}

#[test]
fn opening_a_document_does_not_get_marked_up_by_the_tour() {
    let mut s = state();
    s.guide.testing = false;
    s.store
        .document
        .elements
        .push(rect_at("existing", 100.0, 100.0));
    s.file = Some(PathBuf::from("/tmp/opened.rune-canvas.json"));
    let before = s.store.document.clone();
    let revision = s.store.revision;
    s.auto_welcome();
    assert_eq!(s.modal, Modal::None, "an opened document is not welcomed");
    s.start_tour();
    s.guide_tick();
    assert_eq!(s.store.document, before, "the tour adds no marks");
    assert_eq!(s.store.revision, revision, "the tour is not an edit");
}

#[test]
fn the_tour_follows_the_real_toolbar_at_each_window_size() {
    for size in [(1500.0, 800.0), (960.0, 700.0)] {
        let mut s = state();
        s.guide.testing = false;
        s.start_tour();
        let mut rt = Runtime::new(
            s,
            view::view,
            size,
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.frame(0.016);

        let pen = rect_on_screen(&rt, "tool-pen");
        let spotlight = rect_on_screen(&rt, "guide-spotlight-0");
        assert!(
            spotlight[0] <= pen[0] && spotlight[1] <= pen[1],
            "the spotlight follows the toolbar at {size:?}"
        );
        let card = rect_on_screen(&rt, "guide-card");
        assert!(
            card[1] >= spotlight[1] + spotlight[3],
            "the card sits below the spotlight at {size:?}: {card:?} vs {spotlight:?}"
        );

        // The shape step points at a control the responsive toolbar lays out at both sizes.
        rt.update(|s, _| s.guide_next());
        rt.frame(0.016);
        let target = ["tool-rect", "tool-arrow"]
            .into_iter()
            .find(|key| on_screen(&rt, key))
            .expect("a shape control is laid out");
        let target_rect = rect_on_screen(&rt, target);
        let spotlight = rect_on_screen(&rt, "guide-spotlight-0");
        assert!(
            spotlight[0] <= target_rect[0]
                && spotlight[0] + spotlight[2] >= target_rect[0] + target_rect[2],
            "the step spotlights {target} at {size:?}: {spotlight:?} vs {target_rect:?}"
        );
        assert_eq!(rt.state.guide.tour.as_ref().unwrap().step, 1);

        // The shape step is untried, yet Next still leaves it: no trap.
        press_key(&mut rt, "guide-next");
        assert_eq!(rt.state.guide.tour.as_ref().unwrap().step, 2);
    }
}

fn tour_runtime(size: (f32, f32)) -> Runtime<AppState> {
    let mut s = state();
    s.guide.testing = false;
    s.start_tour();
    let mut rt = Runtime::new(
        s,
        view::view,
        size,
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.frame(0.016);
    rt
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

#[test]
fn files_guide_runs_from_the_library_without_touching_the_drawing() {
    for sidebar in [false, true] {
        let mut s = state();
        s.guide.testing = false;
        s.guide.tour_completed = false;
        if sidebar {
            let mut drawing = s.store.document.clone();
            drawing.elements.push(rect_at("existing", 100.0, 100.0));
            assert!(s.commit(drawing));
        }
        if s.images_open != sidebar {
            s.toggle_images();
        }
        let before = s.store.document.clone();
        let revision = s.store.revision;
        s.open_tutorial_library();
        s.select_tutorial("open-save-start");
        let mut rt = rt_for(s);
        rt.frame(0.016);
        press_key(&mut rt, "tutorial-guide-files");
        assert_eq!(rt.state.modal, Modal::None);
        assert!(rt.state.tutorials.demo.is_none());
        rt.update(|s, _| s.guide_back());
        for key in [
            "chrome-brand",
            "image-open",
            "image-pill-1",
            if sidebar {
                "image-row-1"
            } else {
                "images-toggle"
            },
            if sidebar {
                "image-close-1"
            } else {
                "image-pill-1"
            },
            "file-menu-trigger",
        ] {
            rt.frame(0.016);
            let spot = rect_on_screen(&rt, "guide-spotlight-0");
            assert!(overlaps(spot, rect_on_screen(&rt, key)), "missing {key}");
            assert!(!overlaps(spot, rect_on_screen(&rt, "guide-card")));
            press_key(&mut rt, "guide-next");
        }
        assert!(rt.state.guide.tour.is_none());
        assert!(!rt.state.guide.tour_completed);
        assert_eq!(rt.state.images_open, sidebar);
        assert_eq!(rt.state.image_count(), 1);
        assert_eq!(rt.state.active_image(), 0);
        assert_eq!(rt.state.store.document, before);
        assert_eq!(rt.state.store.revision, revision);
    }
}

#[test]
fn every_named_tour_control_is_laid_out_by_the_real_window() {
    let mut rt = tour_runtime((1500.0, 800.0));
    rt.update(|s, _| {
        if !s.images_open {
            s.toggle_images();
        }
    });
    rt.frame(0.016);
    for step in super::guide::STEPS {
        assert!(
            step.targets.iter().any(|key| on_screen(&rt, key)),
            "{} has a laid-out target",
            step.title
        );
    }
    // The style panel is conditional: it appears for a drawing tool or a selection.
    rt.update(|s, _| s.tool = Tool::Rect);
    rt.frame(0.016);
    assert!(on_screen(&rt, "style-panel"));
}

#[test]
fn every_tour_step_dims_and_blurs_all_four_sides_without_taking_input() {
    for size in [(1500.0, 800.0), (960.0, 700.0)] {
        let mut rt = tour_runtime(size);
        for index in 0..super::guide::STEPS.len() {
            rt.frame(0.016);
            assert!(
                on_screen(&rt, "guide-spotlight-0"),
                "step {index} finds a spotlight at {size:?}"
            );
            for key in [
                "guide-shade-top",
                "guide-shade-left",
                "guide-shade-right",
                "guide-shade-bottom",
            ] {
                let strip = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("{key} is drawn on step {index} at {size:?}"));
                assert!(
                    strip.backdrop_blur > 0.0,
                    "{key} blurs the window behind it on step {index}: {}",
                    strip.backdrop_blur
                );
                assert!(
                    strip.fill.a > 0.3,
                    "{key} dims the window behind it on step {index}: {}",
                    strip.fill.a
                );
                assert!(
                    !strip.focusable,
                    "{key} must not take focus or input on step {index}"
                );
            }
            if index + 1 < super::guide::STEPS.len() {
                press_key(&mut rt, "guide-next");
            }
        }
    }
}

#[test]
fn every_tour_step_keeps_its_card_clear_of_the_spotlight_inside_the_window() {
    for size in [(1500.0, 800.0), (960.0, 700.0)] {
        let mut rt = tour_runtime(size);
        let (w, h) = size;
        for index in 0..super::guide::STEPS.len() {
            rt.frame(0.016);
            let spotlight = rect_on_screen(&rt, "guide-spotlight-0");
            let card = rect_on_screen(&rt, "guide-card");
            assert!(
                card[0] >= 0.0 && card[1] >= 0.0,
                "step {index} keeps the card inside the window at {size:?}: {card:?}"
            );
            assert!(
                card[0] + card[2] <= w + 0.5 && card[1] + card[3] <= h + 0.5,
                "step {index} keeps the card inside the window at {size:?}: {card:?}"
            );
            assert!(
                !overlaps(card, spotlight),
                "step {index} keeps the card off its spotlight at {size:?}: {card:?} vs {spotlight:?}"
            );
            if index + 1 < super::guide::STEPS.len() {
                press_key(&mut rt, "guide-next");
            }
        }
    }
}

#[test]
fn the_presentation_walkthrough_falls_back_to_layers_when_the_toolbar_hides_the_scene_tool() {
    // Wide: the Scene tool is on the toolbar and is the spotlight.
    let mut s = state();
    s.guide.testing = false;
    assert!(s.start_walkthrough("present"));
    let mut rt = Runtime::new(
        s,
        view::view,
        (1500.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.frame(0.016);
    rt.update(|s, _| s.guide_next());
    rt.frame(0.016);
    assert_eq!(rt.state.guide.tour.as_ref().unwrap().step, 1);
    let scene = rect_on_screen(&rt, "tool-scene");
    let spotlight = rect_on_screen(&rt, "guide-spotlight-0");
    assert!(
        spotlight[0] <= scene[0] && spotlight[1] <= scene[1],
        "the wide toolbar spotlights tool-scene"
    );

    // Narrow: tool-scene is hidden, so the same step points at Layers instead.
    let mut s = state();
    s.guide.testing = false;
    assert!(s.start_walkthrough("present"));
    let mut rt = Runtime::new(
        s,
        view::view,
        (960.0, 700.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.frame(0.016);
    rt.update(|s, _| s.guide_next());
    rt.frame(0.016);
    assert!(
        !on_screen(&rt, "tool-scene"),
        "the compact toolbar hides Scene"
    );
    let layers = rect_on_screen(&rt, "layers-toggle");
    let spotlight = rect_on_screen(&rt, "guide-spotlight-0");
    assert!(
        spotlight[0] <= layers[0]
            && spotlight[1] <= layers[1]
            && spotlight[0] + spotlight[2] >= layers[0] + layers[2]
            && spotlight[1] + spotlight[3] >= layers[1] + layers[3],
        "the narrow toolbar falls back to layers-toggle: {spotlight:?} vs {layers:?}"
    );
}

#[test]
fn the_explore_step_offers_optional_setup_and_tutorials_with_done_and_skip() {
    for (key, expected) in [
        ("guide-tutorials", Modal::Tutorials),
        ("guide-setup", Modal::Setup),
    ] {
        let mut s = state();
        s.guide.testing = false;
        s.start_tour();
        let mut rt = rt_for(s);
        rt.frame(0.016);
        for _ in 0..5 {
            press_key(&mut rt, "guide-next");
        }
        assert_eq!(rt.state.guide.tour.as_ref().unwrap().step, 5);
        for control in ["guide-setup", "guide-tutorials", "guide-skip", "guide-next"] {
            assert!(
                on_screen(&rt, control),
                "{control} is available on the Explore step"
            );
        }
        press_key(&mut rt, key);
        assert_eq!(rt.state.modal, expected, "{key} opens its optional path");
        assert!(rt.state.guide.tour.is_none(), "{key} closes the tour");
    }
}

#[test]
fn every_library_guide_me_walkthrough_highlights_real_controls_and_is_skippable() {
    for walkthrough in super::guide::WALKTHROUGHS {
        if walkthrough.id == "files" {
            // The separate files tour has its own sidebar and active-pill test below.
            continue;
        }
        for size in [(1500.0, 800.0), (960.0, 700.0)] {
            let mut s = state();
            s.guide.testing = false;
            let before = s.store.document.clone();
            let revision = s.store.revision;
            assert!(
                s.start_walkthrough(walkthrough.id),
                "{} starts",
                walkthrough.id
            );
            let mut rt = Runtime::new(
                s,
                view::view,
                size,
                Env {
                    system_dark: false,
                    scale: 1.0,
                },
            );
            rt.on_key = Some(on_key);
            rt.frame(0.0);
            rt.frame(0.016);
            for (index, step) in walkthrough.steps.iter().enumerate() {
                rt.frame(0.016);
                assert_eq!(
                    rt.state.guide.tour.as_ref().unwrap().step,
                    index,
                    "{} step {index}",
                    walkthrough.id
                );
                assert!(
                    on_screen(&rt, "guide-card"),
                    "{} step {index} has a tour card",
                    walkthrough.id
                );
                let target = step
                    .targets
                    .iter()
                    .find(|key| on_screen(&rt, key))
                    .unwrap_or_else(|| {
                        panic!(
                            "{} step {index} ({}) has a laid-out target at {size:?}",
                            walkthrough.id, step.title
                        )
                    });
                let spotlight = rect_on_screen(&rt, "guide-spotlight-0");
                let target_rect = rect_on_screen(&rt, target);
                assert!(
                    overlaps(spotlight, target_rect),
                    "{} step {index} spotlights {target} at {size:?}: {spotlight:?} vs {target_rect:?}",
                    walkthrough.id
                );
                assert!(
                    !overlaps(spotlight, rect_on_screen(&rt, "guide-card")),
                    "{} step {index} keeps its card off the spotlight at {size:?}",
                    walkthrough.id
                );
                if index + 1 < walkthrough.steps.len() {
                    press_key(&mut rt, "guide-next");
                }
            }
            // The last step closes with Done without completing the welcome tour or editing.
            press_key(&mut rt, "guide-next");
            assert!(rt.state.guide.tour.is_none(), "{} finishes", walkthrough.id);
            assert!(
                !rt.state.guide.tour_completed,
                "{} does not mark the welcome tour complete",
                walkthrough.id
            );
            assert_eq!(rt.state.store.document, before);
            assert_eq!(rt.state.store.revision, revision);

            // Every walkthrough is skippable both with Skip and Escape.
            for key in [Some("guide-skip"), None] {
                let mut s = state();
                s.guide.testing = false;
                assert!(s.start_walkthrough(walkthrough.id));
                let mut rt = rt_for(s);
                rt.frame(0.016);
                if let Some(key) = key {
                    press_key(&mut rt, key);
                } else {
                    rt.key(KeyEvent {
                        key: Key::Escape,
                        mods: Mods::default(),
                    });
                    rt.frame(0.016);
                }
                assert!(
                    rt.state.guide.tour.is_none(),
                    "{} skips with {}",
                    walkthrough.id,
                    key.unwrap_or("Escape")
                );
                assert!(!rt.state.guide.tour_completed);
            }
        }
    }
}

// --- AI Tidy mode: local, deterministic, no model. See assist.rs and region.rs. ---

/// Two untidy boxes on the left, two in a clean row far to the right.
fn untidy_pair() -> AppState {
    let mut s = state();
    for (id, x, y) in [
        ("a", 213.0f32, 301.0f32),
        ("b", 389.0, 313.0),
        ("c", 800.0, 300.0),
        ("d", 960.0, 300.0),
    ] {
        let mut e = rect_at(id, x, y);
        e.w = 96.0;
        e.h = 48.0;
        s.store.document.elements.push(e);
    }
    s
}

fn element_named<'a>(s: &'a AppState, id: &str) -> &'a Element {
    s.store
        .document
        .elements
        .iter()
        .find(|e| e.id == id)
        .unwrap()
}

#[test]
fn an_empty_prompt_never_tidies_the_canvas() {
    // Even with a model connected, Enter on an empty prompt only complains: nothing is tidied
    // and no job starts. Tidy is a region-bar action, not something the prompt does.
    let mut s = untidy_pair();
    s.client = Some(ai::Client::dummy_for_test());
    s.show_prompt();
    let before = s.store.document.clone();
    s.submit_prompt(&mut Tx::default());
    assert_eq!(s.error.as_deref(), Some("Enter a prompt first"));
    assert!(s.ai_panel.open, "the panel stays open for the prompt");
    assert_eq!(s.working_jobs(), 0);
    assert_eq!(s.store.document, before, "nothing was tidied");
    assert!(!s.status.starts_with("Tidied"), "{}", s.status);
}

/// A drawing saved as a file with one rectangle. Its status is set to one that a view change must
/// leave alone.
fn saved_drawing(name: &str) -> (AppState, PathBuf, PathBuf) {
    let dir = test_directory(name);
    let path = dir.join("drawing.rune-canvas.json");
    let mut s = state();
    s.insert("rect");
    s.save_named(path.clone()).unwrap();
    s.status = "Opened".into();
    (s, dir, path)
}

/// Writes a drawing file with the view it stores, and returns the bytes written.
fn write_drawing(path: &std::path::Path, document: &Document) -> Vec<u8> {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let bytes = serde_json::to_vec(document).unwrap();
    std::fs::write(path, &bytes).unwrap();
    bytes
}

/// Opens a drawing file the way File > Open does.
fn open_file(s: &mut AppState, path: &std::path::Path) {
    let bytes = std::fs::read(path).unwrap();
    let document = persistence::load(path).unwrap().0;
    s.perform_document_action(DocumentAction::Open {
        path: path.to_path_buf(),
        document,
        bytes: Some(bytes),
    })
    .unwrap();
}

/// Lets the window run for well past the old two-second idle delay, polling it as the window does.
fn run_past_idle(s: &mut AppState) {
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(100));
        s.poll(&mut Tx::default());
    }
}

#[test]
fn moving_the_view_never_saves_or_touches_the_status() {
    let (mut s, dir, path) = saved_drawing("view-quiet");
    let bytes = std::fs::read(&path).unwrap();
    s.wheel(WheelEvent::new(30.0, -20.0));
    let mods = Mods {
        ctrl: true,
        ..Default::default()
    };
    s.wheel(WheelEvent::new(0.0, -100.0).at(200.0, 180.0).mods(mods));
    s.zoom_to(2.0);
    s.zoom_by(0.5);
    s.fit(false);
    s.space_held = true;
    s.space_pan = Some([0.0, 0.0]);
    assert!(s.continue_space_pan(12.0, 9.0, true));
    s.poll(&mut Tx::default());
    run_past_idle(&mut s);
    assert_eq!(s.status, "Opened");
    assert!(!s.saving);
    let p = s.persistence.as_ref().unwrap();
    assert!(p.events.try_recv().is_err(), "nothing is reported");
    p.flush().unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "the file is not written while the view moves"
    );
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_real_edit_after_panning_writes_the_view_the_file_had() {
    let (mut s, dir, path) = saved_drawing("view-edit");
    let stored = persistence::load(&path).unwrap().0.viewport;
    s.wheel(WheelEvent::new(25.0, 35.0));
    assert_ne!(s.store.document.viewport, stored, "the window is panned");
    s.insert("ellipse");
    assert_eq!(s.status, "Saving…");
    s.persistence.as_ref().unwrap().flush().unwrap();
    let saved = persistence::load(&path).unwrap().0;
    assert_eq!(saved.viewport, stored, "the file keeps its own view");
    assert_eq!(saved.elements.len(), 2);
    assert_ne!(
        s.store.document.viewport, stored,
        "the window keeps the view it shows"
    );
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn switching_documents_keeps_the_view_the_file_had() {
    let (mut s, dir, path) = saved_drawing("view-switch");
    let stored = persistence::load(&path).unwrap().0.viewport;
    s.wheel(WheelEvent::new(-60.0, 15.0));
    s.new_document();
    assert!(s.file.is_none(), "the new drawing replaced the old one");
    assert_eq!(persistence::load(&path).unwrap().0.viewport, stored);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn closing_keeps_the_view_the_file_had() {
    let (mut s, dir, path) = saved_drawing("view-close");
    let stored = persistence::load(&path).unwrap().0.viewport;
    s.wheel(WheelEvent::new(12.0, 48.0));
    let recovery = dir.join("recovery");
    keep_unsaved_work(&mut s, std::slice::from_ref(&recovery)).unwrap();
    assert_eq!(persistence::load(&path).unwrap().0.viewport, stored);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn undo_and_redo_keep_the_view_on_screen() {
    let mut s = state();
    s.insert("rect");
    s.wheel(WheelEvent::new(30.0, 10.0));
    let panned = s.store.document.viewport.clone();
    s.undo(false);
    assert!(
        s.store.document.elements.is_empty(),
        "the rectangle is undone"
    );
    assert_eq!(s.store.document.viewport, panned);
    s.undo(true);
    assert_eq!(s.store.document.viewport, panned);
}

#[test]
fn an_opened_drawing_is_fitted_once_the_window_knows_its_size() {
    let dir = test_directory("open-fit");
    let path = dir.join("far.rune-canvas.json");
    let mut doc = Document::default();
    doc.elements.push(rect_at("far", 4000.0, 3000.0));
    doc.viewport = Viewport {
        pan_x: 5.0,
        pan_y: 7.0,
        zoom: 0.5,
    };
    let bytes = write_drawing(&path, &doc);
    let mut s = state();
    s.fits_opened_drawings = true;
    // The window has no size yet: opening a file does not fit it until the first layout measures it.
    s.canvas_size = [0.0, 0.0];
    open_file(&mut s, &path);
    assert_eq!(
        s.store.document.viewport, doc.viewport,
        "nothing is fitted before the window has its size"
    );
    s.canvas_size = [800.0, 600.0];
    s.apply_pending_fit();
    let bounds = crate::geometry::content_bounds(&s.store.document, |_| true).unwrap();
    let [left, top] = s.world_to_screen(bounds[0], bounds[1]);
    let [right, bottom] = s.world_to_screen(bounds[2], bounds[3]);
    assert!(
        left >= 0.0 && top >= 0.0 && right <= 800.0 && bottom <= 600.0,
        "the drawing fits the window: {bounds:?} in {:?}",
        s.store.document.viewport
    );
    assert_ne!(s.store.document.viewport, doc.viewport);
    assert!(!s.fit_pending);
    s.wheel(WheelEvent::new(10.0, 0.0));
    let panned = s.store.document.viewport.clone();
    s.apply_pending_fit();
    assert_eq!(s.store.document.viewport, panned, "the fit happens once");
    s.persistence.as_ref().unwrap().flush().unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "the file is not rewritten"
    );
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_empty_drawing_opens_at_the_default_view_and_keeps_its_stored_view() {
    let dir = test_directory("open-empty");
    let path = dir.join("empty.rune-canvas.json");
    let doc = Document {
        viewport: Viewport {
            pan_x: 5.0,
            pan_y: 7.0,
            zoom: 0.5,
        },
        ..Document::default()
    };
    write_drawing(&path, &doc);
    let mut s = state();
    s.fits_opened_drawings = true;
    open_file(&mut s, &path);
    s.canvas_size = [800.0, 600.0];
    s.apply_pending_fit();
    assert_eq!(s.store.document.viewport, Viewport::default());
    assert_eq!(s.file_viewport, doc.viewport, "the file keeps its view");
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_an_interactive_window_fits_an_opened_drawing() {
    assert!(fits_opened_drawings(false, false, false));
    assert!(
        !fits_opened_drawings(true, false, false),
        "--snap, --tree, --video and --script keep the stored view"
    );
    assert!(
        !fits_opened_drawings(false, true, false),
        "canvas-only pictures keep the stored view"
    );
    assert!(
        !fits_opened_drawings(false, false, true),
        "replays and headless runs keep the stored view"
    );
}

#[test]
fn a_headless_open_keeps_the_view_the_file_stores() {
    let dir = test_directory("open-headless");
    let path = dir.join("stored.rune-canvas.json");
    let mut doc = Document::default();
    doc.elements.push(rect_at("far", 4000.0, 3000.0));
    doc.viewport = Viewport {
        pan_x: 5.0,
        pan_y: 7.0,
        zoom: 0.5,
    };
    write_drawing(&path, &doc);
    let mut s = state();
    open_file(&mut s, &path);
    assert!(!s.fit_pending, "a headless open is not fitted");
    s.canvas_size = [800.0, 600.0];
    s.apply_pending_fit();
    assert_eq!(s.store.document.viewport, doc.viewport);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reloading_an_external_change_keeps_the_view_on_screen() {
    let (mut s, dir, path) = saved_drawing("view-external");
    s.wheel(WheelEvent::new(40.0, 30.0));
    let on_screen = s.store.document.viewport.clone();
    let mut external = s.store.document.clone();
    external.meta.title = "External".into();
    external.viewport = Viewport {
        pan_x: -90.0,
        pan_y: 12.0,
        zoom: 3.0,
    };
    std::fs::write(&path, serde_json::to_vec(&external).unwrap()).unwrap();
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(100));
        s.poll(&mut Tx::default());
        if s.status == "Reloaded external changes" {
            break;
        }
    }
    assert_eq!(s.status, "Reloaded external changes");
    assert_eq!(s.store.document.meta.title, "External");
    assert_eq!(s.store.document.viewport, on_screen, "the view stays put");
    assert_eq!(
        s.file_viewport, external.viewport,
        "the file's view is the reloaded one"
    );
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn panning_an_untitled_drawing_leaves_its_status_alone() {
    let mut s = state();
    s.insert("rect");
    s.status = "Exported the drawing".into();
    s.wheel(WheelEvent::new(10.0, 10.0));
    s.zoom_to(1.5);
    assert_eq!(s.status, "Exported the drawing");
    assert!(s.persistence.is_none(), "an untitled drawing has no file");
}

#[test]
fn jumping_to_a_scene_moves_the_view_without_saving_or_touching_the_status() {
    let (mut s, dir, path) = saved_drawing("scene-jump");
    let id = s
        .add_scene([400.0, 300.0, 600.0, 450.0])
        .expect("a scene is added");
    s.persistence.as_ref().unwrap().flush().unwrap();
    s.poll(&mut Tx::default());
    s.status = "Opened".into();
    let saved = persistence::load(&path).unwrap().0;
    let before = s.store.document.viewport.clone();

    s.select_scene(&id);

    assert_ne!(
        s.store.document.viewport, before,
        "the view moved to the scene"
    );
    assert_eq!(s.status, "Opened", "the status is unchanged");
    assert!(!s.saving);
    let p = s.persistence.as_ref().unwrap();
    assert!(p.events.try_recv().is_err(), "no save is reported");
    p.flush().unwrap();
    assert_eq!(
        persistence::load(&path).unwrap().0,
        saved,
        "nothing is written"
    );
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

// --- Interactive editing on large drawings ------------------------------------------------

/// A drawing of `count` rectangles. `target` sits at (300, 300) with a neighbour whose left edge
/// is at x = 500, so a rightward drag snaps exactly as it does on a small drawing; every other
/// rectangle is far away, so it costs the document's size without changing the snap answer.
fn crowded(count: usize) -> AppState {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("target", 300.0, 300.0));
    doc.elements.push(rect_at("edge", 500.0, 3000.0));
    doc.elements.push(rect_at("mate-a", 500.0, 500.0));
    doc.elements.push(rect_at("mate-b", 500.0, 600.0));
    for i in doc.elements.len()..count.max(4) {
        let x = 2000.0 + (i % 20) as f32 * 400.0;
        let y = 5000.0 + (i / 20) as f32 * 300.0;
        doc.elements.push(rect_at(&format!("filler-{i}"), x, y));
    }
    s.store = Store::new(doc).unwrap();
    s
}

#[test]
fn moving_a_shape_snaps_its_edge_to_a_neighbour_and_shows_the_guide() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 500.0, 600.0));
    s.selected = vec!["a".into()];
    let mut rt = rt_for(s);
    // 43 points right would put a's right edge at 503; b's left edge at 500 is 3 away.
    rt.pointer_down(380.0, 350.0);
    rt.pointer_move(423.0, 350.0);
    rt.frame(0.016);
    assert_eq!(
        rt.state.snap_guides,
        vec![[340.0, 300.0, 500.0, 400.0]],
        "the guide joins the two touching edges"
    );
    let a = element_named(&rt.state, "a");
    assert_eq!((a.x, a.y), (340.0, 300.0), "the right edge lands on b");
    rt.pointer_up(423.0, 350.0);
    rt.frame(0.02);
    assert!(rt.state.snap_guides.is_empty(), "the guide goes at release");
    assert_eq!(element_named(&rt.state, "a").x, 340.0);
    assert!(rt.state.store.undo(), "the move is one undo step");
    assert_eq!(element_named(&rt.state, "a").x, 300.0);
}

#[test]
fn ctrl_while_moving_rounds_the_first_selected_shape_to_the_grid() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let mut rt = rt_for(s);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
        ctrl: true,
        ..Mods::default()
    }));
    rt.pointer_down(380.0, 350.0);
    rt.pointer_move(423.0, 350.0);
    rt.frame(0.016);
    let a = element_named(&rt.state, "a");
    assert_eq!(
        (a.x, a.y),
        (336.0, 304.0),
        "round(343 / 16) * 16 = 336, round(300 / 16) * 16 = 304"
    );
    assert!(
        rt.state.snap_guides.is_empty(),
        "the grid replaces neighbour snapping"
    );
    rt.pointer_up(423.0, 350.0);
    rt.frame(0.02);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
}

#[test]
fn escape_cancels_a_move_and_restores_the_drawing_exactly() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let before = s.store.document.clone();
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_move(600.0, 500.0);
    rt.frame(0.016);
    assert_ne!(rt.state.store.document, before, "the drag moved the shape");
    rt.key(key(Key::Escape));
    rt.frame(0.02);
    assert_eq!(rt.state.store.document, before, "Escape puts it back");
    assert!(!rt.state.store.undo(), "a cancelled move leaves no history");
}

#[test]
fn a_multi_selection_move_carries_every_selected_shape_by_the_same_delta() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 500.0, 300.0));
    s.store.document.elements.push(rect_at("c", 700.0, 300.0));
    s.selected = vec!["a".into(), "b".into(), "c".into()];
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_move(417.0, 373.0);
    rt.frame(0.016);
    for (id, x) in [("a", 300.0), ("b", 500.0), ("c", 700.0)] {
        let e = element_named(&rt.state, id);
        assert_eq!((e.x, e.y), (x + 37.0, 323.0), "{id} keeps its offset");
    }
    rt.pointer_up(417.0, 373.0);
    rt.frame(0.02);
}

#[test]
fn snapping_stays_exact_on_a_drawing_of_a_thousand_elements() {
    let mut s = crowded(1000);
    s.selected = vec!["target".into()];
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_move(423.0, 350.0);
    rt.frame(0.016);
    assert_eq!(
        rt.state.snap_guides,
        vec![[340.0, 300.0, 500.0, 400.0]],
        "the cache finds the same neighbour among a thousand"
    );
    let target = element_named(&rt.state, "target");
    assert_eq!((target.x, target.y), (340.0, 300.0));
    rt.pointer_up(423.0, 350.0);
    rt.frame(0.02);
    assert!(rt.state.store.undo());
    assert_eq!(element_named(&rt.state, "target").x, 300.0);
}

#[test]
fn a_multi_selection_moves_exactly_on_a_drawing_of_a_thousand_elements() {
    let mut s = crowded(1000);
    s.selected = vec!["target".into(), "mate-a".into(), "mate-b".into()];
    let mut rt = rt_for(s);
    rt.pointer_down(380.0, 350.0);
    rt.pointer_move(417.0, 373.0);
    rt.frame(0.016);
    for (id, x, y) in [
        ("target", 300.0, 300.0),
        ("mate-a", 500.0, 500.0),
        ("mate-b", 500.0, 600.0),
    ] {
        let e = element_named(&rt.state, id);
        assert_eq!((e.x, e.y), (x + 37.0, y + 23.0), "{id} moved by the drag");
    }
    rt.pointer_up(417.0, 373.0);
    rt.frame(0.02);
}

/// The snapping scan as it was before the cache: every neighbour's three coordinates against
/// every moving edge, in document order. The optimized search must agree with it exactly.
fn slow_snap(
    document: &Document,
    ids: &[String],
    dx: f32,
    dy: f32,
    reach: f32,
    scenes_on: bool,
) -> (f32, f32, Vec<[f32; 4]>) {
    let moving: Vec<&Element> = document
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id))
        .collect();
    if moving.is_empty() {
        return (dx, dy, Vec::new());
    }
    let (mut l, mut t, mut r, mut b) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for e in &moving {
        l = l.min(e.x);
        t = t.min(e.y);
        r = r.max(e.x + e.w);
        b = b.max(e.y + e.h);
    }
    let (l, t, r, b) = (l + dx, t + dy, r + dx, b + dy);
    let cx = (l + r) / 2.0;
    let cy = (t + b) / 2.0;
    let others: Vec<&Element> = document
        .elements
        .iter()
        .filter(|e| {
            !ids.contains(&e.id) && !e.hidden && super::scene_edit::can_pick_with(scenes_on, e)
        })
        .collect();
    let mut best_x: Option<(f32, f32)> = None;
    let mut best_y: Option<(f32, f32)> = None;
    for e in &others {
        for target in [e.x, e.x + e.w / 2.0, e.x + e.w] {
            for value in [l, cx, r] {
                let d = (target - value).abs();
                if d <= reach && best_x.is_none_or(|(_, bd)| d < bd) {
                    best_x = Some((target - value, d));
                }
            }
        }
        for target in [e.y, e.y + e.h / 2.0, e.y + e.h] {
            for value in [t, cy, b] {
                let d = (target - value).abs();
                if d <= reach && best_y.is_none_or(|(_, bd)| d < bd) {
                    best_y = Some((target - value, d));
                }
            }
        }
    }
    let mut guides = Vec::new();
    let snapped_dx = dx + best_x.map_or(0.0, |(delta, _)| delta);
    let snapped_dy = dy + best_y.map_or(0.0, |(delta, _)| delta);
    if let Some((delta, _)) = best_x {
        guides.push([l + delta, (t + dy).min(t), r + delta, (b + dy).max(b)]);
    }
    if let Some((delta, _)) = best_y {
        guides.push([(l + dx).min(l), t + delta, (r + dx).max(r), b + delta]);
    }
    (snapped_dx, snapped_dy, guides)
}

/// A small deterministic generator, so a failure can be repeated exactly.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }

    fn below(&mut self, bound: u32) -> u32 {
        self.next() % bound
    }
}

#[test]
fn cached_snapping_matches_the_full_scan_on_ties_and_duplicates() {
    let mut rng = Lcg(0x5eed);
    for _ in 0..300 {
        let mut document = Document::default();
        for i in 0..4 + rng.below(18) {
            let mut e = Element::new("rect", 0.0, 0.0);
            e.id = format!("e{i}");
            // Multiples of four make coincident edges and equally distant targets common.
            e.x = (rng.below(60) * 4) as f32;
            e.y = (rng.below(60) * 4) as f32;
            e.w = (1 + rng.below(20) * 4) as f32;
            e.h = (1 + rng.below(20) * 4) as f32;
            e.hidden = rng.below(8) == 0;
            if rng.below(12) == 0 {
                e.kind = "scene".into();
            }
            document.elements.push(e);
        }
        let ids: Vec<String> = document
            .elements
            .iter()
            .filter(|_| rng.below(3) == 0)
            .map(|e| e.id.clone())
            .collect();
        let ids = if ids.is_empty() {
            vec![document.elements[0].id.clone()]
        } else {
            ids
        };
        let dx = rng.below(31) as f32 - 15.0;
        let dy = rng.below(31) as f32 - 15.0;
        let reach = 2.0 + rng.below(12) as f32;
        let scenes_on = rng.below(2) == 0;
        let cache = super::gesture::MoveCache::new(&document, &ids, scenes_on);
        let fast = super::gesture::snap_delta(&cache, dx, dy, reach);
        let slow = slow_snap(&document, &ids, dx, dy, reach, scenes_on);
        assert_eq!(
            (fast.0.to_bits(), fast.1.to_bits()),
            (slow.0.to_bits(), slow.1.to_bits()),
            "delta differs for ids {ids:?}, dx {dx}, dy {dy}, reach {reach}"
        );
        assert_eq!(fast.2.len(), slow.2.len(), "guide count differs");
        for (a, b) in fast.2.iter().zip(&slow.2) {
            assert_eq!(
                a.map(f32::to_bits),
                b.map(f32::to_bits),
                "guide differs for ids {ids:?}"
            );
        }
    }
}

#[test]
fn resizing_a_multi_selection_scales_every_shape_and_escape_restores_it() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 600.0, 300.0));
    s.selected = vec!["a".into(), "b".into()];
    let before = s.store.document.clone();
    let mut rt = rt_for(s);
    // The shared box is [300, 300, 760, 400]; its south-east handle grows it to 500 by 140.
    rt.pointer_down(760.0, 400.0);
    rt.pointer_move(800.0, 440.0);
    rt.frame(0.016);
    let a = element_named(&rt.state, "a");
    let b = element_named(&rt.state, "b");
    let scale = 500.0 / 460.0;
    assert!((a.w - 160.0 * scale).abs() < 0.01, "a keeps its share");
    assert!((a.h - 140.0).abs() < 0.01);
    assert!((b.x - (300.0 + 300.0 * scale)).abs() < 0.01, "b moves out");
    assert!((b.w - 160.0 * scale).abs() < 0.01);
    rt.key(key(Key::Escape));
    rt.frame(0.02);
    assert_eq!(rt.state.store.document, before, "Escape puts both back");
    assert!(
        !rt.state.store.undo(),
        "a cancelled resize leaves no history"
    );
}

#[test]
fn rotating_a_multi_selection_turns_every_shape_around_the_shared_centre() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 600.0, 300.0));
    s.selected = vec!["a".into(), "b".into()];
    let before = s.store.document.clone();
    let mut rt = rt_for(s);
    // The shared box is [300, 300, 760, 400], so its rotate handle is at (530, 274).
    rt.pointer_down(530.0, 274.0);
    rt.pointer_move(700.0, 350.0);
    rt.frame(0.016);
    let a = element_named(&rt.state, "a");
    let b = element_named(&rt.state, "b");
    assert!((a.rotation - 90.0).abs() < 0.01, "a turned 90 degrees");
    assert!((a.x + a.w / 2.0 - 530.0).abs() < 0.01);
    assert!((a.y + a.h / 2.0 - 200.0).abs() < 0.01, "a orbits the pivot");
    assert!((b.rotation - 90.0).abs() < 0.01);
    assert!((b.x + b.w / 2.0 - 530.0).abs() < 0.01);
    assert!((b.y + b.h / 2.0 - 500.0).abs() < 0.01, "b orbits the pivot");
    rt.key(key(Key::Escape));
    rt.frame(0.02);
    assert_eq!(rt.state.store.document, before, "Escape puts both back");
    assert!(
        !rt.state.store.undo(),
        "a cancelled rotate leaves no history"
    );
}

#[test]
fn a_marquee_around_a_group_carries_every_member_on_a_large_drawing() {
    let mut s = crowded(1000);
    for e in &mut s.store.document.elements {
        if e.id == "mate-a" || e.id == "mate-b" {
            e.group = Some("g".into());
        }
    }
    let mut rt = rt_for(s);
    // Dragging up-left encloses mate-a only; its group must bring mate-b along.
    rt.pointer_down(670.0, 690.0);
    rt.pointer_move(490.0, 490.0);
    rt.pointer_up(490.0, 490.0);
    rt.frame(0.02);
    let mut selected = rt.state.selected.clone();
    selected.sort();
    assert_eq!(selected, ["mate-a", "mate-b"]);
}

#[test]
fn wheel_over_a_covered_markdown_card_pans_the_canvas() {
    let mut s = wheel_state();
    // A shape drawn above the card: the hit test must find it, not the card beneath.
    s.store
        .document
        .elements
        .push(rect_at("cover", 120.0, 120.0));
    assert!(s.wheel(WheelEvent::new(4.0, -40.0).at(200.0, 180.0)));
    assert_eq!(
        s.store.document.viewport.pan_y, -40.0,
        "the shape above blocks the card's scrolling"
    );
    assert_eq!(s.store.document.viewport.pan_x, 4.0);
    assert!(s.md_scroll.is_empty());
}

#[test]
fn the_wheel_only_prunes_stale_markdown_scrolls_when_a_card_is_under_the_pointer() {
    let mut s = wheel_state();
    s.md_scroll.insert("gone".into(), 30.0);
    assert!(s.wheel(WheelEvent::new(0.0, -10.0).at(10.0, 10.0)));
    assert_eq!(s.store.document.viewport.pan_y, -10.0);
    assert!(
        s.md_scroll.contains_key("gone"),
        "with no card at the pointer the scroll map is not touched"
    );
    assert!(s.wheel(WheelEvent::new(0.0, -10.0).at(200.0, 180.0)));
    assert!(
        !s.md_scroll.contains_key("gone"),
        "a card at the pointer prunes the map as before"
    );
    assert_eq!(s.md_scroll.get("md"), Some(&10.0));
}

#[test]
fn wheel_pans_a_large_drawing_with_no_markdown_card_under_the_pointer() {
    let mut s = crowded(1000);
    assert!(s.wheel(WheelEvent::new(5.0, -40.0).at(180.0, 150.0)));
    assert_eq!(s.store.document.viewport.pan_y, -40.0);
    assert_eq!(s.store.document.viewport.pan_x, 5.0);
    assert!(s.md_scroll.is_empty());
}

// ----- Concurrent jobs and claims (docs design §5 and §9) -----

/// An AI result that adds one 100-unit box, as a Finished patch.
fn patch_adding(id: &str, x: f32, y: f32) -> crate::scene::Patch {
    crate::scene::Patch {
        base_revision: 0,
        operation_id: id.into(),
        summary: id.into(),
        delete_ids: vec![],
        upsert_elements: vec![rect_at(id, x, y)],
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    }
}

#[test]
fn two_region_jobs_run_at_once_and_both_commit() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("left", 0.0, 0.0));
    doc.elements.push(rect_at("right", 500.0, 0.0));
    s.store = Store::new(doc).unwrap();
    let a = start_job_in(
        &mut s,
        "ses_a",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );
    let b = start_job_in(
        &mut s,
        "ses_b",
        crate::claims::Area::Region([490.0, -10.0, 650.0, 150.0]),
    );
    assert_eq!(s.working_jobs(), 2);
    assert!(s.job_by_claim(a).unwrap().running());
    assert!(s.job_by_claim(b).unwrap().running());

    for (session, id, x) in [("ses_a", "new-a", 0.0), ("ses_b", "new-b", 500.0)] {
        s.tx.send(Event::Finished {
            session_id: session.into(),
            patch: Some(patch_adding(id, x, 200.0)),
        })
        .unwrap();
    }
    s.poll(&mut Tx::default());
    let ids: Vec<&str> = s
        .store
        .document
        .elements
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(ids, ["left", "right", "new-a", "new-b"]);
    assert_eq!(s.working_jobs(), 0);
    assert_eq!(
        s.jobs
            .iter()
            .filter(|j| matches!(j.state, super::jobs::JobState::Done { changed: true, .. }))
            .count(),
        2
    );
    assert!(s.claims.iter().next().is_none(), "both claims are released");
}

#[test]
fn an_overlapping_request_queues_and_starts_when_the_first_finishes() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("frozen", 0.0, 0.0));
    s.store = Store::new(doc).unwrap();
    let first = start_job_in(
        &mut s,
        "ses_1",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );
    // The second request overlaps the first, so it waits in line rather than being refused.
    let second = s
        .claims
        .request(
            &s.store.document,
            crate::claims::Holder::Run {
                session: String::new(),
            },
            crate::claims::Area::Region([120.0, 0.0, 260.0, 100.0]),
            "second",
            true,
        )
        .unwrap();
    assert_eq!(
        s.claims.get(second).unwrap().state,
        crate::claims::ClaimState::Queued
    );
    s.jobs.push({
        let mut job = super::jobs::Job::new(
            second,
            super::jobs::JobHolder::Run,
            ai::Mode::Draw,
            "second".into(),
            crate::claims::Area::Region([120.0, 0.0, 260.0, 100.0]),
        );
        job.state = super::jobs::JobState::Queued;
        job
    });

    s.tx.send(Event::Finished {
        session_id: "ses_1".into(),
        patch: Some(patch_adding("new-1", 300.0, 300.0)),
    })
    .unwrap();
    s.poll(&mut Tx::default());
    assert!(s.job_by_claim(first).is_none_or(|j| j.settled()));
    // Without a model connection the started job fails at once, and its claim is released. That
    // shows the queued job was started rather than left waiting.
    assert!(matches!(
        s.job_by_claim(second).unwrap().state,
        super::jobs::JobState::Failed { .. }
    ));
    assert!(s.claims.get(second).is_none());
}

#[test]
fn a_selection_only_request_locks_its_padded_box() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("a", 0.0, 0.0));
    doc.elements.push(rect_at("b", 400.0, 0.0));
    s.store = Store::new(doc.clone()).unwrap();
    s.selected = vec!["a".into()];
    let expected = crate::claims::padded_selection(&doc, &["a".into()]).unwrap();
    assert_eq!(s.area_for_ai(), expected);
    assert!(matches!(
        s.area_for_ai(),
        crate::claims::Area::Elements { ref ids, .. } if ids == &["a".to_owned()]
    ));
}

#[test]
fn a_request_with_nothing_marked_locks_the_whole_drawing_and_the_next_waits() {
    let mut s = state();
    s.store = Store::new(Document::default()).unwrap();
    assert_eq!(s.area_for_ai(), crate::claims::Area::Whole);
    start_job_in(&mut s, "ses_all", crate::claims::Area::Whole);
    let next = s
        .claims
        .request(
            &s.store.document,
            crate::claims::Holder::Run {
                session: String::new(),
            },
            s.area_for_ai(),
            "next",
            true,
        )
        .unwrap();
    assert_eq!(
        s.claims.get(next).unwrap().state,
        crate::claims::ClaimState::Queued
    );
}

#[test]
fn a_library_patch_commits_only_under_the_jobs_actual_whole_claim() {
    // The commit checks the claim the window granted (registry + the job's
    // retained area), not the scope the result carries: a region job whose
    // patch somehow changes a token is refused whole even with a
    // whole-drawing scope attached, while its element edits land as usual.
    let token_patch = |base_revision: u64| crate::scene::Patch {
        base_revision,
        operation_id: "run".into(),
        summary: "token".into(),
        delete_ids: vec![],
        upsert_elements: vec![],
        components: None,
        tokens: Some(vec![crate::components::DesignToken {
            name: "Brand".into(),
            kind: crate::components::TokenKind::Color,
            value: "#112233".into(),
        }]),
        named_styles: None,
        lineage: None,
    };

    let mut s = state();
    s.store = Store::new(Document::default()).unwrap();
    let base = s.store.document.clone();
    let scoped_claim = start_job_in(
        &mut s,
        "ses_region",
        crate::claims::Area::Region([0.0, 0.0, 100.0, 100.0]),
    );
    s.apply_run_commit(super::assist::PendingCommit {
        claim: scoped_claim,
        // A whole-drawing scope, falsely carried by a region job.
        scope: crate::canvas_api::Scope::everything(),
        base: base.clone(),
        patch: token_patch(s.store.revision),
    });
    assert!(s.store.document.tokens.is_empty(), "nothing landed");
    assert!(
        matches!(
            s.job_by_claim(scoped_claim).unwrap().state,
            super::jobs::JobState::Failed { .. }
        ),
        "the job failed rather than committing"
    );
    assert!(s.error.as_deref().is_some_and(|e| e.contains("whole")));

    let mut s = state();
    s.store = Store::new(Document::default()).unwrap();
    let whole_claim = start_job_in(&mut s, "ses_whole", crate::claims::Area::Whole);
    s.apply_run_commit(super::assist::PendingCommit {
        claim: whole_claim,
        scope: crate::canvas_api::Scope::everything(),
        base: base.clone(),
        patch: token_patch(s.store.revision),
    });
    assert_eq!(
        s.store.document.tokens.len(),
        1,
        "the library change landed"
    );
    assert!(s.store.undo());
    assert!(s.store.document.tokens.is_empty(), "one undo step");

    // The same scoped job shape with an element-only patch (no library
    // sections changed) is untouched by the claim check and lands normally.
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("a", 0.0, 0.0));
    s.store = Store::new(doc).unwrap();
    let base = s.store.document.clone();
    let region_claim = start_job_in(
        &mut s,
        "ses_region2",
        crate::claims::Area::Region([-10.0, -10.0, 210.0, 160.0]),
    );
    let element_patch = crate::scene::Patch {
        base_revision: s.store.revision,
        operation_id: "run".into(),
        summary: "box".into(),
        delete_ids: vec![],
        upsert_elements: vec![rect_at("new", 20.0, 20.0)],
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    };
    let region_scope =
        crate::canvas_api::editor_scope(&["a".to_string()], &[], Some([0.0, 0.0, 200.0, 150.0]));
    s.apply_run_commit(super::assist::PendingCommit {
        claim: region_claim,
        scope: region_scope,
        base,
        patch: element_patch,
    });
    assert_eq!(s.store.document.elements.len(), 2, "the scoped edit landed");
}

#[test]
fn a_person_edit_inside_a_claimed_region_is_refused_and_one_outside_commits() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("in", 0.0, 0.0));
    doc.elements.push(rect_at("out", 500.0, 0.0));
    s.store = Store::new(doc).unwrap();
    start_job_in(
        &mut s,
        "ses_r",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );

    let mut inside = s.store.document.clone();
    inside.elements[0].x = 40.0;
    assert!(!s.commit(inside));
    assert_eq!(s.error.as_deref(), Some(super::jobs::GUARD_MESSAGE));
    assert_eq!(s.store.document.elements[0].x, 0.0);

    // Dragging an unclaimed element into the claimed rectangle is refused too.
    let mut into = s.store.document.clone();
    into.elements[1].x = 20.0;
    into.elements[1].y = 20.0;
    assert!(
        !s.commit(into),
        "a change that lands inside the claim is refused"
    );

    let mut outside = s.store.document.clone();
    outside.elements[1].x = 600.0;
    s.error = None;
    assert!(s.commit(outside));
    assert!(s.error.is_none());
    assert_eq!(s.store.document.elements[1].x, 600.0);
}

#[test]
fn a_drag_that_would_edit_inside_a_claim_starts_no_gesture() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("a", 0.0, 0.0));
    s.store = Store::new(doc).unwrap();
    start_job_in(
        &mut s,
        "ses_d",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );
    s.tool = Tool::Rect;
    let mut rt = rt_for(s);
    rt.frame(0.016);
    let [x, y] = rt.state.world_to_screen(60.0, 60.0);
    rt.pointer_down(x, y);
    let [x2, y2] = rt.state.world_to_screen(90.0, 90.0);
    rt.pointer_move(x2, y2);
    rt.frame(0.02);
    assert!(rt.state.gesture.is_none(), "no gesture starts on the claim");
    assert_eq!(rt.state.error.as_deref(), Some(super::jobs::GUARD_MESSAGE));
    assert_eq!(rt.state.store.document.elements.len(), 1);
}

#[test]
fn an_undo_that_would_change_a_claimed_element_is_refused() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("a", 0.0, 0.0));
    doc.elements.push(rect_at("b", 500.0, 0.0));
    s.store = Store::new(doc).unwrap();
    let mut moved = s.store.document.clone();
    moved.elements[1].x = 520.0;
    assert!(s.commit(moved));
    // A job now owns b; undoing the move would put b back, which it may not do.
    start_job_in(
        &mut s,
        "ses_u",
        crate::claims::Area::Region([480.0, -10.0, 640.0, 150.0]),
    );
    s.undo(false);
    assert_eq!(s.error.as_deref(), Some(super::jobs::GUARD_MESSAGE));
    assert_eq!(
        s.store.document.elements[1].x, 520.0,
        "the undo did not happen"
    );
}

#[test]
fn a_selection_never_holds_an_element_an_ai_job_owns() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("a", 0.0, 0.0));
    doc.elements.push(rect_at("b", 500.0, 0.0));
    s.store = Store::new(doc).unwrap();
    start_job_in(
        &mut s,
        "ses_s",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );
    s.selected = vec!["a".into(), "b".into()];
    s.drop_claimed_selection();
    assert_eq!(s.selected, ["b"]);
}

#[test]
fn a_finished_job_leaves_the_list_after_eight_seconds() {
    let mut s = state();
    s.store = Store::new(Document::default()).unwrap();
    start_job_for(&mut s, "ses_done");
    s.tx.send(Event::Finished {
        session_id: "ses_done".into(),
        patch: None,
    })
    .unwrap();
    s.poll(&mut Tx::default());
    assert_eq!(s.jobs.len(), 1);
    assert!(s.jobs[0].settled(), "a job with no changes is done");
    assert!(!s.expire_settled_jobs(Instant::now() + Duration::from_secs(7)));
    assert_eq!(s.jobs.len(), 1);
    assert!(s.expire_settled_jobs(Instant::now() + Duration::from_secs(9)));
    assert!(s.jobs.is_empty());
}

#[test]
fn a_chat_opens_beside_a_region_job_it_does_not_overlap() {
    use crate::canvas_api::live::{LiveEvent, LiveScene};
    use std::sync::mpsc::sync_channel;

    let mut s = state();
    let dir = test_directory("live-beside");
    s.set_live(true, |waker| {
        crate::canvas_api::live::LiveBridge::in_directory(dir.clone(), waker)
    });
    start_job_in(
        &mut s,
        "ses_region",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );
    // The person marks a free part of the canvas for the chat to draw in.
    s.set_region([400.0, 400.0, 600.0, 600.0]);
    let (reply, answer) = sync_channel::<Result<LiveScene, String>>(1);
    s.handle_live(LiveEvent::Open {
        draft_id: "draft_beside".into(),
        client: "test".into(),
        scope: None,
        wait: false,
        reply,
    });
    assert!(answer.recv().unwrap().is_ok(), "a free region is not busy");
    assert_eq!(s.working_jobs(), 2);
    assert!(s.live_drawing());
    s.cancel_ai();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_chat_scope_becomes_its_claim_and_an_overlapping_scope_is_refused() {
    use crate::canvas_api::live::{ChatScope, LiveEvent, LiveScene};
    use std::sync::mpsc::sync_channel;

    let mut s = state();
    let dir = test_directory("live-scoped");
    s.set_live(true, |waker| {
        crate::canvas_api::live::LiveBridge::in_directory(dir.clone(), waker)
    });
    start_job_in(
        &mut s,
        "ses_region",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );
    let open = |s: &mut AppState, id: &str, region: [f32; 4]| {
        let (reply, answer) = sync_channel::<Result<LiveScene, String>>(1);
        s.handle_live(LiveEvent::Open {
            draft_id: id.into(),
            // The service always sends the holder label: an OpenCode client reads "OpenCode chat".
            client: "OpenCode chat".into(),
            scope: Some(ChatScope::Region(region)),
            wait: false,
            reply,
        });
        answer.recv().unwrap()
    };
    let busy = open(&mut s, "draft_over", [100.0, 100.0, 100.0, 100.0]).unwrap_err();
    assert!(busy.contains("busy where you asked to draw"), "{busy}");
    let scene = open(&mut s, "draft_free", [400.0, 400.0, 200.0, 100.0]).unwrap();
    let claim = scene.claim.expect("the chat is told its claim");
    assert_eq!(claim.rect, Some([400.0, 400.0, 200.0, 100.0]));
    assert_eq!(claim.holder, "OpenCode chat");
    assert_eq!(scene.other_claims.len(), 1, "the region job is reported");
    assert_eq!(s.working_jobs(), 2);
    s.cancel_ai();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_guard_warning_clears_once_no_ai_job_holds_the_canvas() {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("a", 0.0, 0.0));
    s.store = Store::new(doc).unwrap();
    let claim = start_job_in(
        &mut s,
        "ses_w",
        crate::claims::Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );
    let mut moved = s.store.document.clone();
    moved.elements[0].x = 20.0;
    assert!(!s.commit(moved));
    assert_eq!(s.error.as_deref(), Some(super::jobs::GUARD_MESSAGE));
    s.end_job(
        claim,
        super::jobs::JobState::Done {
            at: std::time::Instant::now(),
            changed: false,
        },
    );
    assert_eq!(s.error, None, "the canvas is free again");
}

/// Runs frames until the window has nothing left to do, as a still window would.
fn run_until_settled(rt: &mut Runtime<AppState>) {
    for _ in 0..600 {
        if !rt.frame(1.0 / 120.0) && !rt.has_pending_input() {
            return;
        }
    }
    panic!("the window never settled");
}

/// Advances the clock past Rune's live-only check window without committing, so the next
/// live-only event is checked even if a settle had just committed.
fn quiet(rt: &mut Runtime<AppState>) {
    for _ in 0..10 {
        let before = rt.stats.commits;
        rt.frame(0.3);
        if rt.stats.commits == before {
            return;
        }
    }
    panic!("the window never went quiet");
}

/// A runtime for the interactive editor, with the poll hook wired as main.rs wires it.
fn editor_rt(mut s: AppState) -> Runtime<AppState> {
    s.snapshot_only = false;
    let mut rt = rt_for(s);
    rt.poll = Some(crate::app::poll);
    run_until_settled(&mut rt);
    rt
}

#[test]
fn the_interactive_editor_draws_through_the_camera_tiles_and_dot_grid() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 800.0, 300.0));
    let rt = editor_rt(s);
    assert!(
        on_screen(&rt, "camera-viewport"),
        "the clipped camera window is drawn"
    );
    assert!(on_screen(&rt, "camera-world"), "the camera world is drawn");
    assert!(
        on_screen(&rt, "canvas-grid-pattern"),
        "the dot grid is one cached pixel quad"
    );
    assert!(
        rt.state.tiles.visible_range().is_some(),
        "the tiles have a snapshot to mount"
    );
    assert!(
        !rt.state.tiles.slice_keys().is_empty(),
        "the tiles mount at least one slice"
    );
    assert!(
        on_screen(&rt, "element-a") && on_screen(&rt, "element-b"),
        "the document elements are drawn inside the tiles"
    );
    assert_eq!(rt.state.tiles.tile_zoom(), 1.0);
}

#[test]
fn a_wheel_pan_moves_the_camera_live_with_no_view_commit() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    let mut rt = editor_rt(s);
    // The commit count is what proves the view never ran; the debug self-check would add one.
    rt.check_live_only(false);
    run_until_settled(&mut rt);
    let commits = rt.stats.commits;
    let before = rt.state.camera.pan().get();
    rt.wheel_event(WheelEvent::new(-30.0, -20.0).at(600.0, 400.0));
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits, commits,
        "a pan frame never re-runs the view"
    );
    let pan = rt.state.camera.pan().get();
    assert!((pan[0] - before[0] + 30.0).abs() < 1e-3, "{pan:?}");
    assert!((pan[1] - before[1] + 20.0).abs() < 1e-3, "{pan:?}");
    assert_eq!(
        rt.state.camera.pan_delta().get(),
        [pan[0] - before[0], pan[1] - before[1]],
        "the overlay container follows by the pan delta"
    );
    let viewport = &rt.state.store.document.viewport;
    assert!((viewport.pan_x - pan[0]).abs() < 1e-3);
    assert!((viewport.pan_y - pan[1]).abs() < 1e-3);
}

#[test]
fn a_pan_drag_moves_the_camera_live_with_no_view_commit() {
    let mut s = state();
    s.tool = Tool::Hand;
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    let mut rt = editor_rt(s);
    rt.check_live_only(false);
    run_until_settled(&mut rt);
    // The press starts the pan gesture and commits once; its moves are live.
    rt.pointer_down(600.0, 400.0);
    run_until_settled(&mut rt);
    let commits = rt.stats.commits;
    let before = rt.state.camera.pan().get();
    rt.pointer_move(640.0, 430.0);
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits, commits,
        "a pan-drag frame never re-runs the view"
    );
    let pan = rt.state.camera.pan().get();
    assert!((pan[0] - before[0] - 40.0).abs() < 1e-3, "{pan:?}");
    assert!((pan[1] - before[1] - 30.0).abs() < 1e-3, "{pan:?}");
    rt.pointer_up(640.0, 430.0);
    run_until_settled(&mut rt);
}

#[test]
fn a_ctrl_wheel_zoom_scales_the_tiles_live_then_settles_crisp_after_the_quiet_period() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    let mut rt = editor_rt(s);
    rt.check_live_only(false);
    run_until_settled(&mut rt);
    let commits = rt.stats.commits;
    let mods = Mods {
        ctrl: true,
        ..Default::default()
    };
    rt.wheel_event(WheelEvent::new(0.0, -50.0).at(600.0, 400.0).mods(mods));
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits, commits,
        "the zoom gesture scales the cache live"
    );
    let zoom = rt.state.store.document.viewport.zoom;
    assert!((zoom - 0.85).abs() < 1e-4, "{zoom}");
    assert!(
        (rt.state.camera.scale().get() - 0.85).abs() < 1e-4,
        "the cached tiles are shown scaled"
    );
    assert_eq!(&*rt.state.camera.zoom_label().get(), "85%");
    assert!(rt.state.camera.is_zoom_settling());

    // Rest for longer than the settle period: poll rebuilds the tiles crisply at the new zoom.
    std::thread::sleep(std::time::Duration::from_millis(170));
    rt.frame(0.02);
    assert!(!rt.state.camera.is_zoom_settling());
    assert!((rt.state.camera.tile_zoom() - zoom).abs() < 1e-4);
    assert!((rt.state.camera.scale().get() - 1.0).abs() < 1e-6);
    assert!(
        (rt.state.tiles.tile_zoom() - zoom).abs() < 1e-4,
        "the tile source re-rasterized at the new zoom"
    );
    assert!(
        rt.stats.commits > commits,
        "the settle re-runs the view to build crisp tiles"
    );
}

#[test]
fn live_pan_and_zoom_frames_leave_no_stale_view_warnings() {
    let mut s = state();
    s.tool = Tool::Hand;
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let mut rt = editor_rt(s);
    // A live-only event a quarter second after the last commit is checked by Rune: it commits
    // anyway and compares the tree, so a stale view would print and record a warning naming the
    // element that differed. The commit is the proof the check ran.
    //
    // The selection stays shown through the pans: its outline is laid out at the camera's
    // committed pan and moved by the live delta, so a checked view must rebuild it in place.
    quiet(&mut rt);
    let commits = rt.stats.commits;
    rt.wheel_event(WheelEvent::new(-12.0, -8.0).at(600.0, 400.0));
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits > commits,
        cfg!(debug_assertions),
        "only debug builds commit for Rune’s live-only self-check"
    );
    assert!(
        on_screen(&rt, "selection-outline-a"),
        "the selection stays drawn through the live pan"
    );
    quiet(&mut rt);
    rt.pointer_down(600.0, 400.0);
    run_until_settled(&mut rt);
    quiet(&mut rt);
    let commits = rt.stats.commits;
    rt.pointer_move(620.0, 410.0);
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits > commits,
        cfg!(debug_assertions),
        "only debug builds commit for Rune’s live-only self-check"
    );
    rt.pointer_up(620.0, 410.0);
    run_until_settled(&mut rt);

    // A zoom is only live with no overlay that reads the zoom, so clear the selection first.
    rt.update(|s, _| s.selected.clear());
    run_until_settled(&mut rt);
    quiet(&mut rt);
    let mods = Mods {
        ctrl: true,
        ..Default::default()
    };
    let commits = rt.stats.commits;
    rt.wheel_event(WheelEvent::new(0.0, -20.0).at(600.0, 400.0).mods(mods));
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits > commits,
        cfg!(debug_assertions),
        "only debug builds commit for Rune’s live-only self-check"
    );
    assert!(
        rt.live_only_warnings().is_empty(),
        "{:#?}",
        rt.live_only_warnings()
    );
}

#[test]
fn dragging_one_shape_keeps_a_thousand_element_background_tiles_cached() {
    let mut s = state();
    let (cols, rows) = (40usize, 25usize);
    for n in 0..999usize {
        let col = n % cols;
        let row = (n / cols) % rows;
        let x = 10.0 + col as f32 * 29.0;
        let y = 10.0 + row as f32 * 31.0;
        let mut e = Element::new("ellipse", x, y);
        e.id = format!("bg{n}");
        (e.w, e.h) = (20.0, 18.0);
        e.style.fill = "#4c6ef5".into();
        e.style.stroke = "#1c3faa".into();
        s.store.document.elements.push(e);
    }
    let mut target = Element::new("rect", 560.0, 380.0);
    target.id = "target".into();
    (target.w, target.h) = (160.0, 100.0);
    target.style.fill = "#e8590c".into();
    target.style.stroke = "#a63a06".into();
    s.store.document.elements.push(target);
    assert_eq!(s.store.document.elements.len(), 1_000);

    let mut rt = editor_rt(s);
    rt.check_live_only(false);
    run_until_settled(&mut rt);
    let background = rt.state.tiles.slice_keys();
    assert!(
        background.len() > 1,
        "a thousand elements span several tiles: {}",
        background.len()
    );

    // Pick the target up. The press commits, and the tile holding it stops drawing it.
    rt.pointer_down(600.0, 400.0);
    run_until_settled(&mut rt);
    assert!(
        rt.state.active_move_layer().is_some(),
        "the drag owns the moving element"
    );
    assert!(
        rt.state.active_move_excludes().contains("target"),
        "the moving element is drawn by the active layer, not the tiles"
    );

    // Every later move draws the active layer from the drag-start document, so the tiles'
    // keys never change and no background tile is rebuilt.
    rt.pointer_move(620.0, 415.0);
    rt.frame(1.0 / 120.0);
    let keys = rt.state.tiles.slice_keys();
    let version = rt.state.tiles.version();
    for step in 1..=8 {
        rt.pointer_move(620.0 + step as f32 * 4.0, 415.0 + step as f32 * 3.0);
        rt.frame(1.0 / 120.0);
    }
    assert_eq!(
        rt.state.tiles.slice_keys(),
        keys,
        "the background tiles keep their exact slices"
    );
    assert_eq!(
        rt.state.tiles.version(),
        version,
        "no tile is remounted mid-drag"
    );
    assert!(on_screen(&rt, "active-layer"), "the moving shape is drawn");
    let moved = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "target")
        .unwrap();
    assert!(
        (moved.x - 560.0).abs() > 1.0 || (moved.y - 380.0).abs() > 1.0,
        "the target followed the pointer (or snapped to a neighbour): {:?}",
        (moved.x, moved.y)
    );

    // The release commits the drag and the target rejoins the tiles at its new place.
    rt.pointer_up(660.0, 450.0);
    run_until_settled(&mut rt);
    assert!(rt.state.active_move_layer().is_none());
    assert_eq!(
        rt.state.tiles.version(),
        version + 1,
        "the release rebuilds only the tiles the move touched"
    );
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "target")
            .is_some_and(|e| (e.x - 560.0).abs() > 1.0 || (e.y - 380.0).abs() > 1.0)
    );
}

#[test]
fn dragging_a_bound_shape_draws_its_connector_in_the_active_layer() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 800.0, 300.0));
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    arrow.id = "arrow".into();
    (arrow.x, arrow.y) = (460.0, 350.0);
    (arrow.w, arrow.h) = (340.0, 0.0);
    arrow.points = vec![[0.0, 0.0], [340.0, 0.0]];
    arrow.bindings = Some(crate::scene::Bindings {
        start_id: Some("a".into()),
        end_id: Some("b".into()),
        ..Default::default()
    });
    arrow.style.stroke = "#000000".into();
    s.store.document.elements.push(arrow);

    let mut rt = editor_rt(s);
    rt.pointer_down(380.0, 350.0);
    run_until_settled(&mut rt);
    assert!(
        rt.state.active_move_has_dependents(),
        "a bound connector reshapes with the shape"
    );
    let excluded = rt.state.active_move_excludes();
    assert!(excluded.contains("a"), "{excluded:?}");
    assert!(
        excluded.contains("arrow"),
        "the connector is drawn by the active layer, not the tiles: {excluded:?}"
    );
    assert!(on_screen(&rt, "active-layer"));
    assert!(
        on_screen(&rt, "element-arrow"),
        "the connector is drawn from the live document"
    );
    rt.pointer_move(430.0, 410.0);
    rt.frame(1.0 / 120.0);
    assert!(
        on_screen(&rt, "element-arrow"),
        "the connector keeps following the moved shape"
    );
    rt.pointer_up(430.0, 410.0);
    run_until_settled(&mut rt);
    assert!(rt.state.active_move_layer().is_none());
}

/// A thousand elements: the drag target and a neighbour in the top-left of the drawing, then 250
/// ink strokes and small boxes spread over four thousand points, so a zoom-out has real content in
/// every tile it can reach.
fn inked_thousand() -> AppState {
    let mut s = state();
    let mut doc = Document::default();
    doc.elements.push(rect_at("target", 300.0, 300.0));
    doc.elements.push(rect_at("mate", 1000.0, 900.0));
    for n in 2..1_000usize {
        let col = n % 40;
        let row = n / 40;
        let x = 700.0 + col as f32 * 80.0;
        // Well clear of the drag target's edges, so a move never snaps to a background box.
        let y = 900.0 + (row % 20) as f32 * 80.0;
        let mut e = if n % 4 == 0 {
            let mut stroke = Element::new("freehand", x, y);
            stroke.w = 60.0;
            stroke.h = 18.0;
            stroke.points = (0..12)
                .map(|k| {
                    let t = k as f32;
                    [t * 5.0, 9.0 + (t * 0.7).sin() * 6.0]
                })
                .collect();
            stroke.brush = Some(crate::scene::Brush::Ink);
            stroke.hand = Some(crate::scene::Hand::Sketch);
            stroke.style.stroke = "#3a241a".into();
            stroke.style.stroke_width = 2.0;
            stroke
        } else {
            let mut boxed = Element::new("rect", x, y);
            boxed.w = 22.0;
            boxed.h = 16.0;
            boxed.style.fill = "#4c6ef5".into();
            boxed.style.stroke = "#1c3faa".into();
            boxed
        };
        e.id = format!("bg{n}");
        doc.elements.push(e);
    }
    assert_eq!(doc.elements.len(), 1_000);
    s.store = Store::new(doc).unwrap();
    s
}

#[test]
fn a_rigid_drag_on_a_thousand_elements_with_ink_never_commits_a_drag_frame() {
    let mut s = inked_thousand();
    s.selected = vec!["target".into()];
    let mut rt = editor_rt(s);
    // The debug self-check commits one live-only event a quarter second after the last commit
    // and compares what the view rebuilds; it must see the same tree.
    rt.check_live_only(true);
    run_until_settled(&mut rt);
    quiet(&mut rt);

    rt.pointer_down(380.0, 350.0);
    run_until_settled(&mut rt);
    assert!(
        rt.state.active_move_layer().is_some(),
        "the drag owns the moving element"
    );
    assert!(
        !rt.state.active_move_has_dependents(),
        "no connector or pin reshapes with it"
    );
    let commits = rt.stats.commits;
    let snapshots = rt.state.tiles.content_gen();
    let keys = rt.state.tiles.slice_keys();
    let ink = crate::render::ink_builds();
    for step in 1..=8 {
        rt.pointer_move(380.0 + step as f32 * 9.0, 350.0 + step as f32 * 6.0);
        rt.frame(1.0 / 120.0);
        assert_eq!(
            rt.stats.commits, commits,
            "drag step {step} re-ran the view"
        );
    }
    assert_eq!(
        rt.state.tiles.content_gen(),
        snapshots,
        "no snapshot is taken mid-drag"
    );
    assert_eq!(rt.state.tiles.slice_keys(), keys, "no tile is rebuilt");
    assert_eq!(
        crate::render::ink_builds(),
        ink,
        "no ink is redrawn mid-drag"
    );

    // A quarter second later the debug check commits the same live-only frame. The selection and
    // the active layer must rebuild exactly where their live offsets already put them.
    quiet(&mut rt);
    let commits = rt.stats.commits;
    rt.pointer_move(452.0, 398.0);
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits > commits,
        cfg!(debug_assertions),
        "only debug builds commit for Rune’s live-only self-check"
    );
    assert!(
        rt.live_only_warnings().is_empty(),
        "{:#?}",
        rt.live_only_warnings()
    );
    assert!(
        on_screen(&rt, "selection-outline-target"),
        "the selection is still drawn through the drag"
    );
    assert!(on_screen(&rt, "active-layer"), "the moving shape is drawn");

    // The frames after the check are live again until release.
    let commits = rt.stats.commits;
    for step in 1..=4 {
        rt.pointer_move(452.0 - step as f32 * 5.0, 398.0 - step as f32 * 4.0);
        rt.frame(1.0 / 120.0);
        assert_eq!(rt.stats.commits, commits, "post-check step {step}");
    }
    rt.pointer_up(432.0, 382.0);
    run_until_settled(&mut rt);
    assert!(rt.state.active_move_layer().is_none());
}

#[test]
fn a_bound_drag_commits_but_reuses_its_background_tiles_and_ink() {
    let mut s = inked_thousand();
    // An arrow bound to the moving target and a far neighbour: its route changes every frame, so
    // the drag cannot ride one rigid offset and must commit.
    let mut arrow = Element::new("arrow", 460.0, 350.0);
    arrow.id = "bound-arrow".into();
    (arrow.w, arrow.h) = (540.0, 550.0);
    arrow.points = vec![[0.0, 0.0], [540.0, 550.0]];
    arrow.bindings = Some(crate::scene::Bindings {
        start_id: Some("target".into()),
        end_id: Some("mate".into()),
        ..Default::default()
    });
    arrow.style.stroke = "#000000".into();
    s.store.document.elements.push(arrow);
    s.selected = vec!["target".into()];

    let mut rt = editor_rt(s);
    run_until_settled(&mut rt);
    rt.pointer_down(380.0, 350.0);
    run_until_settled(&mut rt);
    assert!(
        rt.state.active_move_has_dependents(),
        "the bound connector reshapes with the shape"
    );
    let snapshots = rt.state.tiles.content_gen();
    let keys = rt.state.tiles.slice_keys();
    let ink = crate::render::ink_builds();
    let commits = rt.stats.commits;
    for step in 1..=6 {
        rt.pointer_move(380.0 + step as f32 * 8.0, 350.0 + step as f32 * 5.0);
        rt.frame(1.0 / 120.0);
        assert!(
            rt.stats.commits > commits + step as u64 - 1,
            "a bound drag commits every move"
        );
        assert_eq!(
            rt.state.tiles.content_gen(),
            snapshots,
            "step {step}: the background tiles early-out"
        );
        assert_eq!(
            rt.state.tiles.slice_keys(),
            keys,
            "step {step}: no background tile is rebuilt"
        );
        assert_eq!(
            crate::render::ink_builds(),
            ink,
            "step {step}: the ink shapes are reused"
        );
    }
    assert!(
        on_screen(&rt, "element-bound-arrow"),
        "the connector follows from the active layer"
    );
    rt.pointer_up(428.0, 380.0);
    run_until_settled(&mut rt);
    assert!(rt.state.active_move_layer().is_none());
}

#[test]
fn zooming_out_to_a_quarter_keeps_the_live_tiles_bounded() {
    let mut s = inked_thousand();
    s.selected.clear();
    let mut rt = editor_rt(s);
    run_until_settled(&mut rt);
    let mods = Mods {
        ctrl: true,
        ..Default::default()
    };
    let mut widest = 0usize;
    let mut widest_keys = 0usize;
    for _ in 0..40 {
        rt.wheel_event(WheelEvent::new(0.0, -60.0).at(600.0, 400.0).mods(mods));
        rt.frame(1.0 / 120.0);
        if let Some([x0, y0, x1, y1]) = rt.state.tiles.visible_range() {
            widest = widest.max(((x1 - x0 + 1) as usize) * ((y1 - y0 + 1) as usize));
        }
        widest_keys = widest_keys.max(rt.state.tiles.slice_keys().len());
        assert!(
            rt.state.tiles.slice_keys().len() <= 52,
            "mounted {} slices while zooming out",
            rt.state.tiles.slice_keys().len()
        );
        if rt.state.store.document.viewport.zoom <= 0.25 {
            break;
        }
    }
    let zoom = rt.state.store.document.viewport.zoom;
    assert!(zoom <= 0.25, "the zoom reached {zoom}");
    assert!(widest <= 48, "the live visible range covers {widest} tiles");
    assert!(
        widest_keys <= 52,
        "the widest live mount was {widest_keys} slices"
    );
    // The settle lands on crisp tiles at the new zoom, with a margin again.
    std::thread::sleep(std::time::Duration::from_millis(170));
    rt.frame(0.02);
    assert!(!rt.state.camera.is_zoom_settling());
    assert!((rt.state.tiles.tile_zoom() - zoom).abs() < 1e-4);
}

thread_local! {
    static TEST_VIEW_RUNS: Cell<usize> = const { Cell::new(0) };
}

fn counted_view(s: &AppState, cx: &mut rune::Cx<AppState>) -> rune::El {
    TEST_VIEW_RUNS.with(|n| n.set(n.get() + 1));
    view::view(s, cx)
}

fn view_runs() -> usize {
    TEST_VIEW_RUNS.with(Cell::get)
}

fn editor_rt_counted(mut s: AppState) -> Runtime<AppState> {
    s.snapshot_only = false;
    let mut rt = Runtime::new(
        s,
        counted_view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.poll = Some(crate::app::poll);
    rt.frame(0.0);
    run_until_settled(&mut rt);
    rt
}

#[test]
fn panning_across_tile_boundaries_on_a_thousand_elements_stays_live_with_no_warnings() {
    let mut s = inked_thousand();
    s.tool = Tool::Hand;
    s.selected.clear();
    let mut rt = editor_rt_counted(s);
    rt.check_live_only(false);
    run_until_settled(&mut rt);

    let initial_range = rt.state.tiles.visible_range().expect("tiles mounted");
    let initial_version = rt.state.tiles.version();
    let views0 = view_runs();

    // Wheel-pan far enough to cross multiple 380pt tile boundaries.
    for _ in 0..8 {
        rt.wheel_event(WheelEvent::new(-120.0, -90.0).at(600.0, 400.0));
        rt.frame(1.0 / 120.0);
        assert_eq!(
            view_runs(),
            views0,
            "crossing tile boundaries via wheel pan must remount via CommitKind::Remount without running view()"
        );
    }
    assert_ne!(
        rt.state.tiles.visible_range(),
        Some(initial_range),
        "wheel pan crossed a tile boundary"
    );
    assert!(
        rt.state.tiles.version() > initial_version,
        "entering tiles bumped the virtual tile version"
    );

    // Hand-drag across another tile boundary with zero view() runs too.
    rt.pointer_down(700.0, 500.0);
    run_until_settled(&mut rt);
    let drag_views = view_runs();
    let drag_range = rt.state.tiles.visible_range();
    for step in 1..=6 {
        rt.pointer_move(700.0 - step as f32 * 95.0, 500.0 - step as f32 * 70.0);
        rt.frame(1.0 / 120.0);
        assert_eq!(
            view_runs(),
            drag_views,
            "drag pan step {step} crossed tile boundaries without running view()"
        );
    }
    assert_ne!(
        rt.state.tiles.visible_range(),
        drag_range,
        "hand drag crossed a tile boundary"
    );
    rt.pointer_up(130.0, 80.0);
    run_until_settled(&mut rt);

    // Debug self-check on a live boundary-crossing pan must report zero stale-view warnings.
    rt.check_live_only(true);
    quiet(&mut rt);
    let check_commits = rt.stats.commits;
    rt.wheel_event(WheelEvent::new(-420.0, -320.0).at(600.0, 400.0));
    rt.frame(1.0 / 120.0);
    assert!(
        rt.stats.commits > check_commits,
        "the debug self-check committed"
    );
    assert!(
        rt.live_only_warnings().is_empty(),
        "{:#?}",
        rt.live_only_warnings()
    );
}

#[test]
fn zoomed_in_pan_uses_overview_draft_tiles_and_settles_on_release_and_wheel_stop() {
    let mut s = inked_thousand();
    s.tool = Tool::Hand;
    s.selected.clear();
    let mut rt = editor_rt_counted(s);
    rt.update(|s, _| s.zoom_to(2.0));
    run_until_settled(&mut rt);
    assert!((rt.state.camera.tile_zoom() - 2.0).abs() < 1e-4);

    // Part 1: Hand tool pan drag enters pan draft mode on crossing a crisp tile boundary,
    // mounts coarse overview tiles without touching crisp tiles, never runs view(), and settles on up.
    rt.check_live_only(false);
    rt.pointer_down(900.0, 600.0);
    run_until_settled(&mut rt);

    let drag_views = view_runs();
    let crisp_gen = rt.state.tiles.content_gen();
    let crisp_version = rt.state.tiles.version();
    let crisp_keys = rt.state.tiles.slice_keys();

    for step in 1..=6 {
        rt.pointer_move(900.0 - step as f32 * 110.0, 600.0 - step as f32 * 80.0);
        rt.frame(1.0 / 120.0);
        assert_eq!(
            view_runs(),
            drag_views,
            "zoomed-in draft pan step {step} must never re-run view()"
        );
    }
    assert!(
        rt.state.camera.is_pan_draft(),
        "crossing a crisp tile boundary at 2x zoom enters pan draft mode"
    );
    assert_eq!(rt.state.camera.overview_opacity().get(), 1.0);
    assert_eq!(rt.state.camera.crisp_opacity().get(), 0.0);
    assert!(
        !rt.state.overview_tiles.slice_keys().is_empty(),
        "overview tiles are mounted during pan draft"
    );
    assert_eq!(
        rt.state.tiles.content_gen(),
        crisp_gen,
        "crisp tiles snapshot is frozen during draft pan"
    );
    assert_eq!(
        rt.state.tiles.version(),
        crisp_version,
        "crisp tiles version is untouched during draft pan"
    );
    assert_eq!(
        rt.state.tiles.slice_keys(),
        crisp_keys,
        "crisp tile keys are untouched during draft pan"
    );

    // Enable Rune's live-only debug check while in pan draft mode and pan another step.
    rt.check_live_only(true);
    quiet(&mut rt);
    rt.pointer_move(200.0, 100.0);
    rt.frame(1.0 / 120.0);
    assert!(
        rt.live_only_warnings().is_empty(),
        "pan draft mode leaves no stale-view warnings: {:#?}",
        rt.live_only_warnings()
    );
    rt.check_live_only(false);

    // Releasing the Hand drag immediately ends pan draft and settles crisp tiles.
    rt.pointer_up(200.0, 100.0);
    run_until_settled(&mut rt);
    assert!(
        !rt.state.camera.is_pan_draft(),
        "releasing Hand pan exits draft mode"
    );
    assert_eq!(rt.state.camera.crisp_opacity().get(), 1.0);
    assert_eq!(rt.state.camera.overview_opacity().get(), 0.0);
    assert!(
        rt.state.overview_tiles.slice_keys().is_empty(),
        "overview tiles clear when crisp tiles take back over"
    );

    // Part 2: Wheel pan at 2x enters pan draft mode live (zero view() runs) and settles after PAN_SETTLE.
    let wheel_views = view_runs();
    let wheel_crisp_version = rt.state.tiles.version();
    // Hold the draft open while the wheel events arrive: on a loaded machine more than
    // PAN_SETTLE of wall time can pass between two of them, which would settle the pan early.
    rt.state
        .camera
        .set_pan_settle(std::time::Duration::from_secs(600));
    for _ in 0..5 {
        rt.wheel_event(WheelEvent::new(-140.0, -100.0).at(600.0, 400.0));
        rt.frame(1.0 / 120.0);
        assert_eq!(
            view_runs(),
            wheel_views,
            "wheel draft pan stays live with zero view() runs"
        );
    }
    assert!(
        rt.state.camera.is_pan_draft(),
        "wheel pan at 2x enters pan draft mode"
    );
    assert!(!rt.state.overview_tiles.slice_keys().is_empty());
    assert_eq!(
        rt.state.tiles.version(),
        wheel_crisp_version,
        "crisp tiles stay frozen during wheel draft pan"
    );

    // Wait past PAN_SETTLE: poll exits pan draft, clears overview tiles, and commits crisp tiles.
    rt.state.camera.set_pan_settle(crate::camera::PAN_SETTLE);
    std::thread::sleep(crate::camera::PAN_SETTLE + std::time::Duration::from_millis(30));
    rt.frame(0.02);
    run_until_settled(&mut rt);
    assert!(
        !rt.state.camera.is_pan_draft(),
        "wheel pan settles back to crisp tiles after PAN_SETTLE"
    );
    assert_eq!(rt.state.camera.crisp_opacity().get(), 1.0);
    assert_eq!(rt.state.camera.overview_opacity().get(), 0.0);
    assert!(rt.state.overview_tiles.slice_keys().is_empty());
    assert!(
        view_runs() > wheel_views,
        "pan settle re-runs view() to bring crisp tiles up to date"
    );
}

#[test]
fn rigid_drag_with_live_snap_guides_stays_live_only_with_no_stale_view_warnings() {
    let mut s = crowded(1000);
    s.selected = vec!["target".into()];
    let mut rt = editor_rt(s);
    rt.check_live_only(true);
    run_until_settled(&mut rt);
    quiet(&mut rt);

    rt.pointer_down(380.0, 350.0);
    run_until_settled(&mut rt);

    let commits = rt.stats.commits;
    // Right edge of target starts at 460; +43 lands at 503, snapping to mate-a's left edge at 500.
    rt.pointer_move(423.0, 350.0);
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits, commits,
        "firing a vertical snap guide must stay live-only"
    );
    assert_eq!(rt.state.camera.snap_v_opacity().get(), 1.0);
    assert_eq!(rt.state.camera.snap_h_opacity().get(), 0.0);
    assert!(
        (rt.state.camera.snap_v_offset().get()[0] - 500.0).abs() < 1e-3,
        "vertical guide aligns on x=500: {:?}",
        rt.state.camera.snap_v_offset().get()
    );

    // Also move down by +202 so top edge (300 + 202 = 502) snaps to mate-a's top edge at 500.
    rt.pointer_move(423.0, 552.0);
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits, commits,
        "firing both snap guides must stay live-only"
    );
    assert_eq!(rt.state.camera.snap_v_opacity().get(), 1.0);
    assert_eq!(rt.state.camera.snap_h_opacity().get(), 1.0);
    assert!(
        (rt.state.camera.snap_h_offset().get()[1] - 500.0).abs() < 1e-3,
        "horizontal guide aligns on y=500: {:?}",
        rt.state.camera.snap_h_offset().get()
    );

    // Move clear of neighbours: both guides hide live with zero commits.
    rt.pointer_move(395.0, 365.0);
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits, commits,
        "clearing snap guides must stay live-only"
    );
    assert_eq!(rt.state.camera.snap_v_opacity().get(), 0.0);
    assert_eq!(rt.state.camera.snap_h_opacity().get(), 0.0);

    // Let Rune's debug live-only self-check fire while both snap guides are visible.
    quiet(&mut rt);
    let check_commits = rt.stats.commits;
    rt.pointer_move(423.0, 552.0);
    rt.frame(1.0 / 120.0);
    assert_eq!(
        rt.stats.commits > check_commits,
        cfg!(debug_assertions),
        "only debug builds commit for Rune’s live-only self-check"
    );
    assert!(
        rt.live_only_warnings().is_empty(),
        "{:#?}",
        rt.live_only_warnings()
    );
    assert!(on_screen(&rt, "snap-guide-v") && on_screen(&rt, "snap-guide-h"));

    rt.pointer_up(423.0, 552.0);
    run_until_settled(&mut rt);
    assert_eq!(rt.state.camera.snap_v_opacity().get(), 0.0);
    assert_eq!(rt.state.camera.snap_h_opacity().get(), 0.0);
}

#[test]
fn bound_drag_reuses_before_for_rigid_and_selection_layers_without_rebuilding_doc_cache() {
    let mut s = inked_thousand();
    let mut arrow = Element::new("arrow", 460.0, 350.0);
    arrow.id = "bound-arrow".into();
    (arrow.w, arrow.h) = (540.0, 550.0);
    arrow.points = vec![[0.0, 0.0], [540.0, 550.0]];
    arrow.bindings = Some(crate::scene::Bindings {
        start_id: Some("target".into()),
        end_id: Some("mate".into()),
        ..Default::default()
    });
    arrow.style.stroke = "#000000".into();
    s.store.document.elements.push(arrow);
    s.selected = vec!["target".into()];

    let mut rt = editor_rt(s);
    run_until_settled(&mut rt);
    rt.pointer_down(380.0, 350.0);
    run_until_settled(&mut rt);

    let (before_key, moving_len, dep_len, before_cache) = {
        let mv = rt
            .state
            .active_move_indices()
            .expect("Move gesture is active");
        assert!(!mv.alt_duplicate);
        assert!(!mv.selected_has_connector);
        assert_ne!(
            mv.before_key & (1u64 << 63),
            0,
            "snapshot key sets high bit"
        );
        let cache = crate::spatial::DocCache::cached_for_key(mv.before, Some(mv.before_key));
        (
            mv.before_key,
            mv.moving_indices.len(),
            mv.dependent_indices.len(),
            cache,
        )
    };
    assert_eq!(moving_len, 1);
    assert_eq!(dep_len, 1);

    let snapshots = rt.state.tiles.content_gen();
    let ink = crate::render::ink_builds();

    for step in 1..=5 {
        let dx = step as f32 * 10.0;
        let dy = step as f32 * 10.0;
        rt.pointer_move(380.0 + dx, 350.0 + dy);
        rt.frame(1.0 / 120.0);
        // Rigid moving element and selection layer still ride live offsets from `before`.
        let drag_off = rt.state.camera.drag_offset().get();
        let drag_scr = rt.state.camera.drag_screen_offset().get();
        assert!(
            (drag_off[0] - dx).abs() < 1e-3 && (drag_off[1] - dy).abs() < 1e-3,
            "step {step}: rigid layer keeps live drag_offset {drag_off:?}"
        );
        assert!(
            (drag_scr[0] - dx).abs() < 1e-3 && (drag_scr[1] - dy).abs() < 1e-3,
            "step {step}: selection layer keeps live drag_screen_offset {drag_scr:?}"
        );
        assert!(
            on_screen(&rt, "active-rigid-layer"),
            "step {step}: rigid layer is mounted"
        );
        assert!(
            on_screen(&rt, "active-rigid-cache"),
            "step {step}: rigid moving shape uses cached texture"
        );
        assert!(
            on_screen(&rt, "active-dependents-layer"),
            "step {step}: dependent connector layer is mounted"
        );
        assert!(
            on_screen(&rt, "element-bound-arrow"),
            "step {step}: bound connector renders from live document"
        );
        assert!(
            on_screen(&rt, "selection-outline-target"),
            "step {step}: selection outline stays mounted from before"
        );
        assert_eq!(
            rt.state.tiles.content_gen(),
            snapshots,
            "step {step}: background tiles never rebuild"
        );
        assert_eq!(
            crate::render::ink_builds(),
            ink,
            "step {step}: ink strokes never rebuild"
        );
        // The `before` DocCache entry is still the exact same Rc via its snapshot key.
        let mv = rt.state.active_move_indices().unwrap();
        assert_eq!(mv.before_key, before_key);
        let hit = crate::spatial::DocCache::cached_for_key(mv.before, Some(mv.before_key));
        assert!(std::rc::Rc::ptr_eq(&before_cache, &hit));
    }

    rt.pointer_up(430.0, 380.0);
    run_until_settled(&mut rt);
    assert!(rt.state.active_move_indices().is_none());
}

#[test]
fn insert_menu_leader_and_direct_hotkeys_trigger_every_insert_action() {
    let mut s = state();
    let mut tx = rune::Tx::default();
    let press = |s: &mut AppState, tx: &mut rune::Tx, k: Key, mods: Mods| {
        assert!(on_key(s, &KeyEvent { key: k, mods }, tx));
    };
    let text = |ch: &str| Key::Text(ch.into());

    // `/` opens and closes the Insert menu; `Esc` closes it too.
    press(&mut s, &mut tx, text("/"), Mods::default());
    assert_eq!(s.popover, Some(Popover::DiagramMenu));
    press(&mut s, &mut tx, Key::Escape, Mods::default());
    assert_eq!(s.popover, None);

    // Inside `/` Insert menu: H, V, D, E, T, L, C, M all work.
    for (ch, expected_kind) in [
        (
            "h",
            Some(InsertKind::Lanes(crate::scene::LaneOrientation::Horizontal)),
        ),
        (
            "v",
            Some(InsertKind::Lanes(crate::scene::LaneOrientation::Vertical)),
        ),
        ("e", Some(InsertKind::Erd)),
        ("t", Some(InsertKind::Table)),
        ("l", Some(InsertKind::Timeline)),
    ] {
        press(&mut s, &mut tx, text("/"), Mods::default());
        press(&mut s, &mut tx, text(ch), Mods::default());
        assert_eq!(s.modal, Modal::InsertOptions);
        assert_eq!(
            s.insert_options.as_ref().unwrap().kind,
            expected_kind.unwrap()
        );
        s.cancel_insert_options();
    }

    let before = s.store.document.elements.len();
    for (ch, expected_modal) in [("d", Modal::None), ("c", Modal::Chart), ("m", Modal::Text)] {
        press(&mut s, &mut tx, text("/"), Mods::default());
        press(&mut s, &mut tx, text(ch), Mods::default());
        assert_eq!(s.popover, None);
        assert_eq!(s.modal, expected_modal);
        if s.modal != Modal::None {
            press(&mut s, &mut tx, Key::Escape, Mods::default());
            assert_eq!(s.modal, Modal::None);
        }
    }
    assert_eq!(s.store.document.elements.len(), before + 3);

    // Direct shortcuts: Alt+H, Alt+V, Alt+T, Alt+C, Shift+D, Shift+E, Shift+T, Shift+M.
    let alt = Mods {
        alt: true,
        ..Default::default()
    };
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    for (ch, mods, expected_kind) in [
        (
            "h",
            alt,
            InsertKind::Lanes(crate::scene::LaneOrientation::Horizontal),
        ),
        (
            "v",
            alt,
            InsertKind::Lanes(crate::scene::LaneOrientation::Vertical),
        ),
        ("t", alt, InsertKind::Timeline),
        ("E", shift, InsertKind::Erd),
        ("T", shift, InsertKind::Table),
    ] {
        press(&mut s, &mut tx, text(ch), mods);
        assert_eq!(s.modal, Modal::InsertOptions);
        assert_eq!(s.insert_options.as_ref().unwrap().kind, expected_kind);
        s.cancel_insert_options();
    }

    let before = s.store.document.elements.len();
    press(&mut s, &mut tx, text("D"), shift);
    assert_eq!(s.modal, Modal::None);
    press(&mut s, &mut tx, text("M"), shift);
    assert_eq!(s.modal, Modal::Text);
    press(&mut s, &mut tx, Key::Escape, Mods::default());
    press(&mut s, &mut tx, text("c"), alt);
    assert_eq!(s.modal, Modal::Chart);
    press(&mut s, &mut tx, Key::Escape, Mods::default());
    assert_eq!(s.store.document.elements.len(), before + 3);
}

#[test]
fn tool_brush_arrange_and_chrome_hotkeys_work_without_conflicts() {
    let mut s = state();
    let mut tx = rune::Tx::default();
    let press = |s: &mut AppState, tx: &mut rune::Tx, k: Key, mods: Mods| {
        assert!(on_key(s, &KeyEvent { key: k, mods }, tx));
    };
    let text = |ch: &str| Key::Text(ch.into());
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    let alt = Mods {
        alt: true,
        ..Default::default()
    };
    let alt_shift = Mods {
        alt: true,
        shift: true,
        ..Default::default()
    };
    let ctrl = Mods {
        cmd: true,
        ..Default::default()
    };
    let ctrl_shift = Mods {
        cmd: true,
        shift: true,
        ..Default::default()
    };
    let ctrl_alt = Mods {
        cmd: true,
        alt: true,
        ..Default::default()
    };

    // Tools & brushes: B (Stamps), X (Scene), 1/2/3 (brushes), [/] (stroke width).
    press(&mut s, &mut tx, text("b"), Mods::default());
    assert_eq!(s.popover, Some(Popover::Stamps));
    press(&mut s, &mut tx, text("b"), Mods::default());
    assert_eq!(s.popover, None);

    press(&mut s, &mut tx, text("x"), Mods::default());
    assert_eq!(s.tool, Tool::Scene);
    assert!(s.scenes_layer);

    press(&mut s, &mut tx, text("1"), Mods::default());
    assert_eq!(s.defaults.brush, crate::scene::Brush::Pencil);
    press(&mut s, &mut tx, text("3"), Mods::default());
    assert_eq!(s.defaults.brush, crate::scene::Brush::Marker);
    press(&mut s, &mut tx, text("2"), Mods::default());
    assert_eq!(s.defaults.brush, crate::scene::Brush::Ink);

    let w0 = s.defaults.width_for(s.tool);
    press(&mut s, &mut tx, text("]"), Mods::default());
    assert!(s.defaults.width_for(s.tool) > w0);
    press(&mut s, &mut tx, text("["), Mods::default());
    assert!((s.defaults.width_for(s.tool) - w0).abs() < 1e-4);

    // Zoom: Ctrl+= / Ctrl+-
    let z0 = s.store.document.viewport.zoom;
    press(&mut s, &mut tx, Key::Command('='), ctrl);
    assert!(s.store.document.viewport.zoom > z0);
    press(&mut s, &mut tx, Key::Command('-'), ctrl);
    assert!((s.store.document.viewport.zoom - z0).abs() < 1e-4);

    // Arrange, lock, hide, flip, align, distribute, match size on two boxes.
    let mut a = Element::new("rect", 100.0, 100.0);
    a.w = 80.0;
    a.h = 40.0;
    let mut b = Element::new("rect", 300.0, 200.0);
    b.w = 120.0;
    b.h = 60.0;
    let (id_a, id_b) = (a.id.clone(), b.id.clone());
    s.store.document.elements = vec![a, b];
    s.selected = vec![id_a.clone(), id_b.clone()];

    // Match width & height (Ctrl+Alt+W / Ctrl+Alt+H)
    press(&mut s, &mut tx, Key::Command('w'), ctrl_alt);
    assert!((s.store.document.elements[1].w - 80.0).abs() < 1e-4);
    press(&mut s, &mut tx, Key::Command('h'), ctrl_alt);
    assert!((s.store.document.elements[1].h - 40.0).abs() < 1e-4);

    // Align left (Alt+Left) & center (Alt+Shift+H)
    press(&mut s, &mut tx, Key::Left, alt);
    assert!((s.store.document.elements[0].x - s.store.document.elements[1].x).abs() < 1e-4);
    press(&mut s, &mut tx, text("H"), alt_shift);
    assert!((s.store.document.elements[0].x - s.store.document.elements[1].x).abs() < 1e-4);

    // Flip H / V (Shift+H / Shift+V)
    press(&mut s, &mut tx, text("H"), shift);
    press(&mut s, &mut tx, text("V"), shift);

    // Hide / Show toggle (Ctrl+Shift+H)
    press(&mut s, &mut tx, Key::Command('h'), ctrl_shift);
    assert!(s.store.document.elements.iter().all(|e| e.hidden));
    press(&mut s, &mut tx, Key::Command('h'), ctrl_shift);
    assert!(s.store.document.elements.iter().all(|e| !e.hidden));

    // Lock / Unlock toggle (Ctrl+Shift+L)
    press(&mut s, &mut tx, Key::Command('l'), ctrl_shift);
    assert!(s.store.document.elements.iter().all(|e| e.locked));
    s.selected = vec![id_a, id_b];
    press(&mut s, &mut tx, Key::Command('l'), ctrl_shift);
    assert!(s.store.document.elements.iter().all(|e| !e.locked));

    // Chrome & File menu actions: Shift+L (layers), Shift+X (scenes), Alt+F (file menu),
    // Ctrl+, (settings), Ctrl+Shift+E (export), Ctrl+H (history), F1 (tutorials). File > Single
    // file has no shortcut, so Ctrl+Shift+I is not taken.
    let layers0 = s.layers_panel;
    press(&mut s, &mut tx, text("L"), shift);
    assert_eq!(s.layers_panel, !layers0);

    assert_eq!(s.minimap_visible, None);
    press(&mut s, &mut tx, text("m"), alt);
    assert_eq!(s.minimap_visible, Some(true));
    press(&mut s, &mut tx, text("m"), alt);
    assert_eq!(s.minimap_visible, Some(false));

    let scenes0 = s.scenes_layer;
    press(&mut s, &mut tx, text("X"), shift);
    assert_eq!(s.scenes_layer, !scenes0);

    press(&mut s, &mut tx, text("f"), alt);
    assert_eq!(s.popover, Some(Popover::FileMenu));
    press(&mut s, &mut tx, text("f"), alt);
    assert_eq!(s.popover, None);

    let embed0 = s.store.document.embed_assets;
    assert!(!on_key(
        &mut s,
        &KeyEvent {
            key: Key::Command('i'),
            mods: ctrl_shift
        },
        &mut tx
    ));
    assert_eq!(s.store.document.embed_assets, embed0);

    press(&mut s, &mut tx, Key::Command(','), ctrl);
    assert_eq!(s.modal, Modal::Settings);
    s.close_settings();

    press(&mut s, &mut tx, Key::Command('e'), ctrl_shift);
    assert_eq!(s.modal, Modal::Export);
    s.close_export();

    press(&mut s, &mut tx, Key::Command('h'), ctrl);
    assert!(s.versions.open);

    press(&mut s, &mut tx, Key::Function(1), Mods::default());
    assert_eq!(s.modal, Modal::Tutorials);
    s.close_tutorial_library();
}

// ---- Slides: the replay bar, slide times and the Scenes panel ----

/// Three scenes side by side, each framing one box, for the Slides tests.
pub(crate) fn slide_deck() -> crate::scene::Document {
    use crate::scene::{Document, Element, SceneSettings, Transition};
    let scene = |id: &str, order: u32, x: f32| {
        let mut e = Element::new("scene", x, 0.0);
        e.id = id.into();
        e.w = 400.0;
        e.h = 250.0;
        e.scene = Some(SceneSettings {
            order,
            hold: None,
            speed: None,
            transition: Transition::Glide,
            show_for: None,
            notes: None,
            narration: None,
        });
        e
    };
    let shape = |id: &str, x: f32| {
        let mut e = Element::new("rect", x, 50.0);
        e.id = id.into();
        e.w = 100.0;
        e.h = 80.0;
        e
    };
    Document {
        elements: vec![
            scene("s1", 1, 0.0),
            shape("a", 50.0),
            scene("s2", 2, 1000.0),
            shape("b", 1050.0),
            scene("s3", 3, 2000.0),
            shape("c", 2050.0),
        ],
        ..Default::default()
    }
}

/// The app with the slide deck open in the replay, at a 640 by 400 canvas.
fn open_slide_deck() -> AppState {
    let mut s = state();
    s.store = crate::scene::Store::new(slide_deck()).unwrap();
    s.canvas_size = [640.0, 400.0];
    s.open_replay();
    s
}

fn scene_show_for(s: &AppState, id: &str) -> Option<f32> {
    s.store
        .document
        .elements
        .iter()
        .find(|e| e.id == id)
        .and_then(|e| e.scene.as_ref())
        .and_then(|scene| scene.show_for)
}

#[test]
fn switching_the_replay_to_slides_keeps_the_scene_and_never_shows_partial_ink() {
    use crate::scene_plan::Style;
    let mut s = open_slide_deck();
    let starts = s.replay_bar.as_ref().unwrap().scene_starts();
    s.seek_replay(starts[1].1 + 0.5);
    s.set_replay_style(Style::Slides);
    let bar = s.replay_bar.as_mut().unwrap();
    assert_eq!(bar.style, Style::Slides);
    assert!(bar.scene_plan.is_some());
    // The replay is still in the second scene, from its start.
    let slides_starts = bar.scene_starts();
    assert_eq!(bar.position, slides_starts[1].1);
    // Every moment is the finished drawing: the same elements as at the end.
    let end = bar.duration;
    bar.seek(end);
    let finished = bar.frame.elements.clone();
    assert!(finished.iter().any(|e| e.id == "a") && finished.iter().any(|e| e.id == "c"));
    for step in 0..=60 {
        let t = end * step as f32 / 60.0;
        bar.seek(t);
        assert_eq!(bar.frame.elements, finished, "a partial drawing at {t} s");
    }
    // Back to Draw keeps the scene too.
    bar.seek(slides_starts[2].1);
    s.set_replay_style(Style::Draw);
    let bar = s.replay_bar.as_ref().unwrap();
    assert_eq!(bar.style, Style::Draw);
    assert_eq!(bar.position, bar.scene_starts()[2].1);
}

#[test]
fn the_slide_time_replaces_every_slide_and_stays_between_half_a_second_and_two_minutes() {
    use crate::scene_plan::Style;
    let mut s = open_slide_deck();
    s.set_replay_style(Style::Slides);
    let own = s.replay_bar.as_ref().unwrap().duration;
    assert_eq!(s.replay_bar.as_ref().unwrap().scene_hold, None);

    s.set_replay_hold(Some(2.0));
    let bar = s.replay_bar.as_ref().unwrap();
    assert_eq!(bar.scene_hold, Some(2.0));
    assert!(bar.duration < own, "a 2 s slide is shorter than a 5 s one");

    s.set_replay_hold(Some(0.1));
    assert_eq!(s.replay_bar.as_ref().unwrap().scene_hold, Some(0.5));
    s.set_replay_hold(Some(500.0));
    assert_eq!(s.replay_bar.as_ref().unwrap().scene_hold, Some(120.0));

    s.set_replay_hold(None);
    let bar = s.replay_bar.as_ref().unwrap();
    assert_eq!(bar.scene_hold, None);
    assert!(
        (bar.duration - own).abs() < 1e-3,
        "back to each slide's own time"
    );

    s.step_replay_hold(1);
    assert_eq!(s.replay_bar.as_ref().unwrap().scene_hold, Some(6.0));
    s.step_replay_hold(-1);
    s.step_replay_hold(-1);
    assert_eq!(s.replay_bar.as_ref().unwrap().scene_hold, Some(4.0));

    // Draw keeps its own range: a hold of 0 is a valid pause after drawing.
    s.set_replay_style(Style::Draw);
    s.set_replay_hold(Some(0.0));
    assert_eq!(s.replay_bar.as_ref().unwrap().scene_hold, Some(0.0));
}

#[test]
fn a_slide_time_override_is_the_plan_built_with_that_time() {
    use crate::scene_plan::{Rest, ScenePlan, Style};
    let mut s = open_slide_deck();
    s.set_replay_style(Style::Slides);
    s.set_replay_hold(Some(2.0));
    let bar = s.replay_bar.as_ref().unwrap();
    let expected = ScenePlan::new(
        &bar.document,
        crate::replay::ReplayPace::Speed(1.0),
        Some(2.0),
        None,
        false,
        1.6,
        640.0,
        Rest::Overview,
        Style::Slides,
        &Default::default(),
    )
    .expect("a slide plan");
    assert!((bar.duration - expected.duration()).abs() < 1e-3);
}

#[test]
fn a_scene_show_for_is_kept_in_range_and_each_edit_is_one_undo_step() {
    let mut s = state();
    s.store = crate::scene::Store::new(slide_deck()).unwrap();
    assert_eq!(scene_show_for(&s, "s1"), None);

    s.step_scene_show_for("s1", 1);
    assert_eq!(
        scene_show_for(&s, "s1"),
        Some(5.5),
        "half a second below 10 s"
    );
    s.undo(false);
    assert_eq!(scene_show_for(&s, "s1"), None, "one step undoes one edit");

    s.step_scene_show_for("s1", 1000);
    assert_eq!(scene_show_for(&s, "s1"), Some(120.0));
    s.step_scene_show_for("s1", -1000);
    assert_eq!(scene_show_for(&s, "s1"), Some(0.5));
    // A step past an end changes nothing and adds no undo step.
    let steps = s.store.history().count();
    s.step_scene_show_for("s1", -1);
    assert_eq!(s.store.history().count(), steps);

    s.reset_scene_show_for("s1");
    assert_eq!(
        scene_show_for(&s, "s1"),
        None,
        "empty clears the scene's own time"
    );
    assert_eq!(scene_show_for(&s, "s2"), None, "other scenes are untouched");
}

#[test]
fn the_drawing_slide_time_is_written_to_meta_and_scenes_without_their_own_follow_it() {
    let mut s = state();
    s.store = crate::scene::Store::new(slide_deck()).unwrap();
    s.step_slide_show_for(1);
    assert_eq!(
        s.store
            .document
            .meta
            .slides
            .as_ref()
            .and_then(|slides| slides.show_for),
        Some(5.5),
        "the drawing default is in meta.slides"
    );
    assert_eq!(crate::scenes::slide_default(&s.store.document), Some(5.5));
    s.reset_slide_show_for();
    assert_eq!(crate::scenes::slide_default(&s.store.document), None);
    s.undo(false);
    assert_eq!(crate::scenes::slide_default(&s.store.document), Some(5.5));
}

#[test]
fn table_context_menu_hides_flip_and_impossible_layer_order_actions() {
    let mut s = state();
    let mut table = Element::new("table", 100.0, 100.0);
    table.id = "t1".into();
    table.table = Some(crate::scene::TableData {
        rows: vec![
            vec!["Column 1".into(), "Value".into()],
            vec!["A".into(), "10".into()],
        ],
        header: true,
        row_ids: Vec::new(),
    });
    s.store.document.elements.push(table);

    let mut rt = rt_for(s);
    rt.update(|s, _| s.open_context_menu([150.0, 150.0], [150.0, 150.0]));
    rt.frame(0.02);

    assert!(on_screen(&rt, "context-Edit text"));
    assert!(on_screen(&rt, "context-Chart this"));
    assert!(on_screen(&rt, "context-Save as stamp"));
    assert!(!on_screen(&rt, "context-Flip horizontal"));
    assert!(!on_screen(&rt, "context-Flip vertical"));
    assert!(!on_screen(&rt, "context-Bring to front"));
    assert!(!on_screen(&rt, "context-Bring forward"));
    assert!(!on_screen(&rt, "context-Send backward"));
    assert!(!on_screen(&rt, "context-Send to back"));

    // Adding an element behind the table enables backward reordering, not forward.
    rt.update(|s, _| {
        s.context_menu = None;
        s.store
            .document
            .elements
            .insert(0, rect_at("back", 600.0, 100.0));
        s.open_context_menu([150.0, 150.0], [150.0, 150.0]);
    });
    rt.frame(0.04);
    assert!(!on_screen(&rt, "context-Bring to front"));
    assert!(!on_screen(&rt, "context-Bring forward"));
    assert!(on_screen(&rt, "context-Send backward"));
    assert!(on_screen(&rt, "context-Send to back"));
}

#[test]
fn flip_is_offered_only_when_flipping_would_change_the_selection() {
    let mut s = state();
    let mut table1 = Element::new("table", 100.0, 100.0);
    table1.id = "t1".into();
    let mut table2 = Element::new("table", 600.0, 100.0);
    table2.id = "t2".into();
    let mut rect = rect_at("r1", 100.0, 400.0);
    rect.rotation = 30.0;
    let mut timeline = Element::new("timeline", 100.0, 600.0);
    timeline.id = "tl".into();
    timeline.rotation = 30.0;
    let mut h_arrow = Element::new("arrow", 100.0, 800.0);
    h_arrow.id = "arr".into();
    h_arrow.w = 120.0;
    h_arrow.h = 0.0;
    h_arrow.points = vec![[0.0, 0.0], [120.0, 0.0]];
    let mut bound = Element::new("arrow", 100.0, 900.0);
    bound.id = "bound".into();
    bound.w = 100.0;
    bound.h = 50.0;
    bound.points = vec![[0.0, 0.0], [100.0, 50.0]];
    bound.bindings = Some(crate::scene::Bindings {
        start_id: Some("t1".into()),
        end_id: Some("t2".into()),
        ..Default::default()
    });
    s.store.document.elements = vec![table1, table2, rect, timeline, h_arrow, bound];

    s.selected = vec!["t1".into()];
    assert!(!s.can(&Command::FlipHorizontal));
    assert!(!s.can(&Command::FlipVertical));
    let before = s.store.revision;
    let mut tx = Tx::default();
    s.run(Command::FlipHorizontal, &mut tx);
    assert_eq!(s.store.revision, before, "noop flip does not commit");

    // Two tables side-by-side swap horizontally, not vertically.
    s.selected = vec!["t1".into(), "t2".into()];
    assert!(s.can(&Command::FlipHorizontal));
    assert!(!s.can(&Command::FlipVertical));

    // A tilted shape flips on both axes; a tilted timeline ignores rotation.
    s.selected = vec!["r1".into()];
    assert!(s.can(&Command::FlipHorizontal));
    assert!(s.can(&Command::FlipVertical));
    s.selected = vec!["tl".into()];
    assert!(!s.can(&Command::FlipHorizontal));
    assert!(!s.can(&Command::FlipVertical));

    // A horizontal arrow flips horizontally (reverses head) but not vertically.
    s.selected = vec!["arr".into()];
    assert!(s.can(&Command::FlipHorizontal));
    assert!(!s.can(&Command::FlipVertical));

    // A 2-point connector bound at both ends is pinned by its targets.
    s.selected = vec!["bound".into()];
    assert!(!s.can(&Command::FlipHorizontal));
    assert!(!s.can(&Command::FlipVertical));
}

#[test]
fn unsupported_actions_are_hidden_for_scenes_locked_and_matching_selections() {
    let mut s = state();
    let mut a = rect_at("a", 100.0, 100.0);
    a.w = 160.0;
    a.h = 100.0;
    let mut b = rect_at("b", 300.0, 100.0);
    b.w = 160.0;
    b.h = 200.0;
    let mut locked = rect_at("c", 500.0, 100.0);
    locked.locked = true;
    let mut scene = Element::new("scene", 0.0, 0.0);
    scene.id = "s1".into();
    s.store.document.elements = vec![a, b, locked, scene];

    // Locked element: cannot lock, paste style, or reorder.
    s.selected = vec!["c".into()];
    assert!(!s.can(&Command::Lock));
    assert!(s.can(&Command::Unlock));
    assert!(!s.can(&Command::PasteStyle));
    assert!(!s.can(&Command::BringToFront));
    assert!(!s.can(&Command::SendToBack));

    // Scene element: not painted in layer order, unstyled, and not a stamp.
    s.selected = vec!["s1".into()];
    assert!(!s.can(&Command::BringToFront));
    assert!(!s.can(&Command::SendToBack));
    assert!(!s.can(&Command::Hide));
    assert!(!s.can(&Command::CopyStyle));
    assert!(!s.can(&Command::PasteStyle));
    assert!(!s.can(&Command::SaveStamp));

    // Same-width, different-height pair: MatchWidth is a noop, MatchHeight/Size apply.
    s.selected = vec!["a".into(), "b".into()];
    assert!(!s.can(&Command::MatchWidth));
    assert!(s.can(&Command::MatchHeight));
    assert!(s.can(&Command::MatchSize));

    // 1 unlocked + 1 locked cannot Group, Align, or Match.
    s.selected = vec!["a".into(), "c".into()];
    assert!(!s.can(&Command::Group));
    assert!(!s.can(&Command::Align(Align2::Left)));
    assert!(!s.can(&Command::MatchSize));

    // 2 unlocked + 1 locked cannot Distribute.
    s.selected = vec!["a".into(), "b".into(), "c".into()];
    assert!(!s.can(&Command::DistributeHorizontal));
    assert!(s.can(&Command::Group));
    let mut tx = Tx::default();
    s.run(Command::Group, &mut tx);
    s.selected = vec!["a".into(), "b".into()];
    assert!(!s.can(&Command::Group), "already in the same group");
    assert!(s.can(&Command::Ungroup));
}

#[test]
fn submitting_ai_prompt_or_follow_up_closes_ai_panel() {
    // 1. Empty prompt shows a validation error and keeps the panel open.
    let mut s = state();
    s.client = Some(ai::Client::dummy_for_test());
    s.show_prompt();
    s.prompt = TextEdit::new("   ");
    s.submit_prompt(&mut Tx::default());
    assert!(s.error.is_some());
    assert!(s.ai_panel.open, "validation error must keep AI panel open");

    // 2. Queued AI job closes the panel.
    let mut s = state();
    s.client = Some(ai::Client::dummy_for_test());
    start_job_for(&mut s, "ses_block");
    s.show_prompt();
    s.prompt = TextEdit::new("draw a lighthouse");
    s.submit_prompt(&mut Tx::default());
    assert!(!s.ai_panel.open, "submitting AI prompt closes AI panel");
    assert!(s.error.is_none());
    assert_eq!(s.working_jobs(), 2);

    // 3. Follow-up on a finished job queues/starts and closes the panel.
    let mut s = state();
    s.client = Some(ai::Client::dummy_for_test());
    start_job_in(
        &mut s,
        "ses_done",
        crate::claims::Area::Region([0.0, 0.0, 100.0, 100.0]),
    );
    s.tx.send(Event::Finished {
        session_id: "ses_done".into(),
        patch: None,
    })
    .unwrap();
    s.poll(&mut Tx::default());
    // Hold a whole-canvas claim so the follow-up queues cleanly without hitting network.
    start_job_for(&mut s, "ses_hold");
    s.ai_panel.last = Some(("ses_done".into(), ai::Mode::Draw));
    s.show_prompt();
    s.ai_panel.follow_up = TextEdit::new("make it red");
    s.send_follow_up(&mut Tx::default());
    assert!(!s.ai_panel.open, "sending follow-up closes AI panel");
    assert!(s.error.is_none());
}

#[test]
fn the_ask_model_overrides_only_the_submitted_job() {
    let mut s = state();
    s.client = Some(ai::Client::dummy_for_test());
    s.settings.model = "openai/gpt-6-luna".into();
    s.show_prompt();
    assert_eq!(s.ai_panel.ask_model, "openai/gpt-6-luna");
    // The picker changes this ask only: saved settings never move.
    s.pick_ask_model("anthropic/claude-9");
    assert_eq!(s.ai_panel.ask_model, "anthropic/claude-9");
    assert_eq!(s.settings.model, "openai/gpt-6-luna");
    s.prompt = TextEdit::new("draw a lighthouse");
    s.submit_prompt(&mut Tx::default());
    assert_eq!(s.jobs.len(), 1);
    assert_eq!(s.jobs[0].model, "anthropic/claude-9");
    assert_eq!(s.settings.model, "openai/gpt-6-luna");

    // Choosing the server default for one ask sends empty without clearing settings.
    let mut s = state();
    s.client = Some(ai::Client::dummy_for_test());
    s.settings.model = "openai/gpt-6-luna".into();
    s.show_prompt();
    s.pick_ask_default();
    assert!(s.ai_panel.ask_model.is_empty());
    s.prompt = TextEdit::new("draw a buoy");
    s.submit_prompt(&mut Tx::default());
    assert_eq!(s.jobs[0].model, "");
    assert_eq!(s.settings.model, "openai/gpt-6-luna");
}

#[test]
fn ai_changes_start_hidden_and_toggle_on_demand_with_alt_d() {
    let mut s = state();
    start_job_for(&mut s, "ses_changes");
    s.tx.send(Event::Finished {
        session_id: "ses_changes".into(),
        patch: Some(patch_adding("added_box", 40.0, 40.0)),
    })
    .unwrap();
    s.poll(&mut Tx::default());

    assert!(!s.changes.is_empty(), "finished AI job records its changes");
    assert!(
        !s.changes.shown,
        "AI change outlines stay hidden until asked"
    );

    let mut rt = rt_for(s);
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("ai-changes")),
        "no ai-changes overlay on screen right after AI finishes"
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("toggle-changes")),
        "Show changes button is available in the status bar"
    );

    // Alt+D shows the outlines on demand, and pressing it again hides them.
    let alt = Mods {
        alt: true,
        ..Default::default()
    };
    rt.key(KeyEvent {
        key: Key::Text("d".into()),
        mods: alt,
    });
    rt.frame(0.02);
    assert!(rt.state.changes.shown);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("ai-changes"))
    );

    rt.key(KeyEvent {
        key: Key::Text("d".into()),
        mods: alt,
    });
    rt.frame(0.02);
    assert!(!rt.state.changes.shown);
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("ai-changes"))
    );

    // Clicking the status bar button also shows and hides the outlines.
    let [bx, by, bw, bh] = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("toggle-changes"))
        .expect("toggle-changes button")
        .rect;
    rt.pointer_down(bx + bw / 2.0, by + bh / 2.0);
    rt.pointer_up(bx + bw / 2.0, by + bh / 2.0);
    rt.frame(0.02);
    assert!(rt.state.changes.shown);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("ai-changes"))
    );
}

// ---- Workspace leases in the window (workspace_leases.rs, docs/next/script-workspaces.md section 3.2) ----

/// The workspace the lease fixtures use: a drawing's id, then twelve hex digits. Its short name is `00aa11bb`.
pub(crate) const LEASED_WORKSPACE: &str = "0123456789abcdef0123456789abcdef-00aa11bb22cc";

/// A drawing folder under `root`, with its file and one lease record in `workspaces/`, written the way the service
/// writes them. `rect` is the leased region as left, top, right, bottom. Returns the drawing file.
pub(crate) fn lease_on_disk(root: &std::path::Path, rect: [f32; 4], expires_at: u64) -> PathBuf {
    let folder = root.join("0123456789abcdef0123456789abcdef");
    std::fs::create_dir_all(folder.join("workspaces")).unwrap();
    let document = folder.join("drawing.rune-canvas.json");
    std::fs::write(&document, b"{}").unwrap();
    let lease = serde_json::json!({
        "workspace": LEASED_WORKSPACE,
        "base_revision": 1,
        "area": {"kind": "region", "rect": rect},
        "locks": true,
        "ttl_minutes": 30,
        "created_at": 0,
        "expires_at": expires_at,
        "running": false,
    });
    std::fs::write(
        folder
            .join("workspaces")
            .join(format!("{LEASED_WORKSPACE}.lease.json")),
        lease.to_string(),
    )
    .unwrap();
    document
}

/// The lease record `lease_on_disk` wrote, read back as JSON.
pub(crate) fn lease_record(document: &std::path::Path) -> serde_json::Value {
    let path = document
        .parent()
        .unwrap()
        .join("workspaces")
        .join(format!("{LEASED_WORKSPACE}.lease.json"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// A window on a drawing file with a lease in `root`, its leases read once.
pub(crate) fn window_with_lease(root: &std::path::Path, rect: [f32; 4]) -> (AppState, PathBuf) {
    let far = crate::service::window_leases::unix_now() + 1800;
    let document = lease_on_disk(root, rect, far);
    let mut s = state();
    s.workspace_leases = crate::app::workspace_leases::WorkspaceLeases::in_root(root.to_path_buf());
    s.file = Some(document.clone());
    s.tick_workspace_leases(Instant::now());
    (s, document)
}

pub(crate) fn lease_test_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "crtalo-leases-{name}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn a_lease_the_window_reads_refuses_the_persons_edit_inside_its_area_and_names_the_workspace() {
    let root = lease_test_root("refuse");
    let (s, _) = window_with_lease(&root, [-10.0, -10.0, 300.0, 300.0]);
    assert_eq!(s.workspace_leases.shown.len(), 1);
    assert_eq!(s.workspace_leases.shown[0].workspace, LEASED_WORKSPACE);
    assert_eq!(
        s.claims
            .by_holder(&crate::claims::Holder::Headless {
                job: LEASED_WORKSPACE.into()
            })
            .len(),
        1,
        "the lease is a claim, the same one an AI job takes"
    );
    let before = s.store.document.clone();

    let mut inside = before.clone();
    inside.elements.push(rect_at("mine", 40.0, 40.0));
    let refusal = s
        .claim_refusal(&before, &inside)
        .expect("an edit in the area is refused");
    assert!(refusal.contains("Workspace 00aa11bb"), "{refusal}");
    assert!(!refusal.contains("AI is working"), "{refusal}");
    assert!(
        s.claim_message_at([50.0, 50.0]).is_some(),
        "a gesture cannot start there"
    );
    assert!(s.claim_message_at([900.0, 50.0]).is_none());

    let mut outside = before.clone();
    outside.elements.push(rect_at("far", 700.0, 0.0));
    assert!(
        s.claim_refusal(&before, &outside).is_none(),
        "edits elsewhere work"
    );

    // A rectangle is not the only thing: an AI result that adds a shape there is refused at commit too.
    let patch = crate::scene::Patch {
        base_revision: 0,
        operation_id: "ai".into(),
        summary: "ai".into(),
        delete_ids: vec![],
        upsert_elements: vec![rect_at("ai-made", 40.0, 40.0)],
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    };
    let refusal = s
        .lease_refusal(&patch)
        .expect("the result would land in the area");
    assert!(refusal.contains("Workspace 00aa11bb"), "{refusal}");
    let elsewhere = crate::scene::Patch {
        upsert_elements: vec![rect_at("ai-far", 700.0, 0.0)],
        ..patch
    };
    assert!(s.lease_refusal(&elsewhere).is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_ai_result_into_a_leased_area_is_not_added_and_the_job_says_why() {
    let root = lease_test_root("ai");
    let (mut s, _) = window_with_lease(&root, [-10.0, -10.0, 300.0, 300.0]);
    let before = s.store.document.clone();
    let patch = crate::scene::Patch {
        base_revision: 0,
        operation_id: "ai".into(),
        summary: "ai".into(),
        delete_ids: vec![],
        upsert_elements: vec![rect_at("ai-made", 40.0, 40.0)],
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    };
    s.apply_run_commit(super::assist::PendingCommit {
        claim: 0,
        scope: crate::canvas_api::Scope::everything(),
        base: before.clone(),
        patch,
    });
    assert_eq!(s.store.document, before, "nothing was added");
    let error = s.error.clone().unwrap_or_default();
    assert!(error.contains("Workspace 00aa11bb"), "{error}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_lease_that_expired_is_neither_shown_nor_honoured_and_a_file_change_drops_it() {
    let root = lease_test_root("expired");
    let past = crate::service::window_leases::unix_now() - 10;
    let document = lease_on_disk(&root, [-10.0, -10.0, 300.0, 300.0], past);
    let mut s = state();
    s.workspace_leases = crate::app::workspace_leases::WorkspaceLeases::in_root(root.clone());
    s.file = Some(document);
    s.tick_workspace_leases(Instant::now());
    assert!(s.workspace_leases.shown.is_empty());
    let before = s.store.document.clone();
    let mut inside = before.clone();
    inside.elements.push(rect_at("mine", 40.0, 40.0));
    assert!(
        s.claim_refusal(&before, &inside).is_none(),
        "an expired lease holds nothing"
    );

    // A live lease, then the window opens another file: the claim belongs to the file it was read for.
    let (mut s, _) = window_with_lease(&root, [-10.0, -10.0, 300.0, 300.0]);
    assert_eq!(s.claims.iter().count(), 1);
    s.file = Some(root.join("other.rune-canvas.json"));
    s.tick_workspace_leases(Instant::now());
    assert!(s.workspace_leases.shown.is_empty());
    assert_eq!(s.claims.iter().count(), 0, "the old file's claims go");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_paused_drawing_runs_implicit_workspace_is_no_lease_in_the_window_and_blocks_no_edit() {
    let root = lease_test_root("implicit");
    let far = crate::service::window_leases::unix_now() + 1800;
    let document = lease_on_disk(&root, [-10.0, -10.0, 300.0, 300.0], far);
    // What the service writes for a drawing run's implicit workspace: the whole drawing, unlocked, held by its run.
    let implicit = serde_json::json!({
        "workspace": LEASED_WORKSPACE,
        "base_revision": 1,
        "area": {"kind": "whole"},
        "locks": false,
        "ttl_minutes": 30,
        "created_at": 0,
        "expires_at": far,
        "running": false,
        "run": "r_0123456789abcdef",
    });
    std::fs::write(
        document
            .parent()
            .unwrap()
            .join("workspaces")
            .join(format!("{LEASED_WORKSPACE}.lease.json")),
        implicit.to_string(),
    )
    .unwrap();
    let mut s = state();
    s.workspace_leases = crate::app::workspace_leases::WorkspaceLeases::in_root(root.clone());
    s.file = Some(document);
    s.tick_workspace_leases(Instant::now());
    assert!(
        s.workspace_leases.shown.is_empty(),
        "no row in the AI panel and no frame on the canvas"
    );
    assert!(s.claims.iter().next().is_none(), "no claim is made");
    let before = s.store.document.clone();
    let mut inside = before.clone();
    inside.elements.push(rect_at("mine", 40.0, 40.0));
    assert!(
        s.claim_refusal(&before, &inside).is_none(),
        "an edit where the run's draft would land is not refused"
    );
    assert!(s.claim_message_at([50.0, 50.0]).is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_person_release_in_the_window_drops_the_hold_and_the_record_says_so() {
    let root = lease_test_root("release");
    let (mut s, document) = window_with_lease(&root, [-10.0, -10.0, 300.0, 300.0]);
    let before = s.store.document.clone();
    let mut inside = before.clone();
    inside.elements.push(rect_at("mine", 40.0, 40.0));
    assert!(s.claim_refusal(&before, &inside).is_some());

    s.release_workspace_lease(LEASED_WORKSPACE);

    assert!(
        s.workspace_leases.shown.is_empty(),
        "the window stops showing it"
    );
    assert_eq!(s.claims.iter().count(), 0, "and stops honouring it");
    assert!(
        s.claim_refusal(&before, &inside).is_none(),
        "the area is the person's again"
    );
    assert!(s.error.is_none(), "{:?}", s.error);
    assert!(s.status.contains("Released"), "{}", s.status);
    assert_eq!(
        lease_record(&document)["released"],
        true,
        "the service sees the release"
    );
    // The next read keeps it released: the record holds nothing, so nothing comes back.
    s.tick_workspace_leases(Instant::now());
    assert!(s.workspace_leases.shown.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_live_chat_cannot_claim_a_leased_area_and_is_told_which_workspace_holds_it() {
    let root = lease_test_root("chat");
    let (mut s, _) = window_with_lease(&root, [-10.0, -10.0, 300.0, 300.0]);
    // A chat asks for a region inside the lease: the same request a chat's open makes (assist.rs), not queued.
    let refused = s
        .claims
        .request(
            &s.store.document,
            crate::claims::Holder::Chat {
                draft: "d1".into(),
                client: "Claude Code".into(),
            },
            crate::claims::Area::Region([0.0, 0.0, 100.0, 100.0]),
            "chat",
            false,
        )
        .unwrap_err();
    let labels: Vec<String> = refused
        .blocking
        .iter()
        .filter_map(|id| s.claims.get(*id))
        .map(|claim| claim.label.clone())
        .collect();
    assert_eq!(labels.len(), 1, "{labels:?}");
    assert!(labels[0].starts_with("workspace 00aa11bb"), "{labels:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_chat_drawing_into_a_leased_area_is_refused_at_commit_and_nothing_is_added() {
    let root = lease_test_root("chat-commit");
    let (mut s, _) = window_with_lease(&root, [-10.0, -10.0, 300.0, 300.0]);
    let dir = test_directory("chat-commit-live");
    s.set_live(true, |waker| {
        crate::canvas_api::live::LiveBridge::in_directory(dir.clone(), waker)
    });
    // A chat that opened before the lease was read: its claim is the whole drawing's, and it is running.
    let before = s.store.document.clone();
    let claim = start_job_in(&mut s, "chat-draft", crate::claims::Area::Whole);
    s.jobs.last_mut().unwrap().holder = super::jobs::JobHolder::Chat;
    s.jobs.last_mut().unwrap().base = Some(before.clone());
    let patch = crate::scene::Patch {
        base_revision: 0,
        operation_id: "chat".into(),
        summary: "chat".into(),
        delete_ids: vec![],
        upsert_elements: vec![rect_at("chat-made", 40.0, 40.0)],
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    };
    let refused = s
        .commit_live(
            "chat-draft",
            &patch,
            &crate::canvas_api::Scope::everything(),
            &[],
        )
        .unwrap_err();
    assert!(refused.contains("Workspace 00aa11bb"), "{refused}");
    assert_eq!(s.store.document, before, "nothing was added");
    assert!(
        s.jobs.iter().any(|j| j.claim == claim),
        "the chat's job is still there"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn switching_preserves_order_private_assets_and_independent_undo_and_view() {
    let mut s = state();
    let mut docs = Vec::new();
    for i in 0..5 {
        if i != 0 {
            s.new_document();
        }
        let mut next = s.store.document.clone();
        next.meta.title = format!("Sheet {i}");
        next.elements.push(rect_at(&format!("r{i}"), 100., 100.));
        assert!(s.commit(next));
        s.selected = vec![format!("r{i}")];
        s.store.document.viewport.zoom = 1. + i as f32 * 0.1;
        s.store.document.viewport.pan_x = -42. * i as f32;
        docs.push((s.store.document.clone(), s.assets.folder().to_owned()));
    }
    for i in [1, 0, 4, 2, 3, 0, 1] {
        s.switch_image(i);
        assert_eq!(s.active_image(), i);
        assert_eq!(s.store.document, docs[i].0);
        assert_eq!(s.selected, [format!("r{i}")]);
        assert_eq!(s.assets.folder(), docs[i].1);
        for n in 0..5 {
            assert_eq!(s.image_title(n), format!("Sheet {n}"));
            assert!(s.image_dirty(n));
        }
    }
    s.undo(false);
    assert!(s.store.document.elements.is_empty());
    s.switch_image(3);
    assert_eq!(s.store.document, docs[3].0);
    s.switch_image(1);
    s.undo(true);
    assert_eq!(s.store.document.elements, docs[1].0.elements);
    s.close_image(0);
    assert_eq!(s.modal, Modal::ConfirmDiscard);
    s.confirm_document_action(false);
    assert_eq!(s.active_image(), 0);
    assert_eq!(s.image_title(0), "Sheet 1");
    assert_eq!(s.image_title(3), "Sheet 4");
}

#[test]
fn closing_the_window_recovers_all_changed_untitled_images_and_only_those() {
    let dir = test_directory("all-images-recovery");
    let mut s = state();
    s.snapshot_only = false;
    s.insert("rect");
    s.new_document();
    s.new_document();
    s.insert("ellipse");
    keep_unsaved_work(&mut s, std::slice::from_ref(&dir)).unwrap();
    let mut kinds: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .ends_with(".rune-canvas.json")
        })
        .map(|e| {
            persistence::load(&e.path()).unwrap().0.elements[0]
                .kind
                .clone()
        })
        .collect();
    kinds.sort();
    assert_eq!(kinds, ["ellipse", "rect"]);
    assert_eq!(s.active_image(), 2);
    s.close_image(0);
    s.confirm_document_action(false);
    assert_eq!(visible_files(&dir), 1);
    s.close_image(1);
    s.confirm_document_action(false);
    assert_eq!(visible_files(&dir), 0);
    s.close_image(0);
    assert_eq!(s.image_count(), 1);
    assert_eq!(s.store.document, new_drawing());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn opening_an_existing_image_focuses_its_store_and_each_writer_keeps_its_file() {
    let (mut s, dir, path) = saved_drawing("multi-autosave");
    let second = dir.join("second.rune-canvas.json");
    write_drawing(&second, &new_drawing());
    s.insert("ellipse");
    s.open_recent(second.clone());
    s.insert("diamond");
    s.open_recent(path.clone());
    assert_eq!(s.active_image(), 0);
    assert_eq!(s.image_count(), 2);
    assert!(!s.image_dirty(0) && !s.image_dirty(1));
    assert!(s.store.can_undo());
    assert_eq!(persistence::load(&path).unwrap().0.elements.len(), 2);
    assert_eq!(
        persistence::load(&second).unwrap().0.elements[0].kind,
        "diamond"
    );
    s.close_image(1);
    assert_eq!(s.image_count(), 1);
    assert_eq!(s.file.as_ref(), Some(&path));
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn files_tour_highlights_the_active_pill_after_the_first_has_scrolled_away() {
    let mut s = state();
    for _ in 0..10 {
        s.new_document();
    }
    s.guide.testing = false;
    s.start_files_tour();
    s.guide_next();
    s.guide_next();
    let mut rt = rt_for(s);
    rt.frame(0.016);
    assert!(!on_screen(&rt, "image-pill-1"));
    let spot = rect_on_screen(&rt, "guide-spotlight-0");
    let pill = rect_on_screen(&rt, "image-pill-11");
    assert!(overlaps(spot, pill));
    assert!(!overlaps(spot, rect_on_screen(&rt, "image-open")));
}

#[test]
fn dragging_empty_space_inside_a_selected_freehand_box_moves_it() {
    let mut s = state();
    let mut stroke = Element::new("freehand", 500.0, 300.0);
    stroke.id = "arch".into();
    stroke.x = 500.0;
    stroke.y = 300.0;
    stroke.w = 200.0;
    stroke.h = 200.0;
    stroke.points = vec![[0.0, 0.0], [100.0, 200.0], [200.0, 0.0]];
    s.store.document.elements.push(stroke);
    s.selected = vec!["arch".into()];
    s.tool = Tool::Select;

    // (600, 360) is empty space inside the V-stroke's bounding box, far from its segments.
    let mut rt = rt_for(s);
    rt.pointer_down(600.0, 360.0);
    rt.pointer_move(650.0, 390.0);
    rt.pointer_up(650.0, 390.0);
    rt.frame(0.02);

    assert_eq!(rt.state.selected, vec!["arch"]);
    let moved = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "arch")
        .unwrap();
    assert!((moved.x - 550.0).abs() < 0.01, "x={}", moved.x);
    assert!((moved.y - 330.0).abs() < 0.01, "y={}", moved.y);

    // Clicking outside the selection box still clears selection.
    rt.pointer_down(450.0, 250.0);
    rt.pointer_up(450.0, 250.0);
    rt.frame(0.02);
    assert!(rt.state.selected.is_empty());
}

#[test]
fn rotated_freehand_selection_outline_matches_its_handle_box() {
    let mut s = state();
    let mut stroke = Element::new("freehand", 200.0, 200.0);
    stroke.id = "ink".into();
    stroke.w = 200.0;
    stroke.h = 100.0;
    stroke.rotation = 45.0;
    stroke.points = vec![[0.0, 0.0], [200.0, 100.0]];
    s.store.document.elements.push(stroke);
    s.selected = vec!["ink".into()];

    let mut rt = rt_for(s);
    rt.frame(0.016);
    let outline = rect_on_screen(&rt, "selection-outline-ink");
    // Unrotated element box (200x100) + 12px padding = 212x112, rotated by 45 degrees:
    // its screen-space AABB is (212 + 112) * sqrt(2)/2 ≈ 229.10 (not the ~224.13 unrotated
    // world-bounds box).
    let expected = (212.0 + 112.0) * std::f32::consts::FRAC_1_SQRT_2;
    assert!(
        (outline[2] - expected).abs() < 0.5,
        "width={} expected={expected}",
        outline[2]
    );
    assert!(
        (outline[3] - expected).abs() < 0.5,
        "height={} expected={expected}",
        outline[3]
    );
}

// Clipboard routing: every form the clipboard offers is classified before any is read, and the
// window's own copy only fills a genuinely empty clipboard.

fn copy_rect_then_paste(content: rune::ClipboardContent) -> AppState {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let mut rt = rt_for(s);
    rt.key(cmd('c', Mods::default()));
    rt.frame(0.01);
    rt.pointer_move(900.0, 500.0);
    rt.frame(0.02);
    rt.paste_content(content);
    rt.frame(0.03);
    rt.state
}

#[test]
fn an_image_on_the_clipboard_beats_the_window_copy() {
    let image = rune::ClipboardImage::from_png(png(40)).unwrap();
    let s = copy_rect_then_paste(rune::ClipboardContent::new(String::new()).with_image(image));
    let rects = s
        .store
        .document
        .elements
        .iter()
        .filter(|e| e.kind == "rect")
        .count();
    assert_eq!(rects, 1, "the copied rectangle is not pasted again");
    assert_eq!(s.store.document.elements.last().unwrap().kind, "image");
}

#[test]
fn a_picture_file_on_the_clipboard_beats_the_window_copy() {
    let dir = test_directory("paste-route-file");
    std::fs::create_dir_all(&dir).unwrap();
    let picture = dir.join("shot.png");
    std::fs::write(&picture, png(32)).unwrap();
    let s = copy_rect_then_paste(rune::ClipboardContent::new(String::new()).with_files([picture]));
    let rects = s
        .store
        .document
        .elements
        .iter()
        .filter(|e| e.kind == "rect")
        .count();
    assert_eq!(rects, 1, "the copied rectangle is not pasted again");
    assert_eq!(s.store.document.elements.last().unwrap().kind, "image");
}

#[test]
fn a_whitespace_only_clipboard_is_still_empty_for_the_window_copy() {
    let s = copy_rect_then_paste(rune::ClipboardContent::new("  \n\t "));
    let rects = s
        .store
        .document
        .elements
        .iter()
        .filter(|e| e.kind == "rect")
        .count();
    assert_eq!(rects, 2, "the copied rectangle is pasted");
}

#[test]
fn an_html_only_table_is_pasted_as_a_table() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    let html = "<meta name=ProgId content=Excel.Sheet><table><tr><th>Name</th><th>Qty</th></tr><tr><td>apple</td><td>2</td></tr></table>";
    rt.paste_content(rune::ClipboardContent::new(String::new()).with_html(html));
    rt.frame(0.02);
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .any(|e| e.kind == "table"),
        "a table element is placed"
    );
    // rune's sanitizer drops the <meta> ProgId before the app sees the HTML, so the source
    // application is not known on this path (a gap in H40); the cell count still is.
    assert_eq!(rt.state.status, "Pasted Table (4 cells)");
    assert!(rt.state.paste_choice.as_ref().is_some_and(|c| c.from_html));
}

#[test]
fn an_office_table_with_its_text_and_picture_is_read_once_as_the_table() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    let html = "<table><tr><th>Name</th><th>Qty</th></tr><tr><td>apple</td><td>2</td></tr></table>";
    let image = rune::ClipboardImage::from_png(png(40)).unwrap();
    let content = rune::ClipboardContent::new("wrong\ttext\nnot\tthe\ttable")
        .with_html(html)
        .with_image(image);
    rt.paste_content(content);
    rt.frame(0.02);
    let kinds: Vec<&str> = rt
        .state
        .store
        .document
        .elements
        .iter()
        .map(|e| e.kind.as_str())
        .collect();
    assert_eq!(
        kinds.iter().filter(|k| **k == "table").count(),
        1,
        "{kinds:?}"
    );
    assert!(
        !kinds.contains(&"image"),
        "the preview picture is not pasted: {kinds:?}"
    );
    let table = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.kind == "table")
        .and_then(|e| e.table.as_ref())
        .expect("table data");
    assert_eq!(
        table.rows,
        vec![
            vec!["Name".to_string(), "Qty".to_string()],
            vec!["apple".to_string(), "2".to_string()]
        ],
        "the cells come from the HTML, not the plain text"
    );
}

#[test]
fn an_html_table_on_the_clipboard_beats_the_window_copy() {
    let html = "<table><tr><td>one</td><td>two</td></tr></table>";
    let s = copy_rect_then_paste(rune::ClipboardContent::new(String::new()).with_html(html));
    assert_eq!(
        s.store
            .document
            .elements
            .iter()
            .filter(|e| e.kind == "rect")
            .count(),
        1,
        "the copied rectangle is not pasted again"
    );
    assert!(
        s.store.document.elements.iter().any(|e| e.kind == "table"),
        "the HTML table is pasted"
    );
}

#[test]
fn a_document_on_the_clipboard_beats_the_window_copy() {
    let dir = test_directory("paste-route-document-stale");
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("deck.pptx");
    std::fs::write(&deck, b"PK\x03\x04").unwrap();
    let image = rune::ClipboardImage::from_png(png(40)).unwrap();
    let s = copy_rect_then_paste(
        rune::ClipboardContent::new(String::new())
            .with_image(image)
            .with_files([deck]),
    );
    assert_eq!(
        s.store.document.elements.len(),
        1,
        "neither the document nor its preview nor the window copy is pasted"
    );
    assert!(
        s.status.contains("document import is not available"),
        "{}",
        s.status
    );
}

#[test]
fn structured_text_past_the_plain_text_limit_is_read_whole() {
    let mut text = String::from("A\tB\tC\tD\n");
    let filler = "x".repeat(56);
    for i in 0..150 {
        text.push_str(&format!("item{i:03}\t{filler}\t{filler}\t{filler}\n"));
    }
    assert!(
        text.chars().count() > 20_000,
        "fixture is over the plain-text limit"
    );
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    rt.paste_content(rune::ClipboardContent::new(text));
    rt.frame(0.02);
    assert!(
        !rt.state.status.contains("Only the first 20000"),
        "structured text is not cut: {}",
        rt.state.status
    );
    let table = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.kind == "table")
        .and_then(|e| e.table.as_ref())
        .expect("a table");
    assert_eq!(table.rows.len(), 151, "the header and all 150 rows survive");
    assert_eq!(table.rows[150][1], filler);
}

#[test]
fn paste_as_text_on_a_native_copy_reads_it_as_text_instead_of_ignoring_the_intent() {
    use crate::app::clipboard::PasteIntent;
    use crate::app::paste_route::PasteAsTarget;
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    let payload = r#"{"magic":"crtalo-clipboard","version":1,"elements":[]}"#;
    rt.state.paste_intent = PasteIntent::As(PasteAsTarget::Text);
    rt.paste_content(rune::ClipboardContent::new(payload));
    rt.frame(0.02);
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .any(|e| e.kind == "text"),
        "Paste as Text reads the native payload's text"
    );
}

#[test]
fn paste_as_menu_is_built_from_actual_forms_and_runs_the_chosen_reading() {
    let clipboard = rune::clipboard::memory();
    clipboard.set_content(rune::ClipboardContent::new("just words"));
    let mut rt = rt_for(state());
    rt.use_clipboard(&clipboard);
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    rt.update(|s, tx| s.run(Command::PasteAs, tx));
    rt.frame(0.02);
    rt.frame(0.04);
    assert_eq!(rt.state.popover, Some(Popover::PasteAs));
    let rows = rt
        .state
        .paste_as_menu
        .clone()
        .expect("the clipboard read filled the menu");
    let enabled: Vec<(&str, bool)> = rows.iter().map(|o| (o.label, o.enabled)).collect();
    assert_eq!(
        enabled,
        vec![
            ("Table", false),
            ("Picture", false),
            ("Text", true),
            ("Code", true)
        ]
    );
    assert!(on_screen(&rt, "paste-as-menu"));
    // A disabled row does nothing.
    let [x, y, w, h] = rect_on_screen(&rt, "paste-as-picture");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.06);
    assert!(rt.state.store.document.elements.is_empty());
    assert_eq!(rt.state.popover, Some(Popover::PasteAs));
    // An enabled row closes the menu and pastes the chosen reading.
    let [x, y, w, h] = rect_on_screen(&rt, "paste-as-text");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.08);
    rt.frame(0.10);
    assert_eq!(rt.state.popover, None);
    assert_eq!(rt.state.store.document.elements.len(), 1);
    assert_eq!(rt.state.store.document.elements[0].kind, "text");
}

#[test]
fn html_without_a_table_is_reported_not_silently_dropped() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    rt.paste_content(rune::ClipboardContent::new(String::new()).with_html("<div></div>"));
    rt.frame(0.02);
    assert!(rt.state.store.document.elements.is_empty());
    assert!(rt.state.error.is_some(), "the refusal names the problem");
}

#[test]
fn a_document_file_is_named_and_its_preview_picture_is_not_pasted() {
    let dir = test_directory("paste-route-document");
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("deck.pptx");
    std::fs::write(&deck, b"PK\x03\x04").unwrap();
    let image = rune::ClipboardImage::from_png(png(40)).unwrap();
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    rt.paste_content(
        rune::ClipboardContent::new(String::new())
            .with_image(image)
            .with_files([deck]),
    );
    rt.frame(0.02);
    assert!(rt.state.store.document.elements.is_empty());
    assert!(
        rt.state.status.contains("document import is not available"),
        "{}",
        rt.state.status
    );
}

#[test]
fn a_pasted_document_opens_the_import_window_when_a_backend_is_available() {
    let dir = test_directory("paste-route-document-window");
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("deck.pptx");
    std::fs::write(&deck, b"PK\x03\x04").unwrap();
    let mut s = state();
    s.doc_import.backend = std::sync::Arc::new(crate::app::doc_import::fake::FakeBackend::ready());
    // A stale window copy and a preview bitmap must not win over the document.
    s.copied = vec![rect_at("copied", 10.0, 10.0)];
    let mut rt = rt_for(s);
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    let image = rune::ClipboardImage::from_png(png(40)).unwrap();
    rt.paste_content(
        rune::ClipboardContent::new(String::new())
            .with_image(image)
            .with_files([deck]),
    );
    rt.frame(0.02);
    rt.state.doc_import.settle();
    rt.frame(0.02);
    assert_eq!(rt.state.modal, Modal::DocImport);
    assert_eq!(
        rt.state.doc_import.phase,
        crate::app::doc_import::Phase::Select
    );
    assert!(
        rt.state.store.document.elements.is_empty(),
        "neither the stale window copy nor the preview picture is pasted"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_native_payload_still_beats_a_document_file_on_the_clipboard() {
    let dir = test_directory("paste-route-native-document");
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("deck.pptx");
    std::fs::write(&deck, b"PK\x03\x04").unwrap();
    let element = rect_at("native", 10.0, 10.0);
    let payload = serde_json::json!({
        "magic": "crtalo-clipboard",
        "version": 1,
        "elements": [element],
    })
    .to_string();
    let mut s = state();
    s.doc_import.backend = std::sync::Arc::new(crate::app::doc_import::fake::FakeBackend::ready());
    let mut rt = rt_for(s);
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    rt.paste_content(rune::ClipboardContent::new(payload).with_files([deck]));
    rt.frame(0.02);
    assert_eq!(rt.state.modal, Modal::None);
    assert!(!rt.state.doc_import.is_open());
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .any(|e| e.kind == "rect"),
        "the native payload is pasted"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn paste_as_reads_the_requested_form_or_says_it_is_missing() {
    use crate::app::clipboard::PasteIntent;
    use crate::app::paste_route::PasteAsTarget;
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    rt.state.paste_intent = PasteIntent::As(PasteAsTarget::Picture);
    rt.paste_content(rune::ClipboardContent::new("just words"));
    rt.frame(0.02);
    assert!(rt.state.store.document.elements.is_empty());
    assert_eq!(
        rt.state.error.as_deref(),
        Some("The clipboard has no picture")
    );
    rt.state.paste_intent = PasteIntent::As(PasteAsTarget::Code);
    rt.paste_content(rune::ClipboardContent::new("fn main() {}"));
    rt.frame(0.03);
    assert!(!rt.state.store.document.elements.is_empty());
}

#[test]
fn animate_flow_setting_does_not_change_headless_video_flow_frames() {
    let mut s = state();
    let mut arrow = Element::new("arrow", 100.0, 100.0);
    arrow.id = "flow".into();
    arrow.w = 140.0;
    arrow.points = vec![[0.0, 0.0], [140.0, 0.0]];
    arrow.style.flow = Some(Flow {
        look: crate::scene::FlowLook::Comet,
        ..Default::default()
    });
    s.store.document.elements.push(arrow);
    let document = s.store.document.clone();
    s.canvas_size = [1200.0, 800.0];
    let plan = crate::replay::ReplayPlan::paced(
        &document,
        crate::replay::ReplayPace::Duration(2.0),
        None,
        false,
    );
    s.replay = Some(HeadlessReplay {
        source: document.clone(),
        tip: false,
        plan,
        scenes: None,
        seconds: Cell::new(0.0),
    });
    s.headless.replay_flow = true;
    s.settings.animate_flow = false;
    let viewport = document.viewport.clone();
    let context = s.render_context(&viewport, [1200.0, 800.0], false);
    let frame = context
        .flow
        .expect("video replays keep their flow clock when the editor setting is off");
    assert!(matches!(frame.clock, crate::flow::FlowClock::Replay { .. }));
}

#[test]
fn prose_past_the_plain_text_limit_says_it_was_cut() {
    let mut rt = rt_for(state());
    rt.pointer_move(400.0, 300.0);
    rt.frame(0.0);
    let long = "lorem ipsum dolor ".repeat(1_500);
    rt.paste_content(rune::ClipboardContent::new(long));
    rt.frame(0.02);
    assert!(
        rt.state.status.contains("Only the first 20000 characters"),
        "{}",
        rt.state.status
    );
}

/// A state whose Shapes panel reads its packs from a folder of this test's own.
fn hotkey_state() -> (AppState, std::path::PathBuf) {
    let s = state();
    let root =
        std::env::temp_dir().join(format!("crtalo-hotkeys-{}", uuid::Uuid::new_v4().simple()));
    let reg = crate::packs::Registry::load_in(&root, &s.settings);
    *s.shapes_registry.borrow_mut() = Some(reg);
    (s, root)
}

fn type_text(s: &mut AppState, text: &str, mods: Mods) -> bool {
    on_key(
        s,
        &KeyEvent {
            key: Key::Text(text.into()),
            mods,
        },
        &mut rune::Tx::default(),
    )
}

fn runtime_with(s: AppState) -> Runtime<AppState> {
    let mut rt = Runtime::new(
        s,
        view::view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

/// A key as a real layout delivers it: the typed text, the unshifted base character and the
/// physical key that produced it.
fn layout_key(
    rt: &mut Runtime<AppState>,
    text: &str,
    base: char,
    code: rune::PhysicalKeyCode,
    mods: Mods,
) {
    rt.key_with(
        KeyEvent {
            key: Key::Text(text.into()),
            mods,
        },
        code,
        Some(base),
    );
    rt.frame(0.016);
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn hotkeys_plain_s_is_sticky_and_shift_s_opens_shapes() {
    let (mut s, root) = hotkey_state();
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    assert!(type_text(&mut s, "s", Mods::default()));
    assert_eq!(s.store.document.elements.len(), 1);
    assert_eq!(s.popover, None);

    s.popover = Some(Popover::Stamps);
    assert!(type_text(&mut s, "S", shift));
    assert_eq!(s.popover, Some(Popover::Shapes));
    assert_eq!(s.store.document.elements.len(), 1);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn hotkeys_shift_x_toggles_scenes_and_plain_x_keeps_the_scene_tool() {
    let mut s = state();
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    let scenes0 = s.scenes_layer;
    assert!(type_text(&mut s, "X", shift));
    assert_eq!(s.scenes_layer, !scenes0);
    assert_eq!(s.popover, None);
    assert!(type_text(&mut s, "x", Mods::default()));
    assert_eq!(s.tool, Tool::Scene);
}

#[test]
fn hotkeys_shift_g_inserts_a_mermaid_diagram_block() {
    let mut s = state();
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    s.popover = Some(Popover::Stamps);
    assert!(type_text(&mut s, "G", shift));
    assert_eq!(s.popover, None);
    let last = s.store.document.elements.last().expect("diagram inserted");
    assert_eq!(last.kind, "diagram");
}

#[test]
fn hotkeys_shift_u_opens_the_uml_submenu_for_class_and_sequence() {
    let mut s = state();
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    assert!(type_text(&mut s, "U", shift));
    assert_eq!(s.popover, Some(Popover::DiagramMenu));
    assert!(s.uml.submenu_open);
    assert!(type_text(&mut s, "c", Mods::default()));
    assert_eq!(s.popover, None);
    assert_eq!(
        s.store
            .document
            .elements
            .last()
            .expect("class inserted")
            .kind,
        "uml_class"
    );

    assert!(type_text(&mut s, "U", shift));
    assert!(type_text(&mut s, "s", Mods::default()));
    assert_eq!(s.popover, None);
    assert_eq!(s.store.document.elements.len(), 2);
}

#[test]
fn hotkeys_shift_zero_is_100_percent_on_us_and_german_layouts() {
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    // Without a physical key the typed symbol alone decides: ")" is Shift+0 on a US layout.
    let mut s = state();
    s.store.document.viewport.zoom = 2.5;
    assert!(type_text(&mut s, ")", shift));
    assert!(near(s.store.document.viewport.zoom, 1.0));

    // With the physical key: US Shift+0 is ")" on Digit0, German Shift+0 is "=" on Digit0 and must
    // reset rather than zoom in, and German Shift+9 is ")" on Digit9 and must leave the zoom alone.
    let mut rt = runtime_with(state());
    rt.update(|s, _| s.store.document.viewport.zoom = 2.5);
    layout_key(&mut rt, ")", '0', rune::PhysicalKeyCode::Digit0, shift);
    assert!(near(rt.state.store.document.viewport.zoom, 1.0));
    rt.update(|s, _| s.store.document.viewport.zoom = 2.5);
    layout_key(&mut rt, "=", '0', rune::PhysicalKeyCode::Digit0, shift);
    assert!(near(rt.state.store.document.viewport.zoom, 1.0));
    rt.update(|s, _| s.store.document.viewport.zoom = 2.5);
    layout_key(&mut rt, ")", '9', rune::PhysicalKeyCode::Digit9, shift);
    assert!(near(rt.state.store.document.viewport.zoom, 2.5));
}

#[test]
fn hotkeys_quote_fits_the_selection_only_from_the_two_key() {
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    // With no physical key a typed quote is not Shift+2, so it leaves the view alone. "@" and
    // Shift+2 still fit the selection.
    let mut s = state();
    assert!(!type_text(&mut s, "\"", shift));
    assert!(type_text(&mut s, "@", shift));
    assert!(type_text(&mut s, "2", shift));

    // On a US layout Shift+' arrives as a quote on the Quote key and must not fit; on UK and
    // German layouts Shift+2 is a quote on the Digit2 key and must fit.
    let mut rt = runtime_with(state());
    rt.update(|s, _| {
        let mut a = Element::new("rect", 100.0, 100.0);
        a.w = 100.0;
        a.h = 60.0;
        let id = a.id.clone();
        s.store.document.elements = vec![a];
        s.selected = vec![id];
        s.store.document.viewport.zoom = 0.25;
    });
    layout_key(&mut rt, "\"", '\'', rune::PhysicalKeyCode::Quote, shift);
    assert!(near(rt.state.store.document.viewport.zoom, 0.25));
    layout_key(&mut rt, "\"", '2', rune::PhysicalKeyCode::Digit2, shift);
    assert!(!near(rt.state.store.document.viewport.zoom, 0.25));
}

#[test]
fn hotkeys_braces_bring_to_front_and_send_to_back_on_us_layouts() {
    let mut s = state();
    let mut tx = rune::Tx::default();
    let ctrl_shift = Mods {
        cmd: true,
        shift: true,
        ..Default::default()
    };
    let mut a = Element::new("rect", 100.0, 100.0);
    a.w = 80.0;
    a.h = 40.0;
    let mut b = Element::new("rect", 300.0, 200.0);
    b.w = 120.0;
    b.h = 60.0;
    let (id_a, id_b) = (a.id.clone(), b.id.clone());
    s.store.document.elements = vec![a, b];
    s.selected = vec![id_a.clone()];
    assert!(on_key(
        &mut s,
        &KeyEvent {
            key: Key::Command('}'),
            mods: ctrl_shift
        },
        &mut tx
    ));
    assert_eq!(s.store.document.elements.last().unwrap().id, id_a);
    assert!(on_key(
        &mut s,
        &KeyEvent {
            key: Key::Command('{'),
            mods: ctrl_shift
        },
        &mut tx
    ));
    assert_eq!(s.store.document.elements.first().unwrap().id, id_a);
    assert_ne!(s.store.document.elements.first().unwrap().id, id_b);
}

#[test]
fn hotkeys_ctrl_y_redoes_and_ctrl_shift_z_still_does() {
    let mut s = state();
    let mut tx = rune::Tx::default();
    let ctrl = Mods {
        cmd: true,
        ..Default::default()
    };
    let ctrl_shift = Mods {
        cmd: true,
        shift: true,
        ..Default::default()
    };
    s.insert("rect");
    assert_eq!(s.store.document.elements.len(), 1);
    assert!(on_key(
        &mut s,
        &KeyEvent {
            key: Key::Command('z'),
            mods: ctrl
        },
        &mut tx
    ));
    assert!(s.store.document.elements.is_empty());
    assert!(on_key(
        &mut s,
        &KeyEvent {
            key: Key::Command('y'),
            mods: ctrl
        },
        &mut tx
    ));
    assert_eq!(s.store.document.elements.len(), 1);
    assert!(on_key(
        &mut s,
        &KeyEvent {
            key: Key::Command('z'),
            mods: ctrl
        },
        &mut tx
    ));
    assert!(on_key(
        &mut s,
        &KeyEvent {
            key: Key::Command('z'),
            mods: ctrl_shift
        },
        &mut tx
    ));
    assert_eq!(s.store.document.elements.len(), 1);
}

#[test]
fn hotkeys_capital_letters_type_into_the_shapes_search_field() {
    let (s, root) = hotkey_state();
    let mut rt = runtime_with(s);
    rt.update(|s, _| s.open_shapes_panel());
    rt.frame(0.016);
    let [x, y, w, h] = rect_on_screen(&rt, "shapes-search");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.02);
    let scenes0 = rt.state.scenes_layer;
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    for ch in ["S", "X", "G", "U"] {
        rt.key(KeyEvent {
            key: Key::Text(ch.into()),
            mods: shift,
        });
        rt.frame(0.016);
    }
    assert_eq!(rt.state.shapes_panel.query.text, "SXGU");
    assert_eq!(rt.state.popover, Some(Popover::Shapes));
    assert_eq!(rt.state.scenes_layer, scenes0);
    assert!(rt.state.store.document.elements.is_empty());
    assert!(!rt.state.uml.submenu_open);
    let _ = std::fs::remove_dir_all(root);
}
