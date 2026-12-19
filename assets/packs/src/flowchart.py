"""Flowchart pack: standard ISO / IBM flowcharting shapes, drawn for Crtalo (MIT)."""

from __future__ import annotations

from packlib import (
    arc,
    circle,
    document_path,
    ellipse,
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
    ink,
    fill,
)

CATEGORIES = [
    ("process", "Process"),
    ("data", "Data"),
    ("documents", "Documents"),
    ("storage", "Storage"),
    ("flow", "Flow"),
    ("annotation", "Annotation"),
]

BOX = [0.06, 0.06, 0.88, 0.88]


def build() -> dict:
    shapes = []

    # --- Process -----------------------------------------------------------
    shapes.append(
        shape(
            "process",
            "Process",
            category="process",
            keywords=["step", "action", "task", "box", "activity"],
            size=(160, 80),
            parts=[outline(rect(0, 0, 1, 1))],
            label_spec=label("inside", [0.06, 0.08, 0.88, 0.84]),
        )
    )
    shapes.append(
        shape(
            "alternate-process",
            "Alternate process",
            category="process",
            keywords=["rounded", "step", "action", "task", "subroutine"],
            size=(160, 80),
            parts=[outline(rounded_rect(0, 0, 1, 1, 0.18))],
            label_spec=label("inside", [0.08, 0.12, 0.84, 0.76]),
        )
    )
    shapes.append(
        shape(
            "decision",
            "Decision",
            category="process",
            keywords=["branch", "if", "condition", "choice", "diamond"],
            size=(140, 90),
            parts=[outline(poly([(0.5, 0), (1, 0.5), (0.5, 1), (0, 0.5)]))],
            label_spec=label("inside", [0.24, 0.28, 0.52, 0.44]),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "terminator",
            "Terminator",
            category="process",
            keywords=["start", "end", "oval", "pill", "terminal", "stop"],
            size=(140, 60),
            parts=[outline(rounded_rect(0, 0, 1, 1, 0.5))],
            label_spec=label("inside", [0.17, 0.24, 0.66, 0.52]),
        )
    )

    # --- Data --------------------------------------------------------------
    shapes.append(
        shape(
            "data",
            "Data",
            category="data",
            keywords=["input", "output", "parallelogram", "io", "information"],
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
            "manual-input",
            "Manual input",
            category="data",
            keywords=["keyboard", "entry", "slanted", "input"],
            size=(160, 80),
            parts=[outline(poly([(0, 0.26), (1, 0), (1, 1), (0, 1)]))],
            label_spec=label("inside", [0.08, 0.36, 0.84, 0.56]),
            port_spec=ports(
                [("n", (0.5, 0.13)), ("e", (1, 0.55)), ("s", (0.5, 1)), ("w", (0, 0.65))]
            ),
        )
    )
    shapes.append(
        shape(
            "manual-operation",
            "Manual operation",
            category="process",
            keywords=["manual", "trapezoid", "operation", "hand"],
            size=(160, 80),
            parts=[outline(poly([(0, 0), (1, 0), (0.82, 1), (0.18, 1)]))],
            label_spec=label("inside", [0.22, 0.16, 0.56, 0.64]),
            port_spec=ports(
                [("n", (0.5, 0)), ("e", (0.91, 0.5)), ("s", (0.5, 1)), ("w", (0.09, 0.5))]
            ),
        )
    )
    shapes.append(
        shape(
            "preparation",
            "Preparation",
            category="process",
            keywords=["hexagon", "setup", "initialization", "prepare"],
            size=(150, 80),
            parts=[outline(poly([(0.2, 0), (0.8, 0), (1, 0.5), (0.8, 1), (0.2, 1), (0, 0.5)]))],
            label_spec=label("inside", [0.2, 0.15, 0.6, 0.7]),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "delay",
            "Delay",
            category="process",
            keywords=["wait", "pause", "d shape", "delay"],
            size=(150, 80),
            parts=[
                outline(
                    " ".join(
                        [
                            "M0 0 L0.5 0",
                            "C0.78 0 1 0.22 1 0.5",
                            "C1 0.78 0.78 1 0.5 1",
                            "L0 1 Z",
                        ]
                    )
                )
            ],
            label_spec=label("inside", [0.08, 0.14, 0.62, 0.72]),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "display",
            "Display",
            category="data",
            keywords=["screen", "show", "output", "monitor", "display"],
            size=(160, 80),
            parts=[
                outline(
                    " ".join(
                        [
                            "M0.26 0 L1 0 L1 1 L0.26 1",
                            "C0.1 1 0.04 0.78 0.04 0.5",
                            "C0.04 0.22 0.1 0 0.26 0 Z",
                        ]
                    )
                )
            ],
            label_spec=label("inside", [0.2, 0.16, 0.72, 0.68]),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "card",
            "Card",
            category="data",
            keywords=["punch card", "deck", "input", "card"],
            size=(150, 80),
            parts=[outline(poly([(0, 0.18), (0.18, 0), (1, 0), (1, 1), (0, 1)]))],
            label_spec=label("inside", [0.1, 0.24, 0.82, 0.66]),
            port_spec=ports(
                [("n", (0.5, 0)), ("e", (1, 0.5)), ("s", (0.5, 1)), ("w", (0, 0.6))]
            ),
        )
    )

    # --- Documents ---------------------------------------------------------
    shapes.append(
        shape(
            "document",
            "Document",
            category="documents",
            keywords=["paper", "report", "file", "document", "printout"],
            size=(150, 90),
            parts=[outline(document_path(0, 0, 1, 1))],
            label_spec=label("inside", [0.08, 0.1, 0.84, 0.62]),
            port_spec=ports(
                [("n", (0.5, 0)), ("e", (1, 0.42)), ("s", (0.5, 0.9)), ("w", (0, 0.42))]
            ),
        )
    )
    shapes.append(
        shape(
            "multi-document",
            "Multi-document",
            category="documents",
            keywords=["documents", "reports", "stack", "pages", "files"],
            size=(160, 100),
            parts=[
                outline(
                    " ".join(
                        [
                            document_path(0.16, 0.0, 0.84, 0.78),
                            document_path(0.08, 0.08, 0.84, 0.78),
                            document_path(0.0, 0.16, 0.84, 0.8),
                        ]
                    )
                )
            ],
            label_spec=label("inside", [0.04, 0.18, 0.72, 0.4]),
            port_spec=ports(
                [("n", (0.58, 0)), ("e", (1, 0.4)), ("s", (0.44, 0.96)), ("w", (0, 0.56))]
            ),
        )
    )
    shapes.append(
        shape(
            "predefined-process",
            "Predefined process",
            category="process",
            keywords=["subroutine", "subprocess", "call", "predefined", "function"],
            size=(160, 80),
            parts=[
                outline(rect(0, 0, 1, 1)),
                stroke(line(0.1, 0, 0.1, 1)),
                stroke(line(0.9, 0, 0.9, 1)),
            ],
            label_spec=label("inside", [0.14, 0.08, 0.72, 0.84]),
        )
    )

    # --- Storage -----------------------------------------------------------
    shapes.append(
        shape(
            "internal-storage",
            "Internal storage",
            category="storage",
            keywords=["memory", "storage", "internal", "register"],
            size=(150, 80),
            parts=[
                outline(rect(0, 0, 1, 1)),
                stroke(line(0.14, 0, 0.14, 1)),
                stroke(line(0, 0.18, 1, 0.18)),
            ],
            label_spec=label("inside", [0.2, 0.26, 0.72, 0.62]),
        )
    )
    shapes.append(
        shape(
            "database",
            "Database",
            category="storage",
            keywords=["storage", "cylinder", "sql", "data", "database"],
            size=(110, 100),
            parts=[
                outline(
                    " ".join(
                        [
                            "M0 0.14",
                            "C0 0.06 0.22 0 0.5 0",
                            "C0.78 0 1 0.06 1 0.14",
                            "L1 0.86",
                            "C1 0.94 0.78 1 0.5 1",
                            "C0.22 1 0 0.94 0 0.86 Z",
                        ]
                    )
                ),
                stroke(" ".join(["M0 0.14", "C0 0.22 0.22 0.28 0.5 0.28", "C0.78 0.28 1 0.22 1 0.14"])),
            ],
            label_spec=label("inside", [0.14, 0.38, 0.72, 0.48]),
        )
    )
    shapes.append(
        shape(
            "direct-data",
            "Direct data (drum)",
            category="storage",
            keywords=["drum", "direct data", "sequential", "storage", "cylinder"],
            size=(140, 80),
            parts=[
                outline(
                    " ".join(
                        [
                            "M0.12 0 L0.88 0",
                            "C0.95 0 1 0.22 1 0.5",
                            "C1 0.78 0.95 1 0.88 1",
                            "L0.12 1",
                            "C0.05 1 0 0.78 0 0.5",
                            "C0 0.22 0.05 0 0.12 0 Z",
                        ]
                    )
                ),
                stroke(
                    " ".join(
                        [
                            "M0.86 0",
                            "C0.8 0 0.76 0.22 0.76 0.5",
                            "C0.76 0.78 0.8 1 0.86 1",
                        ]
                    )
                ),
            ],
            label_spec=label("inside", [0.18, 0.22, 0.56, 0.56]),
        )
    )
    shapes.append(
        shape(
            "stored-data",
            "Stored data",
            category="storage",
            keywords=["stored data", "data store", "barrel", "archive", "storage"],
            size=(150, 80),
            parts=[
                outline(
                    " ".join(
                        [
                            "M0.13 0 L0.87 0",
                            "C1.03 0 1.03 1 0.87 1",
                            "L0.13 1",
                            "C-0.03 1 -0.03 0 0.13 0 Z",
                        ]
                    )
                )
            ],
            label_spec=label("inside", [0.16, 0.2, 0.68, 0.6]),
            port_spec=ports(
                [("n", (0.5, 0)), ("e", (0.99, 0.5)), ("s", (0.5, 1)), ("w", (0.01, 0.5))]
            ),
        )
    )

    # --- Flow and logic ----------------------------------------------------
    shapes.append(
        shape(
            "off-page-connector",
            "Off-page connector",
            category="flow",
            keywords=["connector", "off page", "link", "jump", "pentagon"],
            size=(80, 80),
            keep_aspect=True,
            parts=[outline(poly([(0, 0), (1, 0), (1, 0.62), (0.5, 1), (0, 0.62)]))],
            label_spec=label("inside", [0.16, 0.12, 0.68, 0.46]),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "on-page-connector",
            "On-page connector",
            category="flow",
            keywords=["connector", "on page", "link", "reference", "circle"],
            size=(90, 90),
            keep_aspect=True,
            parts=[outline(circle(0.5, 0.5, 0.5))],
            label_spec=label("below"),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "merge",
            "Merge",
            category="flow",
            keywords=["merge", "combine", "join", "triangle"],
            size=(90, 70),
            parts=[outline(poly([(0, 0), (1, 0), (0.5, 1)]))],
            label_spec=label("below"),
            port_spec=ports(
                [
                    ("n", (0.5, 0)),
                    ("e", (0.75, 0.5)),
                    ("s", (0.5, 1)),
                    ("w", (0.25, 0.5)),
                ]
            ),
        )
    )
    shapes.append(
        shape(
            "extract",
            "Extract",
            category="flow",
            keywords=["extract", "split", "separate", "triangle"],
            size=(90, 70),
            parts=[outline(poly([(0.5, 0), (1, 1), (0, 1)]))],
            label_spec=label("below"),
            port_spec=ports(
                [
                    ("n", (0.5, 0)),
                    ("e", (0.75, 0.5)),
                    ("s", (0.5, 1)),
                    ("w", (0.25, 0.5)),
                ]
            ),
        )
    )
    diamond = poly([(0.5, 0), (1, 0.5), (0.5, 1), (0, 0.5)])
    shapes.append(
        shape(
            "sort",
            "Sort",
            category="flow",
            keywords=["sort", "order", "arrange", "diamond"],
            size=(100, 80),
            parts=[outline(diamond), stroke(line(0.2, 0.5, 0.8, 0.5))],
            label_spec=label("below"),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "collate",
            "Collate",
            category="flow",
            keywords=["collate", "combine", "order", "diamond"],
            size=(100, 80),
            parts=[
                outline(diamond),
                stroke(line(0.26, 0.36, 0.74, 0.36)),
                stroke(line(0.26, 0.64, 0.74, 0.64)),
            ],
            label_spec=label("below"),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "summing-junction",
            "Summing junction",
            category="flow",
            keywords=["sum", "junction", "cross", "and", "logic", "circle"],
            size=(70, 70),
            keep_aspect=True,
            parts=[
                outline(circle(0.5, 0.5, 0.5)),
                stroke(line(0.27, 0.27, 0.73, 0.73)),
                stroke(line(0.73, 0.27, 0.27, 0.73)),
            ],
            label_spec=label("below"),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "or",
            "Or",
            category="flow",
            keywords=["or", "junction", "plus", "logic", "circle", "branch"],
            size=(70, 70),
            keep_aspect=True,
            parts=[
                outline(circle(0.5, 0.5, 0.5)),
                stroke(line(0.5, 0.28, 0.5, 0.72)),
                stroke(line(0.28, 0.5, 0.72, 0.5)),
            ],
            label_spec=label("below"),
            port_spec="box",
        )
    )

    # --- Punched tape and comment -----------------------------------------
    tape = " ".join(
        [
            "M0 0.36",
            "C0.18 0.2 0.3 0.5 0.5 0.34",
            "C0.7 0.18 0.82 0.48 1 0.3",
            "L1 0.68",
            "C0.82 0.86 0.7 0.56 0.5 0.72",
            "C0.3 0.88 0.18 0.58 0 0.76 Z",
        ]
    )
    tape_parts = [
        outline(tape),
        ink(circle(0.22, 0.5, 0.035)),
        ink(circle(0.42, 0.51, 0.035)),
        ink(circle(0.62, 0.49, 0.035)),
        ink(circle(0.82, 0.47, 0.035)),
    ]
    shapes.append(
        shape(
            "punched-tape",
            "Punched tape",
            category="storage",
            keywords=["tape", "punched", "ribbon", "storage", "paper"],
            size=(170, 70),
            parts=tape_parts,
            label_spec=label("below"),
            port_spec=ports(
                [
                    ("n", (0.5, 0.34)),
                    ("e", (1, 0.5)),
                    ("s", (0.5, 0.72)),
                    ("w", (0, 0.56)),
                ]
            ),
        )
    )
    shapes.append(
        shape(
            "comment",
            "Comment",
            category="annotation",
            keywords=["annotation", "comment", "note", "memo", "remark"],
            size=(160, 90),
            parts=[
                outline(poly([(0, 0), (0.78, 0), (1, 0.22), (1, 1), (0, 1)])),
                stroke(polyline([(0.78, 0), (0.78, 0.22), (1, 0.22)], closed=False)),
            ],
            label_spec=label("inside", [0.07, 0.3, 0.66, 0.6]),
            port_spec="box",
        )
    )

    return pack(
        "flowchart",
        "Flowchart",
        "Standard flowchart shapes: processes, decisions, data, documents, storage, connectors and logic junctions.",
        CATEGORIES,
        shapes,
    )
