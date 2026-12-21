"""Process (BPMN) pack: curated BPMN 2.0 events, tasks, gateways and data object (MIT)."""

from __future__ import annotations

import math

from packlib import (
    circle,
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
]

EVENT_PORTS = ports(
    [("n", (0.5, 0.07)), ("e", (0.93, 0.5)), ("s", (0.5, 0.93)), ("w", (0.07, 0.5))]
)


def polar(cx: float, cy: float, r: float, degrees: float):
    angle = math.radians(degrees)
    return (cx + r * math.cos(angle), cy + r * math.sin(angle))


def event_shape(shape_id: str, name: str, keywords, parts) -> dict:
    return shape(
        shape_id,
        name,
        category="events",
        keywords=["bpmn", "event"] + keywords,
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

    # --- Events (5) -------------------------------------------------------
    shapes.append(
        event_shape(
            "start",
            "Start event",
            ["start", "begin", "trigger"],
            [outline(circle(0.5, 0.5, 0.43))],
        )
    )
    shapes.append(
        event_shape(
            "start-message",
            "Message event",
            ["start", "message", "envelope", "mail"],
            [
                outline(circle(0.5, 0.5, 0.43)),
                stroke(rect(0.32, 0.39, 0.68, 0.61), width=1.15),
                stroke(polyline([(0.32, 0.39), (0.5, 0.53), (0.68, 0.39)]), width=1.15),
            ],
        )
    )
    shapes.append(
        event_shape(
            "start-timer",
            "Timer event",
            ["start", "timer", "clock", "schedule", "cron", "delay"],
            [
                outline(circle(0.5, 0.5, 0.43)),
                stroke(circle(0.5, 0.5, 0.17), width=1.15),
                stroke(line(0.5, 0.5, 0.5, 0.36), width=1.15),
                stroke(line(0.5, 0.5, 0.62, 0.56), width=1.15),
            ],
        )
    )
    shapes.append(
        event_shape(
            "throw",
            "Intermediate event",
            ["intermediate", "throw", "catch", "milestone"],
            [
                outline(circle(0.5, 0.5, 0.43)),
                stroke(circle(0.5, 0.5, 0.34), width=0.8),
            ],
        )
    )
    shapes.append(
        event_shape(
            "end",
            "End event",
            ["end", "finish", "stop", "terminate"],
            [outline(circle(0.5, 0.5, 0.43), width=1.8)],
        )
    )

    # --- Activities (4) ---------------------------------------------------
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
                stroke(circle(0.15, 0.2, 0.05), width=0.85),
                stroke("M0.08 0.33 C0.08 0.26 0.22 0.26 0.22 0.33", width=0.85),
            ],
            ["user", "human", "manual", "task", "approval", "bpmn"],
        )
    )
    gear = [stroke(circle(0.15, 0.2, 0.055), width=0.85)]
    for angle in range(0, 360, 45):
        x1, y1 = polar(0.15, 0.2, 0.07, angle)
        x2, y2 = polar(0.15, 0.2, 0.098, angle)
        gear.append(stroke(line(x1, y1, x2, y2), width=0.85))
    shapes.append(
        task_shape(
            "task-service",
            "Service task",
            gear,
            ["service", "automated", "system", "gear", "task", "bpmn"],
        )
    )
    shapes.append(
        shape(
            "sub-process",
            "Sub-process",
            category="activities",
            keywords=["subprocess", "collapsed", "plus", "activity", "bpmn"],
            size=(150, 82),
            parts=[
                outline(rounded_rect(0, 0, 1, 1, 0.1)),
                stroke(rounded_rect(0.43, 0.66, 0.57, 0.82, 0.02), width=0.8),
                stroke(line(0.5, 0.69, 0.5, 0.79), width=0.8),
                stroke(line(0.46, 0.74, 0.54, 0.74), width=0.8),
            ],
            label_spec=label("inside", [0.08, 0.12, 0.84, 0.48]),
            port_spec="box",
        )
    )

    # --- Gateways (4) -----------------------------------------------------
    diamond = poly([(0.5, 0), (1, 0.5), (0.5, 1), (0, 0.5)])
    gateway_markers = {
        "gateway-exclusive": (
            "Exclusive gateway",
            ["xor", "decision", "choice", "gateway", "branch"],
            [
                stroke(line(0.35, 0.35, 0.65, 0.65), width=1.4),
                stroke(line(0.65, 0.35, 0.35, 0.65), width=1.4),
            ],
        ),
        "gateway-parallel": (
            "Parallel gateway",
            ["and", "fork", "join", "parallel", "gateway"],
            [
                stroke(line(0.5, 0.3, 0.5, 0.7), width=1.4),
                stroke(line(0.3, 0.5, 0.7, 0.5), width=1.4),
            ],
        ),
        "gateway-inclusive": (
            "Inclusive gateway",
            ["or", "inclusive", "gateway", "branch"],
            [
                stroke(circle(0.5, 0.5, 0.16), width=1.4),
            ],
        ),
        "gateway-event": (
            "Event gateway",
            ["event", "race", "event-based", "gateway"],
            [
                stroke(circle(0.5, 0.5, 0.15), width=1.3),
                stroke(circle(0.5, 0.5, 0.09), width=1.1),
            ],
        ),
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

    # --- Data (1) ---------------------------------------------------------
    page = poly([(0.14, 0.08), (0.66, 0.08), (0.86, 0.28), (0.86, 0.92), (0.14, 0.92)])
    shapes.append(
        shape(
            "data-object",
            "Data object",
            category="data",
            keywords=["data", "document", "artifact", "page", "bpmn"],
            size=(74, 92),
            parts=[
                outline(page),
                stroke(polyline([(0.66, 0.08), (0.66, 0.28), (0.86, 0.28)]), width=0.8),
            ],
            label_spec=label("inside", [0.18, 0.36, 0.64, 0.48]),
            port_spec=ports(
                [("n", (0.4, 0.08)), ("e", (0.86, 0.5)), ("s", (0.5, 0.92)), ("w", (0.14, 0.5))]
            ),
        )
    )

    return pack(
        "bpmn",
        "Process",
        "Curated BPMN 2.0 process shapes: start/intermediate/end events, tasks, gateways and data objects.",
        CATEGORIES,
        shapes,
    )
