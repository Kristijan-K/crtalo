# Inspector repair example and example authorship fixes

This branch merges the deterministic quality inspector (feat/r9-quality,
see quality.md: the read-only inspect tool and blocking findings at
finish) into the consolidated foundation, and adds the reserved
inspector-repair skill example plus fixes for defects the inspector
reported in existing examples. No new tool, menu, command-palette entry or
keyboard shortcut is introduced; the MCP calls below are the whole surface.

## The inspector-repair example

skills/crtalo/examples/inspector-repair.json is a complete, runnable
sequence (registered in src/canvas_api/skill.rs, row in
skills/crtalo/examples/README.md, entry in bench/expectations.json,
reference bench/references/inspector-repair.png):

1. `crtalo.open` (diagram, $folder) and `canvas.shapes`: a three-step launch
   plan whose middle box (step2, box [280, 120], font 24) is too short
   for its four-line label, so the last line is genuinely cut off.
2. get_state with ids [step2] reads the stored box back, then look
   shows the cut line.
3. inspect with codes [text_clipped] reports one blocking text_clipped
   finding for step2 (3 of 4 lines shown, needed_height 133) whose fix
   is a ready revise call: replace [{id: step2, box: [280, 133]}].
4. revise applies that suggested fix verbatim and nothing else.
5. A second, unfiltered inspect is clean (summary total/blocking/
   warning/info all 0), then look, finish (finished, no warnings)
   and a PNG export.

Bench assertions pin every step: the first finding's code, severity, ids,
line counts, needed height and fix box; the clean second summary; and
finish finished with empty warnings.

## Existing examples corrected (inspector-flagged authorship)

- presentation-five-slides: s2_card1_t/s2_card2_t sat at x810 on the
  dark first slide; they now sit at x2210 over their stat cards on slide 2
  (the card headings the numbers 3.2 days / 18 percent belong to).
- login-wireframe: the ui_card had no label, so it kept the editor's
  default Card word centred in the card, buried under the Password
  input (blocking label_overlap, and finish refused). The card now
  carries an explicit empty label.
- sales-chart (and, found by the same scan, timeline-milestones):
  the mark-bound pin note used the default pin red #e03131 at 4.3:1 on
  the chart/timeline background. Both examples now give the pin
  color #c92a2a (about 5.2:1, still clearly red), fixing the
  low_contrast finding at authorship instead of weakening the check.
- orders-erd: the four tables occupied only the top-left half of the
  page (about 50% coverage). They are spread across the page (about 70%
  coverage, 320x140 boxes) so relationships stay straight/elbowed and the
  field added by the diagram call has room.
- script-restyle-existing: its brief names greys and the restyle
  intentionally replaces every one, so finish now explicitly accepts
  missing_colour on purpose (accept: [missing_colour], asserted in
  bench) instead of returning an unfinished finish.

Reference PNGs for every changed render were regenerated with
bench/run.py examples --only <name> --update-references and eyeballed.

## Validating

    python3 bench/run.py validate
    python3 bench/run.py examples --binary $PWD/target/debug/crtalo --skip-video

--binary matters: the harness otherwise uses the crtalo on PATH (the
installed service), not the build under test. Bench must_finish requires
the last successful finish call's result to have finished == true (an
RPC-clean finished:false fails; a corrected, retried finish passes), and
the repaired examples also assert finished == true (and empty warnings
where clean) per example; verify the same in examples-summary.json
meta.warnings and that each
stored drawing/export landed under its project folder's
.crtalo/drawings/ (exports in export/).

## Limitations

- The example's revise height (133) is the inspector's own suggested
  height for this exact renderer/font metrics; if text measurement
  changes, the first-inspect assertions fail first, naming the new value.
- Advisory inspector findings that are intentional in other examples
  (dense auto-layout crossings, info-level spacing) are unchanged; only
  blocking findings and the listed low-contrast/coverage defects were
  corrected here.
