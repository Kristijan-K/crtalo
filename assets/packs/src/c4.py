"""C4 model pack: people, systems, containers, components and boundaries (MIT)."""

from __future__ import annotations

from packlib import (
    circle,
    dashed_frame_parts,
    dashed_path,
    fill,
    label,
    outline,
    pack,
    rect,
    rounded_rect,
    rounded_rect_points,
    shape,
    stroke,
    style,
)

CATEGORIES = [
    ("people", "People"),
    ("systems", "Systems"),
    ("containers", "Containers"),
    ("components", "Components"),
    ("boundaries", "Boundaries"),
]

TOKENS = {
    "c4-person": "#08427b",
    "c4-person-fill": "#dbe7f3",
    "c4-external": "#686868",
    "c4-external-fill": "#ececec",
    "c4-system": "#1168bd",
    "c4-system-fill": "#dbeafe",
    "c4-container": "#438dd5",
    "c4-container-fill": "#e0f2fe",
    "c4-component": "#85bbf0",
    "c4-component-fill": "#eff6ff",
    "c4-boundary": "#6b7280",
    "c4-boundary-fill": "#f8fafc",
}

PERSON_BOX = [0.32, 0.1, 0.62, 0.8]
CARD_BOX = [0.08, 0.1, 0.84, 0.8]


def person_parts(dashed: bool = False):
    if dashed:
        frame = [
            fill(rounded_rect(0, 0, 1, 1, 0.08)),
            stroke(dashed_path(rounded_rect_points(0, 0, 1, 1, 0.08), on=0.04, off=0.026)),
        ]
    else:
        frame = [outline(rounded_rect(0, 0, 1, 1, 0.08))]
    return frame + [
        stroke(circle(0.17, 0.37, 0.065), width=1.1),
        stroke("M0.075 0.66 C0.075 0.49 0.265 0.49 0.265 0.66", width=1.1),
    ]


def build() -> dict:
    shapes = []

    shapes.append(
        shape(
            "person",
            "Person",
            category="people",
            keywords=["person", "user", "actor", "role", "human"],
            size=(240, 120),
            parts=person_parts(),
            label_spec=label("inside", PERSON_BOX),
            style_spec=style("$c4-person-fill", "$c4-person"),
        )
    )
    shapes.append(
        shape(
            "external-person",
            "External person",
            category="people",
            keywords=["external", "person", "user", "outside", "actor"],
            size=(240, 120),
            parts=person_parts(dashed=True),
            label_spec=label("inside", PERSON_BOX),
            style_spec=style("$c4-external-fill", "$c4-external"),
        )
    )

    shapes.append(
        shape(
            "software-system",
            "Software system",
            category="systems",
            keywords=["system", "software", "application", "service"],
            size=(260, 120),
            parts=[outline(rounded_rect(0, 0, 1, 1, 0.03))],
            label_spec=label("inside", CARD_BOX),
            style_spec=style("$c4-system-fill", "$c4-system"),
        )
    )
    shapes.append(
        shape(
            "external-system",
            "External system",
            category="systems",
            keywords=["external", "system", "third party", "outside", "dependency"],
            size=(260, 120),
            parts=[
                fill(rounded_rect(0, 0, 1, 1, 0.03)),
                stroke(dashed_path(rounded_rect_points(0, 0, 1, 1, 0.03), on=0.04, off=0.026)),
            ],
            label_spec=label("inside", CARD_BOX),
            style_spec=style("$c4-external-fill", "$c4-external"),
        )
    )

    shapes.append(
        shape(
            "container",
            "Container",
            category="containers",
            keywords=["container", "service", "app", "application", "process"],
            size=(240, 110),
            parts=[outline(rounded_rect(0, 0, 1, 1, 0.14))],
            label_spec=label("inside", CARD_BOX),
            style_spec=style("$c4-container-fill", "$c4-container"),
        )
    )
    cylinder = " ".join(
        [
            "M0 0.14",
            "C0 0.06 0.22 0 0.5 0",
            "C0.78 0 1 0.06 1 0.14",
            "L1 0.86",
            "C1 0.94 0.78 1 0.5 1",
            "C0.22 1 0 0.94 0 0.86 Z",
        ]
    )
    shapes.append(
        shape(
            "container-database",
            "Container: database",
            category="containers",
            keywords=["container", "database", "db", "sql", "storage", "cylinder"],
            size=(220, 140),
            parts=[
                outline(cylinder),
                stroke("M0 0.14 C0 0.22 0.22 0.28 0.5 0.28 C0.78 0.28 1 0.22 1 0.14", width=0.8),
            ],
            label_spec=label("inside", [0.12, 0.32, 0.76, 0.52]),
            style_spec=style("$c4-container-fill", "$c4-container"),
        )
    )
    shapes.append(
        shape(
            "container-queue",
            "Container: queue",
            category="containers",
            keywords=["container", "queue", "message queue", "stream", "broker"],
            size=(220, 90),
            parts=[outline(rounded_rect(0, 0, 1, 1, 0.22))],
            label_spec=label("inside", [0.12, 0.16, 0.76, 0.68]),
            style_spec=style("$c4-container-fill", "$c4-container"),
        )
    )

    shapes.append(
        shape(
            "component",
            "Component",
            category="components",
            keywords=["component", "module", "library", "package", "service"],
            size=(260, 110),
            parts=[
                outline(rounded_rect(0.1, 0, 1, 1, 0.06)),
                stroke(rect(0, 0.27, 0.2, 0.41), width=0.8),
                stroke(rect(0, 0.59, 0.2, 0.73), width=0.8),
            ],
            label_spec=label("inside", [0.2, 0.1, 0.72, 0.8]),
            style_spec=style("$c4-component-fill", "$c4-component"),
        )
    )

    shapes.append(
        shape(
            "boundary",
            "Boundary",
            category="boundaries",
            keywords=["boundary", "frame", "dashed", "group", "context", "scope"],
            size=(400, 260),
            parts=dashed_frame_parts(0, 0, 1, 1, 0.06),
            label_spec=label("inside", [0.08, 0.06, 0.84, 0.18]),
            style_spec=style("$c4-boundary-fill", "$c4-boundary"),
        )
    )

    return pack(
        "c4",
        "C4 model",
        "C4 architecture shapes for people, software systems, containers, components and boundaries, with C4 colour tokens.",
        CATEGORIES,
        shapes,
        tokens=TOKENS,
    )
