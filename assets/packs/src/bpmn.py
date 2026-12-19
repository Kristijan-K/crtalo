"""BPMN 2.0 pack: events (generated marker combinations), tasks, gateways, data, artifacts."""

from __future__ import annotations

import math

from packlib import (
    circle,
    dashed_frame_parts,
    fill,
    ink,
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
    ("events", "Events"),
    ("activities", "Activities"),
    ("gateways", "Gateways"),
    ("data", "Data"),
    ("artifacts", "Artifacts"),
]

EVENT_PORTS = ports(
    [("n", (0.5, 0.07)), ("e", (0.93, 0.5)), ("s", (0.5, 0.93)), ("w", (0.07, 0.5))]
)

EVENT_MARKERS = {
    "start": [None, "message", "timer", "error", "escalation", "signal", "conditional", "link", "compensation"],
    "catch": ["message", "timer", "error", "escalation", "signal", "conditional", "link", "compensation"],
    "throw": [None, "message", "escalation", "signal", "link", "compensation"],
    "end": [None, "message", "error", "escalation", "signal", "terminate", "compensation"],
    "boundary": [None, "message", "timer", "error", "escalation", "signal", "conditional", "compensation"],
}

EVENT_TITLES = {
    "start": "Start event",
    "catch": "Intermediate catch event",
    "throw": "Intermediate throw event",
    "end": "End event",
    "boundary": "Boundary event",
}


def polar(cx: float, cy: float, r: float, degrees: float):
    angle = math.radians(degrees)
    return (cx + r * math.cos(angle), cy + r * math.sin(angle))


def marker_parts(name: str | None, filled: bool = False):
    """The inner marker of a BPMN event, drawn inside the event circle."""
    if name is None:
        return []
    lw = 1.25
    if name == "message":
        if filled:
            return [
                ink(rect(0.32, 0.39, 0.68, 0.61)),
                fill(poly([(0.32, 0.39), (0.68, 0.39), (0.5, 0.53)])),
            ]
        return [
            stroke(rect(0.32, 0.39, 0.68, 0.61), width=lw),
            stroke(polyline([(0.32, 0.39), (0.5, 0.53), (0.68, 0.39)]), width=lw),
        ]
    if name == "timer":
        return [
            stroke(circle(0.5, 0.5, 0.17), width=lw),
            stroke(line(0.5, 0.5, 0.5, 0.36), width=lw),
            stroke(line(0.5, 0.5, 0.62, 0.56), width=lw),
        ]
    if name == "error":
        bolt = poly(
            [
                (0.56, 0.3),
                (0.38, 0.51),
                (0.48, 0.51),
                (0.43, 0.7),
                (0.63, 0.47),
                (0.53, 0.47),
            ]
        )
        return [ink(bolt) if filled else stroke(bolt, width=lw)]
    if name == "escalation":
        arrow = poly(
            [
                (0.5, 0.31),
                (0.67, 0.52),
                (0.56, 0.52),
                (0.56, 0.68),
                (0.44, 0.68),
                (0.44, 0.52),
                (0.33, 0.52),
            ]
        )
        return [ink(arrow) if filled else stroke(arrow, width=lw)]
    if name == "signal":
        tri = poly([(0.5, 0.32), (0.68, 0.65), (0.32, 0.65)])
        return [ink(tri) if filled else stroke(tri, width=lw)]
    if name == "conditional":
        return [
            stroke(rect(0.36, 0.34, 0.64, 0.66), width=lw),
            stroke(line(0.4, 0.43, 0.6, 0.43), width=lw),
            stroke(line(0.4, 0.5, 0.6, 0.5), width=lw),
            stroke(line(0.4, 0.57, 0.55, 0.57), width=lw),
        ]
    if name == "link":
        if filled:
            return [
                ink(
                    poly(
                        [
                            (0.31, 0.44),
                            (0.52, 0.44),
                            (0.52, 0.36),
                            (0.7, 0.5),
                            (0.52, 0.64),
                            (0.52, 0.56),
                            (0.31, 0.56),
                        ]
                    )
                )
            ]
        return [
            stroke(
                polyline([(0.32, 0.5), (0.64, 0.5), (0.55, 0.41), (0.64, 0.5), (0.55, 0.59)]),
                width=lw,
            )
        ]
    if name == "compensation":
        if filled:
            return [
                ink(poly([(0.52, 0.34), (0.34, 0.5), (0.52, 0.66)])),
                ink(poly([(0.7, 0.34), (0.52, 0.5), (0.7, 0.66)])),
            ]
        return [
            stroke(polyline([(0.5, 0.36), (0.36, 0.5), (0.5, 0.64)]), width=lw),
            stroke(polyline([(0.68, 0.36), (0.54, 0.5), (0.68, 0.64)]), width=lw),
        ]
    if name == "terminate":
        return [ink(circle(0.5, 0.5, 0.27))]
    raise ValueError(f"unknown BPMN event marker {name!r}")


