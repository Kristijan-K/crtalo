//! Render host tests. Three kinds, labelled in each name:
//! - `protocol_*`: wire format and PNG header checks, no process.
//! - `fake_*`: the host against `/bin/sh` scripts standing in for the helper (crash, timeout,
//!   cancel, malformed or oversized output, refusals). These need Unix.
//! - `poppler_*`: the real helper (this test binary re-run as the helper) driving the real Poppler
//!   tools. Without `pdftocairo`/`pdfinfo` on PATH they report SKIP and assert nothing else.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::protocol::{self, Clip, ErrorBody, FrameError, Request, Response, Target};
use super::{Fault, HelperCommand, RenderHost, RenderRequest, png_dimensions};

const HELPER_ENV: &str = "CRTALO_RENDER_HELPER_TEST";

/// Re-enters this test binary as the helper. Runs only when `HELPER_ENV` is set; a normal test run
/// passes it as a no-op.
#[test]
fn helper_entry() {
    if std::env::var_os(HELPER_ENV).is_none() {
        return;
    }
    std::process::exit(super::helper::helper_main());
}

/// Re-enters this test binary as the confined sandbox canary. Runs only when the canary env is
/// set; a normal test run passes it as a no-op.
#[test]
fn sandbox_canary_entry() {
    if std::env::var_os(super::sandbox::canary::CANARY_TEST_ENV).is_none() {
        return;
    }
    std::process::exit(super::sandbox::canary::canary_main());
}

fn real_helper(extra_envs: &[(&str, &str)]) -> HelperCommand {
    let mut envs = vec![(OsString::from(HELPER_ENV), OsString::from("1"))];
    envs.extend(
        extra_envs
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v))),
    );
    HelperCommand {
        program: std::env::current_exe().expect("test binary path"),
        args: [
            "--exact",
            "doc_import::render_host::tests::helper_entry",
            "--nocapture",
            "--test-threads=1",
        ]
        .iter()
        .map(OsString::from)
        .collect(),
        envs,
    }
}

fn script_helper(script: &str) -> HelperCommand {
    HelperCommand {
        program: PathBuf::from("/bin/sh"),
        args: vec![OsString::from("-c"), OsString::from(script)],
        envs: Vec::new(),
    }
}

/// A fresh directory for one test, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-render-test-{label}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Two pages: 300x200 pt with a red and a blue rectangle; a 200x300 pt page rotated 90 degrees.
fn two_page_pdf() -> Vec<u8> {
    fn stream(content: &[u8]) -> Vec<u8> {
        let mut body = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        body.extend_from_slice(content);
        body.extend_from_slice(b"\nendstream");
        body
    }
    let objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_vec(),
        stream(b"1 0 0 rg 20 20 100 60 re f\n0 0 1 rg 150 100 120 80 re f\n"),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Rotate 90 /Contents 6 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_vec(),
        stream(b"BT /F1 24 Tf 20 140 Td (ROTATED) Tj ET\n"),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn write_pdf(dir: &Path) -> PathBuf {
    let path = dir.join("two-page.pdf");
    std::fs::write(&path, two_page_pdf()).expect("write fixture");
    path
}

fn request<'a>(input: &'a Path, page: u32, long_edge_px: u32) -> RenderRequest<'a> {
    RenderRequest {
        unit: "page-under-test",
        input,
        page,
        target: Target::Thumbnail,
        long_edge_px,
        clip: None,
        transparent: false,
        deadline: Duration::from_secs(60),
    }
}

fn host_with(helper: HelperCommand, root: &Path) -> RenderHost {
    RenderHost::new(helper, root.to_path_buf())
}

fn poppler_present() -> bool {
    ["pdftocairo", "pdfinfo"]
        .iter()
        .all(|tool| std::process::Command::new(tool).arg("-v").output().is_ok())
}

macro_rules! require_poppler {
    () => {
        if !poppler_present() {
            eprintln!("SKIP: pdftocairo/pdfinfo not on PATH; Poppler tests not run");
            return;
        }
    };
}

