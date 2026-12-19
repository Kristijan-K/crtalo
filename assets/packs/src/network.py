"""Network pack: line-icon devices, infrastructure, security and software shapes (MIT)."""

from __future__ import annotations

from packlib import (
    arc,
    circle,
    ellipse,
    ink,
    label,
    line,
    outline,
    pack,
    poly,
    polyline,
    rect,
    rounded_rect,
    shape,
    stroke,
)

CATEGORIES = [
    ("devices", "Devices"),
    ("network", "Network"),
    ("infrastructure", "Infrastructure"),
    ("security", "Security"),
    ("people", "People"),
    ("software", "Software"),
]

SIZE = (64, 64)


def icon(shape_id: str, name: str, category: str, keywords, parts, *, style_spec=None) -> dict:
    return shape(
        shape_id,
        name,
        category=category,
        keywords=keywords,
        size=SIZE,
        keep_aspect=True,
        parts=parts,
        label_spec=label("below"),
        port_spec="box",
        style_spec=style_spec,
    )


def build() -> dict:
    shapes = []

    # --- Devices -----------------------------------------------------------
    shapes.append(
        icon(
            "server",
            "Server",
            "devices",
            ["server", "host", "machine", "compute", "vm", "instance"],
            [
                outline(
                    " ".join(
                        [
                            rounded_rect(0.08, 0.06, 0.92, 0.44, 0.06),
                            rounded_rect(0.08, 0.56, 0.92, 0.94, 0.06),
                        ]
                    )
                ),
                stroke(line(0.2, 0.25, 0.62, 0.25), width=0.8),
                ink(circle(0.78, 0.25, 0.032)),
                stroke(line(0.2, 0.75, 0.62, 0.75), width=0.8),
                ink(circle(0.78, 0.75, 0.032)),
            ],
        )
    )
    shapes.append(
        icon(
            "rack",
            "Rack",
            "devices",
            ["rack", "cabinet", "datacenter", "server rack", "host"],
            [
                outline(rounded_rect(0.24, 0.02, 0.76, 0.98, 0.05)),
                stroke(line(0.3, 0.26, 0.7, 0.26), width=0.8),
                stroke(line(0.3, 0.5, 0.7, 0.5), width=0.8),
                stroke(line(0.3, 0.74, 0.7, 0.74), width=0.8),
                stroke(line(0.32, 0.15, 0.54, 0.15), width=0.7),
                stroke(line(0.32, 0.39, 0.54, 0.39), width=0.7),
                stroke(line(0.32, 0.63, 0.54, 0.63), width=0.7),
                stroke(line(0.32, 0.87, 0.54, 0.87), width=0.7),
                ink(circle(0.66, 0.15, 0.025)),
                ink(circle(0.66, 0.39, 0.025)),
                ink(circle(0.66, 0.63, 0.025)),
                ink(circle(0.66, 0.87, 0.025)),
            ],
        )
    )
    shapes.append(
        icon(
            "desktop",
            "Desktop computer",
            "devices",
            ["desktop", "monitor", "workstation", "pc", "screen"],
            [
                outline(rounded_rect(0.06, 0.06, 0.94, 0.7, 0.05)),
                stroke(line(0.46, 0.7, 0.46, 0.84), width=0.9),
                stroke(line(0.54, 0.7, 0.54, 0.84), width=0.9),
                stroke(rounded_rect(0.26, 0.84, 0.74, 0.93, 0.03), width=0.9),
                ink(circle(0.82, 0.62, 0.02)),
            ],
        )
    )
    shapes.append(
        icon(
            "laptop",
            "Laptop",
            "devices",
            ["laptop", "notebook", "computer", "client", "workstation"],
            [
                outline(
                    " ".join(
                        [
                            rounded_rect(0.16, 0.06, 0.84, 0.66, 0.04),
                            poly([(0.06, 0.72), (0.94, 0.72), (1, 0.9), (0, 0.9)]),
                        ]
                    )
                ),
                stroke(line(0.16, 0.81, 0.84, 0.81), width=0.7),
            ],
        )
    )
    shapes.append(
        icon(
            "phone",
            "Phone",
            "devices",
            ["phone", "smartphone", "mobile", "device", "client"],
            [
                outline(rounded_rect(0.3, 0.04, 0.7, 0.96, 0.08)),
                stroke(line(0.44, 0.14, 0.56, 0.14), width=0.7),
                stroke(line(0.32, 0.78, 0.68, 0.78), width=0.7),
                ink(circle(0.5, 0.87, 0.025)),
            ],
        )
    )
    shapes.append(
        icon(
            "tablet",
            "Tablet",
            "devices",
            ["tablet", "ipad", "device", "mobile", "touch"],
            [
                outline(rounded_rect(0.16, 0.08, 0.84, 0.92, 0.06)),
                stroke(line(0.42, 0.15, 0.58, 0.15), width=0.7),
                ink(circle(0.5, 0.84, 0.025)),
            ],
        )
    )
    shapes.append(
        icon(
            "printer",
            "Printer",
            "devices",
            ["printer", "print", "output", "office", "peripheral"],
            [
                outline(
                    " ".join(
                        [
                            rounded_rect(0.1, 0.32, 0.9, 0.8, 0.05),
                            rect(0.26, 0.06, 0.74, 0.34),
                        ]
                    )
                ),
                stroke("M0.28 0.72 L0.28 0.94 L0.72 0.94 L0.72 0.72", width=0.8),
                stroke(line(0.36, 0.15, 0.64, 0.15), width=0.7),
                stroke(line(0.36, 0.23, 0.58, 0.23), width=0.7),
                ink(circle(0.79, 0.68, 0.025)),
            ],
        )
    )

    # --- Network -----------------------------------------------------------
    shapes.append(
        icon(
            "router",
            "Router",
            "network",
            ["router", "gateway", "routing", "network", "edge"],
            [
                outline(rounded_rect(0.08, 0.44, 0.92, 0.78, 0.14)),
                stroke(line(0.26, 0.44, 0.18, 0.14), width=1.0),
                stroke(line(0.74, 0.44, 0.82, 0.14), width=1.0),
                ink(circle(0.18, 0.14, 0.025)),
                ink(circle(0.82, 0.14, 0.025)),
                stroke(
                    polyline(
                        [(0.28, 0.6), (0.58, 0.6), (0.5, 0.53), (0.58, 0.6), (0.5, 0.67)],
                    ),
                    width=0.8,
                ),
                stroke(
                    polyline(
                        [(0.72, 0.68), (0.42, 0.68), (0.5, 0.61), (0.42, 0.68), (0.5, 0.75)],
                    ),
                    width=0.8,
                ),
            ],
        )
    )
    shapes.append(
        icon(
            "switch",
            "Switch",
            "network",
            ["switch", "ports", "lan", "network", "ethernet"],
            [
                outline(rounded_rect(0.04, 0.3, 0.96, 0.7, 0.04)),
                stroke(
                    polyline([(0.24, 0.43), (0.76, 0.43), (0.68, 0.37), (0.76, 0.43), (0.68, 0.49)]),
                    width=0.8,
                ),
                ink(circle(0.22, 0.58, 0.018)),
                ink(circle(0.34, 0.58, 0.018)),
                ink(circle(0.46, 0.58, 0.018)),
                ink(circle(0.58, 0.58, 0.018)),
                ink(circle(0.7, 0.58, 0.018)),
                ink(circle(0.82, 0.58, 0.018)),
            ],
        )
    )
    shapes.append(
        icon(
            "firewall",
            "Firewall",
            "security",
            ["firewall", "wall", "brick", "security", "filter", "waf"],
            [
                outline(rect(0.05, 0.1, 0.95, 0.9)),
                stroke(line(0.05, 0.37, 0.95, 0.37), width=0.8),
                stroke(line(0.05, 0.63, 0.95, 0.63), width=0.8),
                stroke(line(0.35, 0.1, 0.35, 0.37), width=0.8),
                stroke(line(0.65, 0.1, 0.65, 0.37), width=0.8),
                stroke(line(0.22, 0.37, 0.22, 0.63), width=0.8),
                stroke(line(0.5, 0.37, 0.5, 0.63), width=0.8),
                stroke(line(0.78, 0.37, 0.78, 0.63), width=0.8),
                stroke(line(0.35, 0.63, 0.35, 0.9), width=0.8),
                stroke(line(0.65, 0.63, 0.65, 0.9), width=0.8),
            ],
        )
    )
    shapes.append(
        icon(
            "load-balancer",
            "Load balancer",
            "network",
            ["load balancer", "lb", "proxy", "distribution", "traffic", "alb", "elb"],
            [
                outline(
                    " ".join(
                        [
                            rounded_rect(0.36, 0.6, 0.64, 0.9, 0.05),
                            rounded_rect(0.06, 0.06, 0.28, 0.3, 0.04),
                            rounded_rect(0.39, 0.06, 0.61, 0.3, 0.04),
                            rounded_rect(0.72, 0.06, 0.94, 0.3, 0.04),
                        ]
                    )
                ),
                stroke(polyline([(0.5, 0.6), (0.17, 0.3)], closed=False), width=0.9),
                stroke(line(0.5, 0.6, 0.5, 0.3), width=0.9),
                stroke(polyline([(0.5, 0.6), (0.83, 0.3)], closed=False), width=0.9),
            ],
        )
    )
    shapes.append(
        icon(
            "wireless-ap",
            "Wireless access point",
            "network",
            ["wireless", "wifi", "access point", "ap", "radio", "antenna"],
            [
                outline(rounded_rect(0.3, 0.74, 0.7, 0.92, 0.04)),
                ink(circle(0.5, 0.83, 0.035)),
                stroke(arc(0.5, 0.8, 0.16, 0.16, 210, 330), width=0.9),
                stroke(arc(0.5, 0.8, 0.28, 0.28, 210, 330), width=0.9),
                stroke(arc(0.5, 0.8, 0.4, 0.4, 210, 330), width=0.9),
            ],
        )
    )
    cloud_path = " ".join(
        [
            "M0.22 0.84",
            "C0.09 0.84 0 0.75 0 0.63",
            "C0 0.52 0.08 0.43 0.19 0.41",
            "C0.22 0.24 0.36 0.12 0.53 0.12",
            "C0.7 0.12 0.84 0.23 0.88 0.39",
            "C0.96 0.42 1 0.49 1 0.57",
            "C1 0.71 0.9 0.84 0.76 0.84 Z",
        ]
    )
    shapes.append(
        icon(
            "cloud",
            "Cloud",
            "network",
            ["cloud", "internet", "saas", "external", "wan"],
            [outline(cloud_path)],
        )
    )
    shapes.append(
        icon(
            "internet-globe",
            "Internet globe",
            "network",
            ["internet", "globe", "web", "world", "wan", "dns"],
            [
                outline(circle(0.5, 0.5, 0.45)),
                stroke(ellipse(0.5, 0.5, 0.2, 0.45), width=0.8),
                stroke(ellipse(0.5, 0.5, 0.45, 0.18), width=0.8),
                stroke(line(0.05, 0.5, 0.95, 0.5), width=0.8),
            ],
        )
    )
    shapes.append(
        icon(
            "database",
            "Database",
            "infrastructure",
            ["database", "db", "sql", "storage", "cylinder", "server"],
            [
                outline(
                    " ".join(
                        [
                            "M0.1 0.18",
                            "C0.1 0.1 0.28 0.05 0.5 0.05",
                            "C0.72 0.05 0.9 0.1 0.9 0.18",
                            "L0.9 0.82",
                            "C0.9 0.9 0.72 0.95 0.5 0.95",
                            "C0.28 0.95 0.1 0.9 0.1 0.82 Z",
                        ]
                    )
                ),
                stroke(
                    "M0.1 0.18 C0.1 0.26 0.28 0.31 0.5 0.31 C0.72 0.31 0.9 0.26 0.9 0.18",
                    width=0.8,
                ),
            ],
        )
    )
    shapes.append(
        icon(
            "storage",
            "Storage",
            "infrastructure",
            ["storage", "disk", "drive", "nas", "volume", "array"],
            [
                outline(rounded_rect(0.06, 0.2, 0.94, 0.8, 0.06)),
                stroke(circle(0.36, 0.5, 0.17), width=0.8),
                stroke(circle(0.36, 0.5, 0.045), width=0.7),
                stroke(line(0.36, 0.5, 0.72, 0.34), width=0.9),
                stroke(circle(0.74, 0.34, 0.04), width=0.8),
                ink(circle(0.82, 0.68, 0.022)),
            ],
        )
    )

    # --- People ------------------------------------------------------------
    shapes.append(
        icon(
            "users",
            "Users",
            "people",
            ["users", "team", "group", "people", "customers", "members"],
            [
                outline(
                    " ".join(
                        [
                            circle(0.5, 0.27, 0.1),
                            "M0.32 0.86 C0.32 0.6 0.68 0.6 0.68 0.86 Z",
                        ]
                    )
                ),
                stroke(circle(0.21, 0.36, 0.07), width=0.9),
                stroke(circle(0.79, 0.36, 0.07), width=0.9),
                stroke("M0.06 0.84 C0.06 0.66 0.27 0.62 0.33 0.75", width=0.9),
                stroke("M0.94 0.84 C0.94 0.66 0.73 0.62 0.67 0.75", width=0.9),
            ],
        )
    )
    shapes.append(
        icon(
            "user",
            "User",
            "people",
            ["user", "person", "actor", "profile", "account"],
            [
                outline(
                    " ".join(
                        [
                            circle(0.5, 0.27, 0.15),
                            "M0.16 0.9 C0.16 0.58 0.36 0.5 0.5 0.5 C0.64 0.5 0.84 0.58 0.84 0.9 Z",
                        ]
                    )
                )
            ],
        )
    )

    # --- Security ----------------------------------------------------------
    shapes.append(
        icon(
            "lock",
            "Lock",
            "security",
            ["lock", "padlock", "secure", "security", "encrypted", "https"],
            [
                outline(rounded_rect(0.16, 0.42, 0.84, 0.9, 0.08)),
                stroke(
                    polyline(
                        [(0.33, 0.44), (0.33, 0.3), (0.33, 0.24)],
                        closed=False,
                    ),
                    width=1.1,
                ),
                stroke("M0.33 0.3 C0.33 0.12 0.67 0.12 0.67 0.3 L0.67 0.44", width=1.1),
                ink(circle(0.5, 0.61, 0.045)),
                stroke(line(0.5, 0.63, 0.5, 0.74), width=0.9),
            ],
        )
    )
    shapes.append(
        icon(
            "key",
            "Key",
            "security",
            ["key", "access", "secret", "credential", "token", "kms"],
            [
                outline(
                    " ".join([circle(0.28, 0.5, 0.2), circle(0.28, 0.5, 0.1)]),
                    fill_rule="evenodd",
                ),
                stroke("M0.48 0.5 H0.94", width=1.1),
                stroke(line(0.7, 0.5, 0.7, 0.64), width=1.0),
                stroke(line(0.82, 0.5, 0.82, 0.62), width=1.0),
                stroke(line(0.92, 0.5, 0.92, 0.66), width=1.0),
            ],
        )
    )
    shapes.append(
        icon(
            "mail",
            "Mail",
            "software",
            ["mail", "email", "message", "envelope", "smtp", "notification"],
            [
                outline(rounded_rect(0.06, 0.22, 0.94, 0.8, 0.04)),
                stroke(polyline([(0.06, 0.24), (0.5, 0.54), (0.94, 0.24)]), width=0.9),
            ],
        )
    )

    # --- Software ----------------------------------------------------------
    shapes.append(
        icon(
            "api",
            "API",
            "software",
            ["api", "endpoint", "interface", "rest", "json", "gateway"],
            [
                outline(rounded_rect(0.08, 0.16, 0.92, 0.84, 0.08)),
                stroke(
                    "M0.4 0.28 C0.34 0.28 0.34 0.35 0.34 0.42 C0.34 0.47 0.28 0.49 0.28 0.5 "
                    "C0.28 0.51 0.34 0.53 0.34 0.58 C0.34 0.65 0.34 0.72 0.4 0.72",
                    width=1.0,
                ),
                stroke(
                    "M0.6 0.28 C0.66 0.28 0.66 0.35 0.66 0.42 C0.66 0.47 0.72 0.49 0.72 0.5 "
                    "C0.72 0.51 0.66 0.53 0.66 0.58 C0.66 0.65 0.66 0.72 0.6 0.72",
                    width=1.0,
                ),
            ],
        )
    )
    shapes.append(
        icon(
            "browser-window",
            "Browser window",
            "software",
            ["browser", "window", "web", "ui", "page", "client"],
            [
                outline(rounded_rect(0.04, 0.1, 0.96, 0.9, 0.04)),
                stroke(line(0.04, 0.28, 0.96, 0.28), width=0.8),
                ink(circle(0.14, 0.19, 0.02)),
                ink(circle(0.22, 0.19, 0.02)),
                ink(circle(0.3, 0.19, 0.02)),
                stroke(rounded_rect(0.42, 0.14, 0.86, 0.24, 0.04), width=0.7),
                stroke(line(0.16, 0.44, 0.6, 0.44), width=0.7),
                stroke(line(0.16, 0.58, 0.78, 0.58), width=0.7),
                stroke(line(0.16, 0.72, 0.66, 0.72), width=0.7),
            ],
        )
    )
    shapes.append(
        icon(
            "terminal",
            "Terminal",
            "software",
            ["terminal", "console", "shell", "cli", "command", "prompt"],
            [
                outline(rounded_rect(0.04, 0.12, 0.96, 0.88, 0.05)),
                stroke(polyline([(0.2, 0.38), (0.34, 0.5), (0.2, 0.62)]), width=1.1),
                stroke(line(0.42, 0.64, 0.62, 0.64), width=1.1),
            ],
        )
    )
    shapes.append(
        icon(
            "container",
            "Container",
            "software",
            ["container", "docker", "box", "package", "image", "cube"],
            [
                outline(
                    poly([(0.5, 0.08), (0.9, 0.3), (0.9, 0.7), (0.5, 0.92), (0.1, 0.7), (0.1, 0.3)])
                ),
                stroke(polyline([(0.1, 0.3), (0.5, 0.5), (0.9, 0.3)], closed=False), width=0.8),
                stroke(line(0.5, 0.5, 0.5, 0.92), width=0.8),
            ],
        )
    )
    shapes.append(
        icon(
            "vm",
            "Virtual machine",
            "software",
            ["vm", "virtual machine", "hypervisor", "guest", "instance", "compute"],
            [
                outline(rounded_rect(0.08, 0.12, 0.92, 0.88, 0.06)),
                stroke(rounded_rect(0.24, 0.34, 0.76, 0.78, 0.04), width=0.8),
                stroke(line(0.34, 0.48, 0.66, 0.48), width=0.7),
                stroke(line(0.34, 0.6, 0.58, 0.6), width=0.7),
            ],
        )
    )

    return pack(
        "network",
        "Network",
        "Line-icon network devices, infrastructure, people, security and software shapes drawn as vector paths.",
        CATEGORIES,
        shapes,
    )