def event_shape(kind: str, marker: str | None) -> dict:
    title = EVENT_TITLES[kind]
    if kind == "start":
        parts = [outline(circle(0.5, 0.5, 0.43))]
        filled = False
    elif kind == "end":
        parts = [outline(circle(0.5, 0.5, 0.43), width=1.8)]
        filled = False
    else:
        parts = [
            outline(circle(0.5, 0.5, 0.43)),
            stroke(circle(0.5, 0.5, 0.34), width=0.8),
        ]
        filled = kind == "throw"
    parts.extend(marker_parts(marker, filled=filled))
    shape_id = kind if marker is None else f"{kind}-{marker}"
    name = title if marker is None else f"{title}: {marker}"
    keywords = ["bpmn", "event"]
    if kind == "start":
        keywords.append("start")
    elif kind == "catch":
        keywords.extend(["intermediate", "catch", "catching"])
    elif kind == "throw":
        keywords.extend(["intermediate", "throw", "throwing"])
    elif kind == "end":
        keywords.extend(["end", "finish"])
    else:
        keywords.extend(["boundary", "interrupting"])
    if marker:
        keywords.append(marker)
        if marker == "timer":
            keywords.extend(["clock", "time", "deadline"])
        elif marker == "message":
            keywords.extend(["envelope", "mail"])
        elif marker == "signal":
            keywords.extend(["broadcast", "triangle"])
        elif marker == "link":
            keywords.extend(["jump", "goto"])
        elif marker == "terminate":
            keywords.extend(["stop", "filled"])
        elif marker == "compensation":
            keywords.extend(["undo", "rewind"])
    return shape(
        shape_id,
        name,
        category="events",
        keywords=keywords,
        size=(50, 50),
        keep_aspect=True,
        parts=parts,
        label_spec=label("below"),
        port_spec=EVENT_PORTS,
    )


def task_shape(shape_id: str, name: str, icon_parts, keywords, *, box=None) -> dict:
    return shape(
        shape_id,
        name,
        category="activities",
        keywords=keywords,
        size=(150, 82),
        parts=[outline(rounded_rect(0, 0, 1, 1, 0.1))] + icon_parts,
        label_spec=label("inside", box or [0.08, 26 / 82, 0.84, 48 / 82]),
        port_spec="box",
    )