// ---------- protocol_* : wire format and PNG header, no process ----------

#[test]
fn protocol_request_round_trips_and_rejects_unknown_fields() {
    let request = Request::Render {
        v: protocol::VERSION,
        unit: "u".into(),
        page: 2,
        target: Target::Reference,
        long_edge_px: 800,
        clip: Some(Clip {
            x: 1,
            y: 2,
            w: 3,
            h: 4,
        }),
        transparent: true,
        deadline_ms: 1000,
        input: "/a/b.pdf".into(),
        out: "/a/c.png".into(),
    };
    let line = protocol::encode_request(&request).expect("encode");
    assert_eq!(
        protocol::decode_request(line.trim_ascii_end()).expect("decode"),
        request
    );

    let extra = br#"{"op":"probe","v":1,"surprise":true}"#;
    assert!(protocol::decode_request(extra).is_err());
    let version = br#"{"op":"probe","v":9}"#;
    assert!(
        protocol::decode_request(version)
            .unwrap_err()
            .contains("version")
    );
}

#[test]
fn protocol_frame_tolerates_noise_and_rejects_bad_shapes() {
    let ok = Response::failure("x", "y");
    let frame = protocol::encode_frame(&ok).expect("frame");
    let noisy = format!("Warning: something\n{frame}");
    assert!(protocol::decode_frame(noisy.as_bytes()).is_ok());

    assert_eq!(
        protocol::decode_frame(b"no frame here\n").unwrap_err(),
        FrameError::NoFrame
    );
    let twice = format!("{frame}{frame}");
    assert_eq!(
        protocol::decode_frame(twice.as_bytes()).unwrap_err(),
        FrameError::SeveralFrames
    );
    let bad_json = format!("{}{{not json}}\n", protocol::FRAME_PREFIX);
    assert_eq!(
        protocol::decode_frame(bad_json.as_bytes()).unwrap_err(),
        FrameError::BadJson
    );
    let v2 = format!("{}{{\"v\":2,\"ok\":true}}\n", protocol::FRAME_PREFIX);
    assert_eq!(
        protocol::decode_frame(v2.as_bytes()).unwrap_err(),
        FrameError::BadVersion
    );
}

#[test]
fn protocol_png_header_is_checked_for_signature_and_budget() {
    let mut header = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    header.extend_from_slice(&13u32.to_be_bytes());
    header.extend_from_slice(b"IHDR");
    header.extend_from_slice(&640u32.to_be_bytes());
    header.extend_from_slice(&480u32.to_be_bytes());
    assert_eq!(png_dimensions(&header).expect("dims"), (640, 480));

    let mut not_png = header.clone();
    not_png[1] = b'X';
    assert!(matches!(
        png_dimensions(&not_png),
        Err(Fault::Malformed { .. })
    ));

    let mut huge = header.clone();
    huge[16..20].copy_from_slice(&100_000u32.to_be_bytes());
    assert!(matches!(png_dimensions(&huge), Err(Fault::TooLarge { .. })));

    assert!(matches!(
        png_dimensions(&header[..20]),
        Err(Fault::Malformed { .. })
    ));
}

// ---------- fake_* : host against scripts standing in for the helper ----------

#[test]
fn fake_helper_missing_is_a_capability_result() {
    let host = host_with(
        HelperCommand {
            program: PathBuf::from("/nonexistent/crtalo-render-helper"),
            args: Vec::new(),
            envs: Vec::new(),
        },
        &std::env::temp_dir(),
    );
    let fault = host.probe(None).unwrap_err();
    assert!(matches!(fault, Fault::Unavailable { .. }), "got {fault:?}");
}

#[cfg(unix)]
#[test]
fn fake_crash_is_reported_as_crashed() {
    let scratch = Scratch::new("crash");
    let input = write_pdf(scratch.path());
    let host = host_with(script_helper("kill -9 $$"), scratch.path());
    let fault = host.render(&request(&input, 1, 100), None).unwrap_err();
    assert!(matches!(fault, Fault::Crashed { .. }), "got {fault:?}");
}

