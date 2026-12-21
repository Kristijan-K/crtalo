"""Flowchart pack: essential flowcharting shapes drawn for Crtalo (MIT)."""

from __future__ import annotations

from packlib import (
    document_path,
    label,
    line,
    outline,
    pack,
    poly,
    polyline,
    ports,
    rect,
    rounded_rect,
    shape,
    stroke,
)

CATEGORIES = [
    ("steps", "Steps"),
    ("data", "Data & Notes"),
]


def build() -> dict:
    shapes = []

    # --- Steps (5) --------------------------------------------------------
    shapes.append(
        shape(
            "process",
            "Process",
            category="steps",
            keywords=["step", "action", "task", "box", "activity", "flowchart"],
            size=(160, 80),
            parts=[outline(rect(0, 0, 1, 1))],
            label_spec=label("inside", [0.06, 0.08, 0.88, 0.84]),
        )
    )
    shapes.append(
        shape(
            "alternate-process",
            "Rounded step",
            category="steps",
            keywords=["rounded", "alternate process", "step", "action", "task", "flowchart"],
            size=(160, 80),
            parts=[outline(rounded_rect(0, 0, 1, 1, 0.18))],
            label_spec=label("inside", [0.08, 0.12, 0.84, 0.76]),
        )
    )
    shapes.append(
        shape(
            "decision",
            "Decision",
            category="steps",
            keywords=["branch", "if", "condition", "choice", "diamond", "flowchart"],
            size=(140, 90),
            parts=[outline(poly([(0.5, 0), (1, 0.5), (0.5, 1), (0, 0.5)]))],
            label_spec=label("inside", [0.24, 0.28, 0.52, 0.44]),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "terminator",
            "Start / End",
            category="steps",
            keywords=["terminator", "start", "end", "oval", "pill", "stop", "flowchart"],
            size=(140, 60),
            parts=[outline(rounded_rect(0, 0, 1, 1, 0.5))],
            label_spec=label("inside", [0.17, 0.24, 0.66, 0.52]),
        )
    )
    shapes.append(
        shape(
            "predefined-process",
            "Subprocess",
            category="steps",
            keywords=["predefined process", "subprocess", "subroutine", "call", "module", "flowchart"],
            size=(160, 80),
            parts=[
                outline(rect(0, 0, 1, 1)),
                stroke(line(0.11, 0, 0.11, 1), width=0.9),
                stroke(line(0.89, 0, 0.89, 1), width=0.9),
            ],
            label_spec=label("inside", [0.16, 0.12, 0.68, 0.76]),
            port_spec="box",
        )
    )

    # --- Data & Notes (5) -------------------------------------------------
    shapes.append(
        shape(
            "data",
            "Data / I/O",
            category="data",
            keywords=["data", "input", "output", "parallelogram", "io", "flowchart"],
            size=(160, 80),
            parts=[outline(poly([(0.18, 0), (1, 0), (0.82, 1), (0, 1)]))],
            label_spec=label("inside", [0.24, 0.16, 0.52, 0.68]),
            port_spec=ports(
                [("n", (0.59, 0)), ("e", (0.91, 0.5)), ("s", (0.41, 1)), ("w", (0.09, 0.5))]
            ),
        )
    )
    shapes.append(
        shape(
            "document",
            "Document",
            category="data",
            keywords=["document", "file", "report", "page", "wave", "flowchart"],
            size=(150, 84),
            parts=[outline(document_path(0, 0, 1, 1))],
            label_spec=label("inside", [0.08, 0.12, 0.84, 0.64]),
            port_spec=ports(
                [("n", (0.5, 0)), ("e", (1, 0.45)), ("s", (0.5, 0.88)), ("w", (0, 0.45))]
            ),
        )
    )
    shapes.append(
        shape(
            "multi-document",
            "Documents",
            category="data",
            keywords=["multi document", "documents", "files", "batch", "reports", "flowchart"],
            size=(160, 92),
            parts=[
                outline(document_path(0, 0.16, 0.82, 0.84)),
                stroke(document_path(0.09, 0.08, 0.82, 0.84), width=0.9),
                stroke(document_path(0.18, 0, 0.82, 0.84), width=0.9),
            ],
            label_spec=label("inside", [0.06, 0.24, 0.7, 0.54]),
            port_spec=ports(
                [("n", (0.5, 0.06)), ("e", (0.96, 0.46)), ("s", (0.42, 0.92)), ("w", (0, 0.56))]
            ),
        )
    )
    cylinder = " ".join(
        [
            "M0 0.16",
            "C0 0.07 0.22 0 0.5 0",
            "C0.78 0 1 0.07 1 0.16",
            "L1 0.84",
            "C1 0.93 0.78 1 0.5 1",
            "C0.22 1 0 0.93 0 0.84 Z",
        ]
    )
    shapes.append(
        shape(
            "database",
            "Database",
            category="data",
            keywords=["database", "cylinder", "db", "storage", "sql", "flowchart"],
            size=(110, 90),
            parts=[
                outline(cylinder),
                stroke("M0 0.16 C0 0.25 0.22 0.32 0.5 0.32 C0.78 0.32 1 0.25 1 0.16", width=0.85),
            ],
            label_spec=label("inside", [0.1, 0.38, 0.8, 0.48]),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "comment",
            "Comment",
            category="data",
            keywords=["comment", "note", "annotation", "callout", "flowchart"],
            size=(160, 84),
            parts=[
                outline(poly([(0, 0), (0.82, 0), (1, 0.22), (1, 1), (0, 1)])),
                stroke(polyline([(0.82, 0), (0.82, 0.22), (1, 0.22)]), width=0.85),
            ],
            label_spec=label("inside", [0.08, 0.14, 0.72, 0.72]),
            port_spec="box",
        )
    )

    return pack(
        "flowchart",
        "Flowchart",
        "Essential flowcharting shapes: steps, decisions, terminators, data, documents and notes.",
        CATEGORIES,
        shapes,
    )
