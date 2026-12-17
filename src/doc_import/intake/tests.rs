//! Intake tests (F05): one accepted copy, budget and cancel refusals, changed-during-read and
//! link-swap detection, and private cleanup. Hostile archive content is F06's corpus, not here.

use super::*;
use crate::doc_import::budget::{Limits, Resource};
use crate::doc_import::types::Format;
use std::fs;
use std::path::PathBuf;

fn folder(name: &str) -> PathBuf {
    let root = crate::test_folders::visible_root(&format!("doc-import-intake-{name}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn stage(name: &str) -> Arc<PrivateDir> {
    let base = folder(&format!("stage-{name}"));
    Arc::new(PrivateDir::create_under(&base, "job").unwrap())
}

fn zip_bytes(extra: usize) -> Vec<u8> {
    let mut bytes = b"PK\x03\x04".to_vec();
    bytes.extend(std::iter::repeat_n(b'z', extra));
    bytes
}

fn under(root: &std::path::Path, name: &str) -> Authority {
    Authority::Under {
        root: root.to_path_buf(),
        requested: root.join(name),
    }
}

#[test]
fn an_accepted_pptx_is_copied_hashed_and_readable_from_its_private_copy() {
    let root = folder("accept");
    let bytes = zip_bytes(300);
    fs::write(root.join("deck.pptx"), &bytes).unwrap();
    let dir = stage("accept");
    let budget = Arc::new(Budget::default());
    let acquired = acquire(
        &under(&root, "deck.pptx"),
        &dir,
        &budget,
        BlobId(7),
        &CancelFlag::new(),
    )
    .unwrap();
    assert_eq!(acquired.snapshot.kind, Format::Pptx);
    assert_eq!(acquired.snapshot.size, bytes.len() as u64);
    assert_eq!(acquired.snapshot.name, "deck.pptx");
    assert_eq!(acquired.snapshot.id, SourceId::of(&bytes));
    assert_eq!(acquired.blob.len(BlobId(7)).unwrap(), bytes.len() as u64);
    let mut head = [0u8; 4];
    assert_eq!(acquired.blob.read_at(BlobId(7), 0, &mut head).unwrap(), 4);
    assert_eq!(&head, b"PK\x03\x04");
    let mut past = [0u8; 4];
    assert_eq!(
        acquired
            .blob
            .read_at(BlobId(7), bytes.len() as u64, &mut past)
            .unwrap(),
        0,
        "a read past the end returns zero bytes"
    );
    assert!(
        acquired.blob.len(BlobId(8)).is_err(),
        "other blobs are refused"
    );
    assert_eq!(budget.used(Resource::Queued), bytes.len() as u64);
}

#[test]
fn a_pdf_is_accepted_when_it_carries_its_signature_and_end_marker() {
    let root = folder("pdf");
    fs::write(root.join("page.pdf"), b"%PDF-1.7\n1 0 obj\n%%EOF\n").unwrap();
    let dir = stage("pdf");
    let acquired = acquire(
        &under(&root, "page.pdf"),
        &dir,
        &Arc::new(Budget::default()),
        BlobId(1),
        &CancelFlag::new(),
    )
    .unwrap();
    assert_eq!(acquired.snapshot.kind, Format::Pdf);
}

#[test]
fn bytes_that_disagree_with_the_extension_are_malformed() {
    let root = folder("mismatch");
    fs::write(root.join("fake.pptx"), b"%PDF-1.4 but not a package").unwrap();
    let result = acquire(
        &under(&root, "fake.pptx"),
        &stage("mismatch"),
        &Arc::new(Budget::default()),
        BlobId(1),
        &CancelFlag::new(),
    );
    assert!(
        matches!(result, Err(Fault::Malformed(_))),
        "{:?}",
        result.as_ref().map(|_| ())
    );
}

#[test]
fn an_oversize_file_is_refused_with_the_limit_it_reached() {
    let root = folder("oversize");
    fs::write(root.join("big.pptx"), zip_bytes(500)).unwrap();
    let budget = Arc::new(Budget::new(Limits {
        snapshot_file: 100,
        ..Limits::default()
    }));
    let Err(Fault::Budget(text)) = acquire(
        &under(&root, "big.pptx"),
        &stage("oversize"),
        &budget,
        BlobId(1),
        &CancelFlag::new(),
    ) else {
        panic!("an oversize file must hit the budget");
    };
    assert!(text.contains("limit of 100"), "{text}");
    assert_eq!(
        budget.used(Resource::Queued),
        0,
        "a refusal charges nothing"
    );
}

#[test]
fn cancellation_before_or_during_the_copy_leaves_no_accepted_copy() {
    let root = folder("cancel");
    fs::write(root.join("deck.pptx"), zip_bytes(200 * 1024)).unwrap();
    let cancelled = CancelFlag::new();
    cancelled.cancel();
    let result = acquire(
        &under(&root, "deck.pptx"),
        &stage("cancel-first"),
        &Arc::new(Budget::default()),
        BlobId(1),
        &cancelled,
    );
    assert!(matches!(result, Err(Fault::Cancelled)));

    let flag = CancelFlag::new();
    let trigger = flag.clone();
    let budget = Arc::new(Budget::default());
    let result = acquire_with(
        &under(&root, "deck.pptx"),
        &stage("cancel-mid"),
        &budget,
        BlobId(1),
        &flag,
        &mut |_| trigger.cancel(),
    );
    assert!(matches!(result, Err(Fault::Cancelled)));
    assert_eq!(budget.used(Resource::Queued), 0);
}

/// A file that grows while it is copied no longer matches the bytes that were hashed.
#[test]
fn a_source_that_grows_during_the_copy_is_stale_not_partial() {
    let root = folder("grows");
    let path = root.join("deck.pptx");
    fs::write(&path, zip_bytes(200 * 1024)).unwrap();
    let target = path.clone();
    let mut appended = false;
    let result = acquire_with(
        &under(&root, "deck.pptx"),
        &stage("grows"),
        &Arc::new(Budget::default()),
        BlobId(1),
        &CancelFlag::new(),
        &mut |_| {
            if !appended {
                appended = true;
                let mut file = fs::OpenOptions::new().append(true).open(&target).unwrap();
                use std::io::Write;
                file.write_all(b"more").unwrap();
            }
        },
    );
    assert!(
        matches!(result, Err(Fault::Stale(_))),
        "{:?}",
        result.as_ref().map(|_| ())
    );
}

/// The path is swapped for a link to another file after the open: the copy is refused, and the
/// link's target is never read as the source.
#[cfg(unix)]
#[test]
fn a_path_swapped_for_a_link_during_the_copy_is_stale() {
    let root = folder("swap");
    let path = root.join("deck.pptx");
    fs::write(&path, zip_bytes(200 * 1024)).unwrap();
    let decoy = root.join("decoy.pptx");
    fs::write(&decoy, zip_bytes(10)).unwrap();
    let target = path.clone();
    let mut swapped = false;
    let result = acquire_with(
        &under(&root, "deck.pptx"),
        &stage("swap"),
        &Arc::new(Budget::default()),
        BlobId(1),
        &CancelFlag::new(),
        &mut |_| {
            if !swapped {
                swapped = true;
                fs::remove_file(&target).unwrap();
                std::os::unix::fs::symlink(&decoy, &target).unwrap();
            }
        },
    );
    assert!(
        matches!(result, Err(Fault::Stale(_))),
        "{:?}",
        result.as_ref().map(|_| ())
    );
}

#[test]
fn the_queued_budget_returns_when_the_last_copy_is_dropped() {
    let root = folder("queued");
    fs::write(root.join("deck.pptx"), zip_bytes(64)).unwrap();
    let budget = Arc::new(Budget::default());
    let dir = stage("queued");
    let path = dir.path().to_path_buf();
    let acquired = acquire(
        &under(&root, "deck.pptx"),
        &dir,
        &budget,
        BlobId(1),
        &CancelFlag::new(),
    )
    .unwrap();
    assert!(budget.used(Resource::Queued) > 0);
    drop(acquired);
    drop(dir);
    assert_eq!(budget.used(Resource::Queued), 0);
    assert!(
        !path.exists(),
        "the private copy is removed with its directory"
    );
}

#[test]
fn the_queued_limit_refuses_a_second_copy_before_reading_more() {
    let root = folder("queued-limit");
    fs::write(root.join("a.pptx"), zip_bytes(40)).unwrap();
    fs::write(root.join("b.pptx"), zip_bytes(40)).unwrap();
    let budget = Arc::new(Budget::new(Limits {
        snapshot_queued: 80,
        ..Limits::default()
    }));
    let first = acquire(
        &under(&root, "a.pptx"),
        &stage("queued-limit-a"),
        &budget,
        BlobId(1),
        &CancelFlag::new(),
    )
    .unwrap();
    assert_eq!(first.snapshot.size, 44);
    let Err(Fault::Budget(text)) = acquire(
        &under(&root, "b.pptx"),
        &stage("queued-limit-b"),
        &budget,
        BlobId(2),
        &CancelFlag::new(),
    ) else {
        panic!("queued bytes over the limit must be refused");
    };
    assert!(text.contains("limit of 80"), "{text}");
    assert_eq!(budget.used(Resource::Queued), 44);
    drop(first);
    assert_eq!(budget.used(Resource::Queued), 0);
    let again = acquire(
        &under(&root, "b.pptx"),
        &stage("queued-limit-c"),
        &budget,
        BlobId(2),
        &CancelFlag::new(),
    );
    assert!(again.is_ok());
}
