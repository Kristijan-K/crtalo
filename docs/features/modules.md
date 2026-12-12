# Module split: setup_assistant, timeline, replay

Mechanical separation only (review section 7C). No public API, file format,
or animation behaviour changed: moved code is verbatim except for the
visibility needed to cross the new module boundary (pub(super) on items
that were private, pub use re-exports where an item was already public)
and a short module header per new file.

## Where things went

| Old home | New submodule | Responsibility |
|---|---|---|
| src/setup_assistant.rs | src/setup_assistant/jsonc.rs | Read-only JSONC parsing (parse_jsonc, ParsedJsonc) |
| | src/setup_assistant/file_mode.rs | Platform file facts: file kind, Unix mode bits, privacy label |
| | src/setup_assistant/tests.rs, platform_tests.rs | The former inline cfg(test) modules |
| src/timeline.rs | src/timeline/styles.rs | Text-box measurement and shared Style constructors |
| | src/timeline/colour.rs | #rrggbb mixing/brightness (mix, lighten, luma) |
| | src/timeline/wave.rs | Threads-style sway geometry (wave_offset, sway) |
| | src/timeline/{tests,curve_tests,threads_tests,text_box_tests,milestone_tests}.rs | The former inline test modules |
| src/replay.rs | src/replay/stroke_geometry.rs | Element outlines and timed ink strokes (outline_points, exact_stroke, regions, ...) |
| | src/replay/{tests,timeline_replay_tests,milestone_replay_tests,chart_replay_tests}.rs | The former inline test modules |

The three parents keep the core each: setup inspection/report/token/service
flow, timeline parsing/layout/drawing passes, and replay planning/timing.

## Invariants worth knowing

- Public paths are unchanged: crate::setup_assistant::parse_jsonc,
  crate::setup_assistant::WINDOWS_PROFILE_NOTE, and the public timeline and
  replay functions resolve exactly as before (re-exported with pub use
  where the item was public).
- Encapsulation is not widened: helpers that were private stay private to
  their new module where possible (strip_jsonc_comments, rgb, fnv,
  timed_samples, ...) or become pub(super), visible only to the parent
  module, which use-imports them so parent and test call sites are
  untouched. Nothing became pub(crate).
- timeline::MILESTONE_EXAMPLE stays in src/timeline.rs: it is a cfg(test)
  pub fixture other tests address as crate::timeline::MILESTONE_EXAMPLE.
  Likewise replay::moment / moment_with stay in src/replay.rs.
- None of the three original files (or their tests) used include_str! /
  include_bytes!, so moving tests into sibling files cannot break a
  relative asset path. Re-check with the recipe below before applying the
  same pattern to a file that does.

## Verifying a move is mechanical (diff-review recipe)

1. Baseline: git show main:src/timeline.rs (likewise the other two).
2. For each new file, the moved block should match the removed block in the
   parent diff once whitespace is normalised and the added pub(super)
   prefixes and file headers are discounted; git diff -w on the parent
   shows almost only deletions plus the new mod/use lines.
3. Expect no other parent changes: no call-site edits in the three files,
   and no edits in callers (src/app/, src/canvas_api/, src/install/, ...)
   because public paths did not move.
4. bgrep -n 'include_str|include_bytes' over the three original paths and
   the new sibling directories returns nothing.
5. Tests still live under the same module paths, so filters keep working,
   e.g. cargo test --locked --bin crtalo timeline:: and
   cargo test --locked --bin crtalo replay::.
