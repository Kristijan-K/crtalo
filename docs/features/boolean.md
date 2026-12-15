# Boolean shape operations

Combine two or more closed shapes into one editable outline: **Union**, **Intersect**,
**Subtract** and **XOR**. Ellipses, diamonds, rectangles and closed freehand outlines can
take part, including the result of an earlier boolean operation. Holes stay holes and
disjoint pieces stay separate elements.

## Using it

1. Select at least two closed shapes (locked, hidden and open shapes do not count).
2. Choose an operation:
   - Selection bar: under a selection of two or more shapes, a second row offers
     **Union / Intersect / Subtract / XOR** buttons. On a narrow window the row hides;
     the other entries still work.
   - Context menu (right-click): *Union shapes*, *Intersect shapes*, *Subtract shapes*,
     *XOR shapes* — shown only when the selection can combine.
   - Keyboard: **Alt+Shift+U** union, **Alt+Shift+I** intersect, **Alt+Shift+S** subtract,
     **Alt+Shift+O** xor.

Operand order matters in two places: the **first selected** shape is the subject — the
shape the others cut away from in Subtract, and the one whose style (stroke, fill, width,
dash, opacity, fill style) and label the result inherits. The result takes the earliest
operand's place in the stacking order and its parent (for example its frame). Everything
is one undo step: the operands are consumed and the result replaces them.

Results that leave nothing (intersecting disjoint shapes, subtracting a shape from
itself) remove the operands and create no element.

## What the result is

One closed freehand element per connected piece, its outline stored as SVG subpaths in
its path data (outer rings and holes), with exact (clean) geometry. It renders,
hit-tests, resizes, flips, exports (PNG, SVG, PDF) and replays like any other closed
freehand, and it can be a boolean operand again. Connectors and pins bound to an operand
are rebound to the result piece they attached to; notes parented to an operand move to
the result. When no result remains, bound connectors detach in place, exactly as on
delete, keeping the endpoint they were drawn at.

Locked shapes are never consumed (a locked selected shape keeps its place and takes no
part), hidden shapes likewise, and the operation is refused atomically — changing
nothing — when an AI job's claim owns the area, the drawing is read-only, or a version
preview is open.

## Programmatic contract

For the command palette and future tool surfaces. In Rust:

    // Whether the current selection can combine (two or more eligible operands).
    state.can_boolean()

    // Combine the selection (selection order; first is the subject).
    state.boolean_selected(BooleanOp::Union)

    // Combine explicit ids in the given order; every id must be an unlocked, visible
    // operand or the call refuses atomically. Returns the result ids (empty when
    // nothing is left). Uses the window's claim and read-only guards.
    state.apply_boolean(BooleanOp::Subtract, &ids)?

    // The pure core, without the window: document in, new document out.
    crate::boolean_ops::apply(&document, &ids, op, &mut new_id)?;  // -> Outcome
    crate::boolean_ops::combine(op, &operands);                    // geometry only
    crate::boolean_ops::region_of(&document, element)?;            // one operand's rings
    crate::boolean_ops::is_operand(element);                       // eligibility check
    BooleanOp::parse("xor");  // "union" | "intersect" | "subtract" | "xor"

Command::Boolean(op) through AppState::run/can is the same entry point the menus
and shortcuts use. Over MCP the same operations are the `boolean` field of
`canvas.revise({boolean: [{op, ids}]})` in a script (see [projectapi.md](projectapi.md));
the first id is the subject, as in the editor.

## Limitations

- Curves are flattened (0.1 world-unit tolerance for shape outlines), so an ellipse
  result is a fine polygon, measurably the same shape but no longer a parametric ellipse.
- Only rect, ellipse, diamond and closed freehand participate. Containers (frames,
  lanes), text, tables, charts, images, UI components and connectors are refused with a
  reason naming the element.
- The result is always clean/exact: a hand-drawn subject's wobble is not carried over.
- Only the subject's label survives, on the first result piece.
- A result piece with more than 64 rings (outer boundary plus holes) is refused before
  applying, with every operand left unchanged and a message saying why: the fill engine
  shared by the canvas and the vector exports handles at most 64 rings per shape and
  would draw a more complex piece wrongly. Split the operation into smaller steps (for
  example subtract in two passes, or keep the pieces as separate elements).