#[cfg(unix)]
#[test]
fn fake_nonzero_exit_keeps_stderr_detail() {
    let scratch = Scratch::new("exit");
    let host = host_with(
        script_helper("echo boom-detail >&2; exit 3"),
        scratch.path(),
    );
    match host.probe(None) {
        Err(Fault::Crashed { detail }) => assert!(detail.contains("boom-detail"), "{detail}"),
        other => panic!("expected Crashed, got {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn fake_timeout_kills_the_helper_and_its_children() {
    let scratch = Scratch::new("timeout");
    let input = write_pdf(scratch.path());
    let pid_file = scratch.path().join("child.pid");
    let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
    let host = host_with(script_helper(&script), scratch.path());
    let mut req = request(&input, 1, 100);
    req.deadline = Duration::from_millis(300);

    let started = Instant::now();
    let fault = host.render(&req, None).unwrap_err();
    assert_eq!(fault, Fault::Timeout);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "timeout took {:?}",
        started.elapsed()
    );

    let pid: u32 = std::fs::read_to_string(&pid_file)
        .expect("child pid written")
        .trim()
        .parse()
        .expect("pid");
    assert!(
        process_gone(pid),
        "grandchild {pid} survived the group kill"
    );
}

/// True when the process is absent or a zombie (killed, awaiting reap by its new parent).
#[cfg(unix)]
fn process_gone(pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let state = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit(')')
                    .next()
                    .and_then(|rest| rest.split_whitespace().next().map(str::to_owned))
            });
        match state.as_deref() {
            None | Some("Z") | Some("X") => return true,
            _ if Instant::now() >= deadline => return false,
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

#[cfg(unix)]
#[test]
fn fake_cancel_stops_the_helper() {
    let scratch = Scratch::new("cancel");
    let input = write_pdf(scratch.path());
    let host = host_with(script_helper("sleep 30"), scratch.path());
    let cancel = Arc::new(AtomicBool::new(false));
    let trigger = Arc::clone(&cancel);
    let timer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        trigger.store(true, Ordering::Release);
    });
    let started = Instant::now();
    let fault = host
        .render(&request(&input, 1, 100), Some(&cancel))
        .unwrap_err();
    timer.join().expect("timer");
    assert_eq!(fault, Fault::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[cfg(unix)]
#[test]
fn fake_malformed_stdout_is_rejected() {
    let scratch = Scratch::new("malformed");
    let host = host_with(script_helper("printf 'hello\\n'"), scratch.path());
    assert!(matches!(host.probe(None), Err(Fault::Malformed { .. })));

    let twice = format!(
        "{0}{{\"v\":1,\"ok\":true}}\\n{0}{{\"v\":1,\"ok\":true}}\\n",
        protocol::FRAME_PREFIX
    );
    let host = host_with(script_helper(&format!("printf '{twice}'")), scratch.path());
    assert!(matches!(host.probe(None), Err(Fault::Malformed { .. })));

    let unknown = format!(
        "printf '{}{{\"v\":1,\"ok\":true,\"surprise\":1}}\\n'",
        protocol::FRAME_PREFIX
    );
    let host = host_with(script_helper(&unknown), scratch.path());
    assert!(matches!(host.probe(None), Err(Fault::Malformed { .. })));
}

#[cfg(unix)]
#[test]
fn fake_oversized_stdout_is_cut_off() {
    let scratch = Scratch::new("oversize");
    let host = host_with(script_helper("head -c 400000 /dev/zero"), scratch.path());
    assert!(matches!(host.probe(None), Err(Fault::TooLarge { .. })));
}

#[cfg(unix)]
#[test]
fn fake_refusals_map_to_capability_or_rejection() {
    let scratch = Scratch::new("refusal");
    let missing = format!(
        "printf '%s\\n' '{}{{\"v\":1,\"ok\":false,\"error\":{{\"code\":\"backend_missing\",\"message\":\"pdftocairo absent\"}}}}'",
        protocol::FRAME_PREFIX
    );
    let host = host_with(script_helper(&missing), scratch.path());
    assert!(
        matches!(host.probe(None), Err(Fault::Unavailable { .. })),
        "{:?}",
        host.probe(None)
    );

    let unknown = format!(
        "printf '%s\\n' '{}{{\"v\":1,\"ok\":false,\"error\":{{\"code\":\"page_out_of_range\",\"message\":\"no\"}}}}'",
        protocol::FRAME_PREFIX
    );
    let host = host_with(script_helper(&unknown), scratch.path());
    match host.probe(None) {
        Err(Fault::Rejected { code, .. }) => assert_eq!(code, "page_out_of_range"),
        other => panic!("expected Rejected, got {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn fake_answer_must_echo_the_request() {
    let scratch = Scratch::new("echo");
    let input = write_pdf(scratch.path());
    let answer = format!(
        "printf '%s\\n' '{}{{\"v\":1,\"ok\":true,\"renderer\":\"fake\",\"unit\":\"someone-else\",\"page\":1,\"page_pt\":[300,200],\"scale\":2,\"width\":600,\"height\":400,\"out\":\"/nowhere.png\"}}'",
        protocol::FRAME_PREFIX
    );
    let host = host_with(script_helper(&answer), scratch.path());
    match host.render(&request(&input, 1, 600), None) {
        Err(Fault::Malformed { detail }) => assert!(detail.contains("does not echo"), "{detail}"),
        other => panic!("expected Malformed echo failure, got {other:?}"),
    }
}

#[test]
fn fake_unusable_input_is_refused_before_spawning() {
    let scratch = Scratch::new("input");
    let host = host_with(script_helper("exit 0"), scratch.path());
    let relative = PathBuf::from("relative.pdf");
    assert!(matches!(
        host.render(&request(&relative, 1, 100), None),
        Err(Fault::Rejected { .. })
    ));
    let dir = scratch.path().to_path_buf();
    assert!(matches!(
        host.render(&request(&dir, 1, 100), None),
        Err(Fault::Rejected { .. })
    ));
}

// ---------- sandbox_* : confinement of helper/backend processes ----------

#[test]
fn sandbox_binary_helper_command_uses_the_hidden_arg() {
    let command = super::binary_helper_command().expect("helper command");
    assert_eq!(command.program, crate::process::this_program().unwrap());
    assert_eq!(
        command.args,
        vec![OsString::from(super::helper::HELPER_ARG)]
    );
    assert!(command.envs.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn sandbox_canary_passes_under_real_confinement() {
    use std::os::unix::fs::DirBuilderExt;

    let scratch = Scratch::new("canary-ok");
    let work = scratch.path().join("work");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&work)
        .expect("work dir");
    let invocation = super::sandbox::canary::Invocation {
        program: std::env::current_exe().expect("test binary"),
        args: [
            "--exact",
            "doc_import::render_host::tests::sandbox_canary_entry",
            "--nocapture",
            "--test-threads=1",
        ]
        .iter()
        .map(OsString::from)
        .collect(),
        envs: vec![(
            OsString::from(super::sandbox::canary::CANARY_TEST_ENV),
            OsString::from("1"),
        )],
    };
    super::sandbox::canary::run(&invocation, &work, Duration::from_secs(10))
        .expect("the real sandbox passes its canary");
}

#[cfg(target_os = "linux")]
#[test]
fn sandbox_noop_is_rejected_by_the_canary() {
    let scratch = Scratch::new("noop");
    let input = write_pdf(scratch.path());
    let host = host_with(
        real_helper(&[("CRTALO_TEST_SANDBOX_NOOP", "1")]),
        scratch.path(),
    );
    match host.probe(None) {
        Err(Fault::Unavailable { reason }) => {
            assert!(reason.contains("self-check"), "{reason}");
        }
        other => panic!("expected Unavailable from broken sandbox, got {other:?}"),
    }
    match host.render(&request(&input, 1, 100), None) {
        Err(Fault::Unavailable { reason }) => {
            assert!(reason.contains("self-check"), "{reason}");
        }
        other => panic!("expected Unavailable on render, got {other:?}"),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sandbox_unavailable_fails_closed_for_probe_and_render() {
    let scratch = Scratch::new("sandbox-off");
    let input = write_pdf(scratch.path());
    let host = host_with(
        real_helper(&[("CRTALO_TEST_SANDBOX_UNAVAILABLE", "1")]),
        scratch.path(),
    );
    match host.probe(None) {
        Err(Fault::Unavailable { reason }) => assert!(reason.contains("sandbox"), "{reason}"),
        other => panic!("expected Unavailable, got {other:?}"),
    }
    match host.render(&request(&input, 1, 100), None) {
        Err(Fault::Unavailable { reason }) => assert!(reason.contains("sandbox"), "{reason}"),
        other => panic!("expected Unavailable on render, got {other:?}"),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sandbox_child_gets_scrubbed_env_and_cannot_escape_scratch() {
    use std::os::unix::fs::DirBuilderExt;

    let scratch = Scratch::new("child");
    let work = scratch.path().join("work");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&work)
        .expect("work dir");
    let forbidden = scratch.path().join("forbidden.txt");
    std::fs::write(&forbidden, b"secret").expect("forbidden file");

    let shell = std::fs::canonicalize("/bin/sh").expect("shell path");
    let policy = super::sandbox::tool_policy(&shell, &work, None);
    let confinement = super::sandbox::prepare(&policy).expect("confinement");
    let script = r#"
printf 'HOME=%s\nPATH=%s\nXDG=%s\n' "$HOME" "$PATH" "$XDG_CACHE_HOME"
for name in USER CARGO_HOME CARGO_MANIFEST_DIR; do
  eval "if [ \"\${$name+x}\" = x ]; then echo INHERITED:$name; exit 5; fi"
done
printf allowed > "$1" || exit 6
if read line < "$2"; then echo LEAKED; exit 3; fi
if printf escaped > "$2.escape"; then echo ESCAPED; exit 4; fi
exit 0
"#;
    let spec = super::child::Spec {
        program: shell,
        args: vec![
            OsString::from("-c"),
            OsString::from(script),
            OsString::from("sh"),
            work.join("allowed").into_os_string(),
            forbidden.as_os_str().to_owned(),
        ],
        envs: super::sandbox::confined_env(&work),
        env_clear: true,
        confinement: Some(confinement),
        stdin: Vec::new(),
        deadline: Duration::from_secs(5),
        grace: Duration::from_secs(1),
        max_stdout: 16 * 1024,
        max_stderr: 16 * 1024,
    };
    let output = super::child::run(spec, None).expect("confined shell runs");
    match output.end {
        super::child::End::Exited(exit) if exit.success() => {}
        other => panic!(
            "confined shell failed: {other:?}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!("HOME={}", work.display())),
        "{stdout}"
    );
    assert!(stdout.contains("PATH=/usr/bin:/bin"), "{stdout}");
    assert!(
        stdout.contains(&format!("XDG={}", work.display())),
        "{stdout}"
    );
    assert!(!stdout.contains("INHERITED"), "{stdout}");
    assert!(!stdout.contains("LEAKED"), "{stdout}");
    assert!(!stdout.contains("ESCAPED"), "{stdout}");
    assert_eq!(
        std::fs::read(work.join("allowed")).unwrap_or_else(|e| panic!("allowed write: {e}")),
        b"allowed"
    );
    assert!(!scratch.path().join("forbidden.txt.escape").exists());
}

#[cfg(not(target_os = "linux"))]
#[test]
fn sandbox_unavailable_off_linux_fails_closed() {
    let scratch = Scratch::new("off-linux");
    let host = host_with(real_helper(&[]), scratch.path());
    assert!(matches!(host.probe(None), Err(Fault::Unavailable { .. })));
}

// ---------- poppler_* : the real helper and the real Poppler tools ----------

#[test]
fn poppler_missing_tools_are_an_unavailable_capability() {
    let scratch = Scratch::new("nopath");
    let host = host_with(
        real_helper(&[("PATH", "/nonexistent-crtalo-path")]),
        scratch.path(),
    );
    match host.probe(None) {
        Err(Fault::Unavailable { reason }) => assert!(reason.contains("not installed"), "{reason}"),
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

#[test]
fn poppler_probe_reports_version_and_required_features() {
    require_poppler!();
    let scratch = Scratch::new("probe");
    let host = host_with(real_helper(&[]), scratch.path());
    let renderer = host.probe(None).expect("probe");
    assert!(
        renderer.name.starts_with("poppler pdftocairo "),
        "{}",
        renderer.name
    );
    for feature in [
        "png",
        "singlefile",
        "transparent",
        "resolution",
        "crop",
        "cropbox",
    ] {
        assert!(
            renderer.features.iter().any(|f| f == feature),
            "missing {feature}"
        );
    }
}

#[test]
fn poppler_whole_page_matches_the_declared_transform() {
    require_poppler!();
    let scratch = Scratch::new("whole");
    let input = write_pdf(scratch.path());
    let host = host_with(real_helper(&[]), scratch.path());
    let rendered = host.render(&request(&input, 1, 600), None).expect("render");

    assert_eq!((rendered.width_px, rendered.height_px), (600, 400));
    assert_eq!(rendered.transform, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
    assert_eq!(rendered.unit, "page-under-test");
    assert!(rendered.renderer.starts_with("poppler pdftocairo "));

    let image = image::load_from_memory(&rendered.png)
        .expect("decodes")
        .to_rgba8();
    let at = |x: u32, y: u32| image.get_pixel(x, y).0;
    // Red: PDF x 20..120, y 20..80 -> top-left y 120..180 -> pixels x 40..240, y 240..360.
    assert_eq!(at(100, 300), [255, 0, 0, 255], "inside red rectangle");
    assert_eq!(at(20, 300), [255, 255, 255, 255], "left of red rectangle");
    assert_eq!(at(41, 300)[0], 255);
    assert_ne!(
        at(41, 300),
        [255, 255, 255, 255],
        "first red column near pixel 40"
    );
    assert_eq!(
        at(36, 300),
        [255, 255, 255, 255],
        "red starts near pixel 40, not earlier"
    );
    // Blue: PDF x 150..270, y 100..180 -> top-left y 20..100 -> pixels x 300..540, y 40..200.
    assert_eq!(at(400, 100), [0, 0, 255, 255], "inside blue rectangle");
    assert_eq!(at(400, 300), [255, 255, 255, 255], "below blue rectangle");
    // Opaque white background without -transp.
    assert_eq!(at(0, 0), [255, 255, 255, 255]);
}

#[test]
fn poppler_rotated_page_reports_displayed_size() {
    require_poppler!();
    let scratch = Scratch::new("rotated");
    let input = write_pdf(scratch.path());
    let host = host_with(real_helper(&[]), scratch.path());
    let rendered = host.render(&request(&input, 2, 600), None).expect("render");
    assert_eq!(
        (rendered.width_px, rendered.height_px),
        (600, 400),
        "200x300 with /Rotate 90 shows landscape"
    );
    assert_eq!(rendered.transform[0], 2.0);
}

#[test]
fn poppler_clip_is_exact_and_translates_the_transform() {
    require_poppler!();
    let scratch = Scratch::new("clip");
    let input = write_pdf(scratch.path());
    let host = host_with(real_helper(&[]), scratch.path());
    let mut req = request(&input, 1, 600);
    req.clip = Some(Clip {
        x: 40,
        y: 240,
        w: 200,
        h: 120,
    });
    let rendered = host.render(&req, None).expect("render");
    assert_eq!((rendered.width_px, rendered.height_px), (200, 120));
    assert_eq!(rendered.transform, [2.0, 0.0, 0.0, 2.0, -40.0, -240.0]);
    let image = image::load_from_memory(&rendered.png)
        .expect("decodes")
        .to_rgba8();
    assert_eq!(
        image.get_pixel(100, 60).0,
        [255, 0, 0, 255],
        "clip is inside the red rectangle"
    );
}

#[test]
fn poppler_transparent_background_keeps_alpha() {
    require_poppler!();
    let scratch = Scratch::new("transp");
    let input = write_pdf(scratch.path());
    let host = host_with(real_helper(&[]), scratch.path());
    let mut req = request(&input, 1, 600);
    req.transparent = true;
    let rendered = host.render(&req, None).expect("render");
    let image = image::load_from_memory(&rendered.png)
        .expect("decodes")
        .to_rgba8();
    assert_eq!(image.get_pixel(0, 0).0[3], 0, "background is transparent");
    assert_eq!(
        image.get_pixel(100, 300).0,
        [255, 0, 0, 255],
        "painted content stays opaque"
    );
}

#[test]
fn poppler_refusals_keep_their_codes() {
    require_poppler!();
    let scratch = Scratch::new("refuse");
    let input = write_pdf(scratch.path());
    let host = host_with(real_helper(&[]), scratch.path());

    let code_of = |result: Result<super::Rendered, Fault>| match result {
        Err(Fault::Rejected { code, .. }) => code,
        other => panic!("expected Rejected, got {other:?}"),
    };
    assert_eq!(
        code_of(host.render(&request(&input, 3, 100), None)),
        "page_out_of_range"
    );
    assert_eq!(
        code_of(host.render(&request(&input, 0, 100), None)),
        "page_out_of_range"
    );

    let mut clip = request(&input, 1, 600);
    clip.clip = Some(Clip {
        x: 595,
        y: 0,
        w: 10,
        h: 10,
    }); // 595 + 10 > 600 px raster width
    assert_eq!(code_of(host.render(&clip, None)), "clip_out_of_bounds");

    let mut isolated = request(&input, 1, 600);
    isolated.target = Target::Isolated;
    assert_eq!(code_of(host.render(&isolated, None)), "unsupported_target");

    let too_big = request(&input, 1, 5000);
    assert_eq!(
        code_of(host.render(&too_big, None)),
        "bad_input",
        "long edge above 4096 px"
    );

    let not_pdf = scratch.path().join("not-a-pdf.pdf");
    std::fs::write(&not_pdf, b"this is text, not a PDF\n").expect("write");
    assert_eq!(
        code_of(host.render(&request(&not_pdf, 1, 100), None)),
        "bad_input"
    );
}

#[test]
fn poppler_private_directory_is_removed_after_each_request() {
    require_poppler!();
    let scratch = Scratch::new("private");
    let input = write_pdf(scratch.path());
    let root = scratch.path().join("work");
    std::fs::create_dir(&root).expect("work root");
    let host = host_with(real_helper(&[]), &root);
    host.render(&request(&input, 1, 100), None).expect("render");
    let leftovers: Vec<_> = std::fs::read_dir(&root).expect("read").collect();
    assert!(
        leftovers.is_empty(),
        "private directories left behind: {leftovers:?}"
    );
}

#[test]
fn poppler_parse_pdfinfo_reads_size_rotation_and_count() {
    let text = "Pages:          2\nPage    1 size:  300 x 200 pts\nPage    1 rot:   0\nPage    2 size:  200 x 300 pts\nPage    2 rot:   90\n";
    let info = super::poppler::parse_pdfinfo(text, 2).expect("page 2");
    assert_eq!(
        (info.width_pt, info.height_pt, info.pages),
        (300.0, 200.0, 2)
    );
    assert!(super::poppler::parse_pdfinfo(text, 3).is_err());
}

#[test]
fn poppler_error_body_codes_map_to_faults() {
    let body = |code: &str| ErrorBody {
        code: code.to_owned(),
        message: "m".to_owned(),
    };
    assert!(matches!(
        super::fault_from_error(Some(body("timeout"))),
        Fault::Timeout
    ));
    assert!(matches!(
        super::fault_from_error(Some(body("backend_unusable"))),
        Fault::Unavailable { .. }
    ));
    assert!(matches!(
        super::fault_from_error(None),
        Fault::Malformed { .. }
    ));
    let _ = Response::failure("x", "y");
}
