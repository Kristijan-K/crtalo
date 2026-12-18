# Presentation settings, scenes and speaker notes

The agent-facing craft guidance for building decks is in
[presentations.md](../../skills/crtalo/presentations.md); the exact `scenes` and
`export` arguments are in [function-reference.md](../../skills/crtalo/function-reference.md) and
[export-and-replay.md](../../skills/crtalo/export-and-replay.md). This page documents the
presentation settings panel, speaker notes and their file format.

## Presentation settings UI

All slide/presentation controls live in one dedicated **Presentation settings** panel:

- **File menu → Presentation settings…** (`menu-presentation-settings`)
- **Scenes panel → Settings** (`scenes-presentation-settings`, next to Present)
- **Scenes panel → Speaker notes** on a scene row (`scene-notes-<n>`) opens it on that slide

The File menu itself is streamlined to document actions (New/Open/Recent/Save/Save as,
Show scenes, Replay drawing, History, Present F5, Presentation settings…, Export).
F5, Replay (Ctrl+R) and the other shortcuts are unchanged.

Stable keys in the panel (`presentation-settings-dialog`, scrolling body
`presentation-settings-scroll`):

| Area | Keys | Effect (each one undo step, saved in the drawing) |
|---|---|---|
| Live preview | `presentation-live-preview`, `presentation-preview-play`, `presentation-motion-play`, `presentation-motion-status`, `presentation-present` | A real miniature of the chosen slide (see below) that repaints after edits; Replay motion plays its transition and intro inline at the saved timings; Preview slide presents from it, Present (F5) from slide 1 |
| Timing | `presentation-slide-time-less/more/reset`, `presentation-slide-time` | Drawing default slide time (Auto = 5 s) |
| Timing | `presentation-auto-advance`, `presentation-loop` | Auto-advance on/off; loop back to slide 1 |
| Presenter bar | `presentation-controls-full/pages/none` | Saved starting bar (Full / Pages / Hidden); H still cycles it live, unsaved |
| Intro | `presentation-intro`, `presentation-intro-duration`, `presentation-intro-speed`, `presentation-intro-pencil` | Draw each slide's elements on entry, target length (1.5/3/6 s), pace (0.5/1/2x), animated pencil |
| This slide | `presentation-selected-transition` | Glide/Cut for the previewed slide |
| Slides list | `presentation-slide-<n>`, `presentation-slide-preview-<n>`, `presentation-slide-up-<n>`, `presentation-slide-down-<n>`, `presentation-slide-present-<n>` | Real miniature thumbnail (`scene-thumb-<id>`), name, transition/time/author/notes summary, reorder, present from here |
| Notes | `presentation-show-notes`, `presentation-notes-input`, `presentation-notes-save`, `presentation-notes-clear` | Saved show-by-default toggle and the per-slide notes editor |
| Close | `presentation-settings-close`, Esc, click outside | Close (scrim) |

Slide miniatures are real renderings, not schematics: each scene's assigned elements are drawn
by the same renderer as the canvas (text, pictures with their redactions, ink, charts,
connectors and cards), fitted to the scene's rectangle with the presentation's own framing, on
the drawing's paper. They are bounded and cached: a miniature rebuilds only when the drawing,
the scene rectangle, the box size, the theme or a picture's decoded state changes, never on
pan, hover or scroll, and a panel of them shares one assignment pass. They update live after
edits and are never saved, painted or exported, and they never show speaker notes (only
assigned elements are drawn, and a scene element itself is never painted).
`presentation-motion-play` (`presentation-motion-status`) replays the previewed slide's actual
transition and intro inline in the live preview box at the saved timings: a glide moves the
framing from the previous slide exactly as presenting does, then the intro draws the slide on
from the same per-slide replay plan a presentation builds (honouring intro length, speed and
pencil); a cut, or a first slide, lands at once and rests briefly. An edit, choosing another
slide or closing the panel stops it. The existing Preview slide button still presents for real.
The Scenes panel rows show the same miniature (`scene-thumb-<id>`), the author (by you / by AI /
imported), and a Speaker notes button.

## Speaker notes

- One notes text per scene/slide, up to 4000 characters. Empty clears it.
- **Private by default.** Notes are stored on the (never painted) scene element. They are
  excluded from slide output and from every export (PNG/SVG/PDF/MP4/GIF) and from replays.
- During a presentation they are shown only when the presenter deliberately turns them on:
  the saved **Show notes on this screen while presenting** default, or for that presentation
  only with **N** (or the HUD **Notes** button, `present-notes-toggle`). Shown notes appear on
  the presenting screen itself, so everyone on that screen — the audience included — can see
  them; the card (`present-notes`) and the panel say so, and N hides it again. The
  per-presentation toggle is never saved. Notes still never enter the slide picture, the
  miniatures, any export or any recording of the slide.
- The presenter HUD keeps every control inside its panel down to narrow windows (900 px wide
  and below): the slide label gives way to the counter first, the controls never overflow.
- Editing notes in the panel (Save notes, or Enter in the field) is one undo step.

## File format and compatibility

- `SceneSettings.notes` (`"notes"`, omitted when absent) and `SlideSettings.show_notes`
  (omitted when false) are new optional fields: older files load with no notes, defaults off.
- Either field in use adds the feature tag **`scene-speaker-notes`** to `requires`, so an older
  Crtalo refuses to edit (and thus cannot silently drop the notes) instead of losing data.
  Viewing/exporting a notes file in an older build still works. This build knows the tag.

## Script (`canvas.scenes`)

```json
{"set": [{"id": "intro", "label": "Opening", "notes": "Welcome, then the agenda"}]}
{"set": [{"id": "intro", "notes": ""}]}            // clear notes
{"slides": {"show_notes": true, "auto_advance": true, "controls": "pages"}}
```

`set[].notes` (aliases `note`, `speaker_notes`) sets/clears a scene's notes; omitting it keeps
them. Listings return `notes` and `author` per scene, and `slides.show_notes`.

## Limitations

- Miniatures render a slide's assigned elements only; content that merely overlaps the scene
  rectangle from outside belongs to another slide (or none) and is not drawn, exactly as the
  slide assignment that drives intros assigns it. At the smallest row size, fine text is of
  course only a texture: judge words in the large live preview or the slide itself.
- The inline motion preview plays one slide's transition and intro; it is not a dress rehearsal
  of the whole deck (Preview slide / Present still do that), and a glide is shown from the
  previous slide, or a landing hold for the first slide and for cuts.
- Notes are plain text (no formatting), shown on the presenting screen only during a live
  presentation, visible to everyone on that screen while shown; they never appear in slide
  pictures, miniatures, exports or recordings of the slide.
- Notes only exist on real `scene` elements; a frames-only drawing presents as before with
  no per-slide notes.
