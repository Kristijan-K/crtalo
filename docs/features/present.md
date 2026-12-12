# Presentation settings, scenes and speaker notes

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
| Live preview | `presentation-live-preview`, `presentation-preview-play`, `presentation-present` | Schematic preview of the chosen slide that repaints as settings change; Preview slide presents from it, Present (F5) from slide 1 |
| Timing | `presentation-slide-time-less/more/reset`, `presentation-slide-time` | Drawing default slide time (Auto = 5 s) |
| Timing | `presentation-auto-advance`, `presentation-loop` | Auto-advance on/off; loop back to slide 1 |
| Presenter bar | `presentation-controls-full/pages/none` | Saved starting bar (Full / Pages / Hidden); H still cycles it live, unsaved |
| Intro | `presentation-intro`, `presentation-intro-duration`, `presentation-intro-speed`, `presentation-intro-pencil` | Draw each slide's elements on entry, target length (1.5/3/6 s), pace (0.5/1/2x), animated pencil |
| This slide | `presentation-selected-transition` | Glide/Cut for the previewed slide |
| Slides list | `presentation-slide-<n>`, `presentation-slide-preview-<n>`, `presentation-slide-up-<n>`, `presentation-slide-down-<n>`, `presentation-slide-present-<n>` | Schematic thumbnail (`scene-thumb-<id>`), name, transition/time/author/notes summary, reorder, present from here |
| Notes | `presentation-show-notes`, `presentation-notes-input`, `presentation-notes-save`, `presentation-notes-clear` | Saved show-by-default toggle and the per-slide notes editor |
| Close | `presentation-settings-close`, Esc, click outside | Close (scrim) |

Scene thumbnails are live schematic previews: the elements assigned to the scene drawn as blocks
scaled into the box. They update with the drawing and are never saved, painted or exported.
The Scenes panel rows show the same thumbnail (`scene-thumb-<id>`), the author (by you / by AI /
imported), and a Speaker notes button.

## Speaker notes

- One notes text per scene/slide, up to 4000 characters. Empty clears it.
- **Private by default.** Notes are stored on the (never painted) scene element. They are
  excluded from slide output and from every export (PNG/SVG/PDF/MP4/GIF) and from replays.
- During a presentation they are shown only when the presenter deliberately turns them on:
  the saved **Show notes while presenting** default, or for that presentation only with
  **N** (or the HUD **Notes** button, `present-notes-toggle`). The card (`present-notes`) sits
  on the presenter's screen; N hides it again. The per-presentation toggle is never saved.
- Editing notes in the panel (Save notes, or Enter in the field) is one undo step.

## File format and compatibility

- `SceneSettings.notes` (`"notes"`, omitted when absent) and `SlideSettings.show_notes`
  (omitted when false) are new optional fields: older files load with no notes, defaults off.
- Either field in use adds the feature tag **`scene-speaker-notes`** to `requires`, so an older
  Crtalo refuses to edit (and thus cannot silently drop the notes) instead of losing data.
  Viewing/exporting a notes file in an older build still works. This build knows the tag.

## MCP (`scenes` tool)

```json
{"set": [{"id": "intro", "label": "Opening", "notes": "Welcome, then the agenda"}]}
{"set": [{"id": "intro", "notes": ""}]}            // clear notes
{"slides": {"show_notes": true, "auto_advance": true, "controls": "pages"}}
```

`set[].notes` (aliases `note`, `speaker_notes`) sets/clears a scene's notes; omitting it keeps
them. Listings return `notes` and `author` per scene, and `slides.show_notes`.

## Limitations

- Thumbnails are schematics of assigned-element bounds, not rasterised slide pictures.
- Notes are plain text (no formatting), shown on the presenter's screen only during a live
  presentation; they never appear in exports or recordings of the slide.
- Notes only exist on real `scene` elements; a frames-only drawing presents as before with
  no per-slide notes.
