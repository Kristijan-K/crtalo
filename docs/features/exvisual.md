# Example visual fixes (exvisual)

Follow-up fixes to four shipped examples after reviewing their rendered
references, plus the bench mechanism that feeds them a real picture.
The user-facing contract stays in `docs/features/examples.md`; this page
records the fixture staging and the per-example changes.

## `$image` in the bench replay

- An expectations (or fixture) entry may declare `image`: a plain `.png`
  file name under `bench/fixtures/`. The runner copies it into the
  scratch run root as the `$image` placeholder (`_stage_example_image`);
  without a declaration it generates the tiny block picture the
  annotate examples were measured against. Validation rejects anything
  that is not a plain `.png` file name existing under `bench/fixtures/`
  with PNG bytes. No example or expectation carries a private path;
  the absolute scratch path exists only inside the run.
- `screenshot-pins-callouts` declares `app-screenshot.png`: a real
  Crtalo app window (1120x700, `--scale 1`) staged offscreen by
  `bench/fixtures/stage-app-screenshot.py` from a scratch "Orders
  pipeline" drawing served by an isolated bench service. The service
  stops before the `--snap`, so no editing banner, user file, account
  or window appears. Re-stage after app UI changes, then re-measure:
  the example's pin centres and callout fractions are measured from
  this fixture (API box corner 0.527,0.314; DB rim 0.527,0.593; toolbar
  0.397,0.060; Crtalo pill 0.036,0.046; zoom Fit 0.168,0.951 of the
  picture box). For a user's own screenshot, keep the grid `look` in
  the example and re-measure the same features from its box.

## Example changes

- `screenshot-pins-callouts`: pins now sit in empty corners of the
  staged API/DB boxes (staged labels stay readable, notes fall in empty
  canvas); callouts name the Crtalo/File pill, floating toolbar and
  zoom pill. Assertions pin the image kind and the new notes.
- `timeline-milestones`: no drawing-wide milestone (its axis label,
  arrow label, callout and note box repeated one remote-work year).
  The pin sits on an unlabelled `@lead` milestone so its note carries
  the label and covers no timeline text; `canvas.timeline_edit` promotes
  2027 first-book event to a meaningful third milestone, called out
  afterwards (its Club-lane label sits left of the diamond).
- `script-restyle-existing`: Worker and Cache DB are connected
  (queue -> worker `jobs`, worker -> cache `cache reads`); the script
  also restyles the Queue layer (violet) instead of leaving it grey.
- `dashboard-linked-charts`: tighter 1500x950 page (no dead corner),
  larger title/subtitle/KPI text, bar chart without value labels, and
  the callout arrow bound to the Q4 bar and to a note box hand-placed
  in the clear band under the KPI cards, landing exactly on the bar top.

## Limitations

- Reference PNGs for these examples regenerate with
  `bench/run.py examples --only <name> --update-references` (eyeball
  first). The screenshot fractions are only valid for the staged
  fixture's layout; a different screenshot needs the grid re-measure
  described in the example notes.
- The in-process skill tests feed `$image` a generated picture, so
  pin/callout coordinates there are checked for validity (inside the
  placed picture), not for landing on fixture features; the bench
  assertions and reference render cover the fixture landing.