def build() -> dict:
    shapes = []

    # --- Events: generated start / catch / throw / end / boundary combinations ---
    for kind in ("start", "catch", "throw", "end", "boundary"):
        for marker in EVENT_MARKERS[kind]:
            shapes.append(event_shape(kind, marker))

    # --- Activities --------------------------------------------------------
    shapes.append(
        task_shape(
            "task",
            "Task",
            [],
            ["task", "activity", "step", "process", "bpmn"],
            box=[0.08, 0.12, 0.84, 0.76],
        )
    )
    shapes.append(
        task_shape(
            "task-user",
            "User task",
            [
                stroke(circle(0.17, 0.2, 0.055), width=0.8),
                stroke("M0.09 0.34 C0.09 0.26 0.25 0.26 0.25 0.34", width=0.8),
            ],
            ["user", "human", "manual", "task", "approval", "bpmn"],
        )
    )
    gear = [stroke(circle(0.17, 0.2, 0.06), width=0.8)]
    for angle in range(0, 360, 45):
        x1, y1 = polar(0.17, 0.2, 0.075, angle)
        x2, y2 = polar(0.17, 0.2, 0.105, angle)
        gear.append(stroke(line(x1, y1, x2, y2), width=0.8))
    shapes.append(
        task_shape(
            "task-service",
            "Service task",
            gear,
            ["service", "automated", "system", "gear", "task", "bpmn"],
        )
    )
    shapes.append(
        task_shape(
            "task-script",
            "Script task",
            [
                stroke(polyline([(0.1, 0.12), (0.21, 0.12), (0.25, 0.16), (0.25, 0.3), (0.1, 0.3)]), width=0.8),
                stroke(polyline([(0.21, 0.12), (0.21, 0.16), (0.25, 0.16)]), width=0.8),
                stroke(line(0.13, 0.21, 0.22, 0.21), width=0.8),
                stroke(line(0.13, 0.26, 0.22, 0.26), width=0.8),
            ],
            ["script", "automated", "code", "task", "bpmn"],
        )
    )
    shapes.append(
        task_shape(
            "task-manual",
            "Manual task",
            [
                stroke(
                    "M0.09 0.31 L0.09 0.21 C0.09 0.18 0.13 0.18 0.13 0.21 L0.13 0.14 "
                    "C0.13 0.11 0.17 0.11 0.17 0.14 L0.17 0.12 C0.17 0.09 0.21 0.09 0.21 0.12 "
                    "L0.21 0.15 C0.21 0.12 0.25 0.12 0.25 0.15 L0.25 0.25 "
                    "C0.25 0.31 0.22 0.34 0.17 0.34 C0.13 0.34 0.11 0.33 0.09 0.31 Z",
                    width=0.8,
                )
            ],
            ["manual", "hand", "offline", "task", "bpmn"],
        )
    )
    shapes.append(
        task_shape(
            "task-send",
            "Send task",
            [
                ink(poly([(0.08, 0.13), (0.26, 0.13), (0.17, 0.22)])),
                stroke(rect(0.08, 0.13, 0.26, 0.29), width=0.8),
                stroke(polyline([(0.08, 0.29), (0.15, 0.23), (0.26, 0.29)]), width=0.8),
            ],
            ["send", "message", "envelope", "task", "bpmn"],
        )
    )
    shapes.append(
        task_shape(
            "task-receive",
            "Receive task",
            [
                stroke(polyline([(0.08, 0.19), (0.17, 0.12), (0.26, 0.19)]), width=0.8),
                stroke(rect(0.08, 0.19, 0.26, 0.31), width=0.8),
                stroke(line(0.08, 0.19, 0.17, 0.25), width=0.8),
                stroke(line(0.26, 0.19, 0.17, 0.25), width=0.8),
            ],
            ["receive", "message", "envelope", "task", "bpmn"],
        )
    )
    shapes.append(
        task_shape(
            "task-business-rule",
            "Business rule task",
            [
                stroke(rect(0.08, 0.12, 0.26, 0.29), width=0.8),
                stroke(line(0.08, 0.18, 0.26, 0.18), width=0.8),
                stroke(line(0.17, 0.18, 0.17, 0.29), width=0.8),
            ],
            ["business rule", "rule", "decision table", "dmn", "task", "bpmn"],
        )
    )
    shapes.append(
        shape(
            "sub-process",
            "Sub-process (collapsed)",
            category="activities",
            keywords=["subprocess", "collapsed", "plus", "activity", "bpmn"],
            size=(150, 82),
            parts=[
                outline(rounded_rect(0, 0, 1, 1, 0.1)),
                stroke(rounded_rect(0.42, 0.63, 0.58, 0.79, 0.02), width=0.8),
                stroke(line(0.5, 0.66, 0.5, 0.76), width=0.8),
                stroke(line(0.45, 0.71, 0.55, 0.71), width=0.8),
            ],
            label_spec=label("inside", [0.08, 0.12, 0.84, 0.44]),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "call-activity",
            "Call activity",
            category="activities",
            keywords=["call", "reusable", "thick", "activity", "bpmn"],
            size=(150, 82),
            parts=[outline(rounded_rect(0, 0, 1, 1, 0.1), width=2.0)],
            label_spec=label("inside", [0.12, 0.2, 0.76, 0.6]),
            port_spec="box",
        )
    )
    shapes.append(
        shape(
            "transaction",
            "Transaction",
            category="activities",
            keywords=["transaction", "double border", "compensation", "activity", "bpmn"],
            size=(150, 82),
            parts=[
                outline(rounded_rect(0, 0, 1, 1, 0.08)),
                stroke(rounded_rect(0.07, 0.07, 0.93, 0.93, 0.05)),
            ],
            label_spec=label("inside", [0.14, 0.2, 0.72, 0.6]),
            port_spec="box",
        )
    )

    # --- Gateways ----------------------------------------------------------
    diamond = poly([(0.5, 0), (1, 0.5), (0.5, 1), (0, 0.5)])
    gateway_markers = {
        "gateway-exclusive": ("Exclusive gateway", ["xor", "decision", "choice", "gateway", "branch"], [
            stroke(line(0.35, 0.35, 0.65, 0.65), width=1.4),
            stroke(line(0.65, 0.35, 0.35, 0.65), width=1.4),
        ]),
        "gateway-parallel": ("Parallel gateway", ["and", "fork", "join", "parallel", "gateway"], [
            stroke(line(0.5, 0.3, 0.5, 0.7), width=1.4),
            stroke(line(0.3, 0.5, 0.7, 0.5), width=1.4),
        ]),
        "gateway-inclusive": ("Inclusive gateway", ["or", "inclusive", "gateway", "branch"], [
            stroke(circle(0.5, 0.5, 0.16), width=1.4),
        ]),
        "gateway-event": ("Event-based gateway", ["event", "race", "event-based", "gateway"], [
            stroke(circle(0.5, 0.5, 0.15), width=1.3),
            stroke(circle(0.5, 0.5, 0.09), width=1.1),
        ]),
        "gateway-complex": ("Complex gateway", ["complex", "star", "gateway", "branch"], [
            stroke(line(0.34, 0.5, 0.66, 0.5), width=1.3),
            stroke(line(0.5, 0.34, 0.5, 0.66), width=1.3),
            stroke(line(0.385, 0.385, 0.615, 0.615), width=1.3),
            stroke(line(0.615, 0.385, 0.385, 0.615), width=1.3),
        ]),
    }
    for sid, (name, keywords, marks) in gateway_markers.items():
        shapes.append(
            shape(
                sid,
                name,
                category="gateways",
                keywords=["bpmn"] + keywords,
                size=(50, 50),
                keep_aspect=True,
                parts=[outline(diamond)] + marks,
                label_spec=label("below"),
                port_spec="box",
            )
        )

    # --- Data --------------------------------------------------------------
    page = poly([(0.14, 0.08), (0.66, 0.08), (0.86, 0.28), (0.86, 0.92), (0.14, 0.92)])
    shapes.append(
        shape(
            "data-object",
            "Data object",
            category="data",
            keywords=["data", "document", "artifact", "page", "bpmn"],
            size=(70, 90),
            keep_aspect=True,
            parts=[
                outline(page),
                stroke(polyline([(0.66, 0.08), (0.66, 0.28), (0.86, 0.28)]), width=0.8),
            ],
            label_spec=label("inside", [0.2, 0.38, 0.6, 0.46]),
            port_spec=ports(
                [("n", (0.4, 0.08)), ("e", (0.86, 0.5)), ("s", (0.5, 0.92)), ("w", (0.14, 0.5))]
            ),
        )
    )
    in_page = poly([(0.22, 0.12), (0.72, 0.12), (0.9, 0.3), (0.9, 0.92), (0.22, 0.92)])
    fold = polyline([(0.72, 0.12), (0.72, 0.3), (0.9, 0.3)])
    shapes.append(
        shape(
            "data-input",
            "Data input",
            category="data",
            keywords=["data input", "input", "parameter", "arrow", "bpmn"],
            size=(80, 90),
            keep_aspect=True,
            parts=[
                outline(in_page),
                stroke(fold, width=0.8),
                stroke(polyline([(0.02, 0.25), (0.2, 0.25), (0.14, 0.19), (0.2, 0.25), (0.14, 0.31)]), width=1.0),
            ],
            label_spec=label("inside", [0.28, 0.42, 0.54, 0.42]),
            port_spec=ports(
                [("n", (0.5, 0.12)), ("e", (0.9, 0.5)), ("s", (0.54, 0.92)), ("w", (0.22, 0.5))]
            ),
        )
    )
    shapes.append(
        shape(
            "data-output",
            "Data output",
            category="data",
            keywords=["data output", "output", "result", "arrow", "bpmn"],
            size=(80, 90),
            keep_aspect=True,
            parts=[
                outline(in_page),
                stroke(fold, width=0.8),
                stroke(polyline([(0.22, 0.25), (0.04, 0.25), (0.1, 0.19), (0.04, 0.25), (0.1, 0.31)]), width=1.0),
            ],
            label_spec=label("inside", [0.28, 0.42, 0.54, 0.42]),
            port_spec=ports(
                [("n", (0.5, 0.12)), ("e", (0.9, 0.5)), ("s", (0.54, 0.92)), ("w", (0.22, 0.5))]
            ),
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
            "data-store",
            "Data store",
            category="data",
            keywords=["data store", "database", "storage", "cylinder", "bpmn"],
            size=(80, 90),
            parts=[
                outline(cylinder),
                stroke("M0 0.14 C0 0.22 0.22 0.28 0.5 0.28 C0.78 0.28 1 0.22 1 0.14", width=0.8),
            ],
            label_spec=label("inside", [0.14, 0.36, 0.72, 0.5]),
            port_spec="box",
        )
    )

    # --- Artifacts ---------------------------------------------------------
    shapes.append(
        shape(
            "group",
            "Group",
            category="artifacts",
            keywords=["group", "frame", "dashed", "box", "artifact", "bpmn"],
            size=(320, 200),
            parts=dashed_frame_parts(0, 0, 1, 1, 0.08),
            label_spec=label("inside", [0.05, 0.05, 0.9, 0.16]),
            port_spec="box",
        )
    )
    bracket = poly(
        [
            (0, 0),
            (0.18, 0),
            (0.18, 0.1),
            (0.08, 0.1),
            (0.08, 0.9),
            (0.18, 0.9),
            (0.18, 1),
            (0, 1),
        ]
    )
    shapes.append(
        shape(
            "text-annotation",
            "Text annotation",
            category="artifacts",
            keywords=["annotation", "comment", "note", "bracket", "text", "bpmn"],
            size=(36, 110),
            parts=[outline(bracket)],
            label_spec=label("right"),
            port_spec="none",
        )
    )

    return pack(
        "bpmn",
        "BPMN 2.0",
        "Events with markers, tasks with type markers, sub-processes, call activities, transactions, gateways, data objects and artifacts.",
        CATEGORIES,
        shapes,
    )
