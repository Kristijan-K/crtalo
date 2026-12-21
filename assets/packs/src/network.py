"""Tech & Cloud pack: hand-drawn outline icons for devices, services, data, networking and boundaries (MIT)."""

from __future__ import annotations

from packlib import (
    circle,
    dashed_frame_parts,
    ellipse,
    ink,
    label,
    line,
    outline,
    pack,
    poly,
    polyline,
    rounded_rect,
    shape,
    stroke,
)

CATEGORIES = [
    ("devices", "Devices & People"),
    ("compute", "Compute & Services"),
    ("data", "Data & Storage"),
    ("network", "Network & Security"),
]

SIZE = (64, 64)


def icon(shape_id: str, name: str, category: str, keywords, parts) -> dict:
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
    )


def build() -> dict:
    shapes = []

    # --- Devices & People (7) ---------------------------------------------
    shapes.append(
        icon(
            "user",
            "User",
            "devices",
            ["user", "person", "actor", "profile", "account", "client", "customer", "c4"],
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
    shapes.append(
        icon(
            "users",
            "Users",
            "devices",
            ["users", "team", "group", "people", "customers", "members", "org"],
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
            "laptop",
            "Laptop",
            "devices",
            ["laptop", "notebook", "computer", "client", "workstation", "macbook"],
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
            "desktop",
            "Desktop",
            "devices",
            ["desktop", "monitor", "workstation", "pc", "screen", "computer"],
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
            "phone",
            "Phone",
            "devices",
            ["phone", "smartphone", "mobile", "device", "client", "ios", "android"],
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
            "browser-window",
            "Browser",
            "devices",
            ["browser", "window", "web", "frontend", "app", "page", "client", "website"],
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
            "devices",
            ["terminal", "console", "shell", "cli", "command", "prompt", "ssh"],
            [
                outline(rounded_rect(0.04, 0.12, 0.96, 0.88, 0.05)),
                stroke(polyline([(0.2, 0.38), (0.34, 0.5), (0.2, 0.62)]), width=1.1),
                stroke(line(0.42, 0.64, 0.62, 0.64), width=1.1),
            ],
        )
    )

    # --- Compute & Services (6) -------------------------------------------
    shapes.append(
        icon(
            "server",
            "Server",
            "compute",
            ["server", "host", "machine", "compute", "vm", "ec2", "instance", "backend"],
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
            "container",
            "Container",
            "compute",
            ["container", "docker", "pod", "microservice", "ecs", "cloud run", "package"],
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
            "kubernetes-cluster",
            "Cluster",
            "compute",
            ["kubernetes", "k8s", "cluster", "eks", "aks", "gke", "orchestration", "nodes"],
            [
                outline(circle(0.5, 0.5, 0.44)),
                stroke(circle(0.5, 0.22, 0.07), width=0.9),
                stroke(circle(0.26, 0.66, 0.07), width=0.9),
                stroke(circle(0.74, 0.66, 0.07), width=0.9),
                stroke(line(0.5, 0.29, 0.5, 0.44), width=0.8),
                stroke(line(0.31, 0.62, 0.45, 0.55), width=0.8),
                stroke(line(0.69, 0.62, 0.55, 0.55), width=0.8),
                ink(circle(0.5, 0.5, 0.065)),
            ],
        )
    )
    shapes.append(
        icon(
            "function",
            "Function",
            "compute",
            ["function", "serverless", "lambda", "faas", "cloud functions", "worker", "code"],
            [
                outline(rounded_rect(0.1, 0.1, 0.9, 0.9, 0.12)),
                stroke(
                    "M0.4 0.72 L0.44 0.3 C0.45 0.23 0.5 0.2 0.57 0.22 M0.3 0.42 H0.52",
                    width=1.1,
                ),
                stroke("M0.6 0.42 L0.78 0.68 M0.78 0.42 L0.6 0.68", width=1.1),
            ],
        )
    )
    shapes.append(
        icon(
            "api",
            "API",
            "compute",
            ["api", "endpoint", "interface", "rest", "graphql", "json", "gateway", "service"],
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
            "queue",
            "Queue",
            "compute",
            ["queue", "broker", "sqs", "kafka", "pubsub", "service bus", "rabbitmq", "stream", "event"],
            [
                outline(rounded_rect(0.06, 0.28, 0.94, 0.72, 0.1)),
                stroke(line(0.38, 0.28, 0.38, 0.72), width=0.8),
                stroke(line(0.62, 0.28, 0.62, 0.72), width=0.8),
                ink(circle(0.18, 0.5, 0.035)),
            ],
        )
    )

    # --- Data & Storage (4) -----------------------------------------------
    shapes.append(
        icon(
            "database",
            "Database",
            "data",
            ["database", "db", "sql", "postgres", "mysql", "rds", "nosql", "dynamodb", "cylinder"],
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
    bucket = " ".join(
        [
            "M0.14 0.2 L0.86 0.2 L0.76 0.88",
            "Q0.74 0.94 0.68 0.94",
            "L0.32 0.94",
            "Q0.26 0.94 0.24 0.88 Z",
        ]
    )
    shapes.append(
        icon(
            "object-bucket",
            "Bucket",
            "data",
            ["bucket", "object storage", "s3", "blob", "gcs", "cloud storage", "files"],
            [
                outline(bucket),
                stroke("M0.3 0.22 C0.3 0.02 0.7 0.02 0.7 0.22", width=1.0),
                stroke(line(0.18, 0.36, 0.82, 0.36), width=0.7),
            ],
        )
    )
    shapes.append(
        icon(
            "storage",
            "Disk",
            "data",
            ["storage", "disk", "drive", "volume", "ebs", "block storage", "ssd", "nas"],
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
    shapes.append(
        icon(
            "cache",
            "Cache",
            "data",
            ["cache", "redis", "memcached", "memory", "elasticache", "memorystore", "fast"],
            [
                outline(rounded_rect(0.1, 0.14, 0.9, 0.86, 0.1)),
                stroke(
                    poly(
                        [(0.56, 0.2), (0.36, 0.54), (0.5, 0.54), (0.44, 0.8), (0.66, 0.46), (0.52, 0.46)]
                    ),
                    width=1.0,
                ),
            ],
        )
    )

    # --- Network & Security (7) -------------------------------------------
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
            ["cloud", "aws", "azure", "gcp", "saas", "external", "wan"],
            [outline(cloud_path)],
        )
    )
    shapes.append(
        icon(
            "internet-globe",
            "Internet",
            "network",
            ["internet", "globe", "web", "world", "cdn", "dns", "public", "global"],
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
            "router",
            "Router",
            "network",
            ["router", "gateway", "routing", "network", "edge", "vpn", "nat"],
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
            "load-balancer",
            "Load balancer",
            "network",
            ["load balancer", "lb", "proxy", "distribution", "traffic", "alb", "elb", "ingress", "nginx"],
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
            "firewall",
            "Firewall",
            "network",
            ["firewall", "wall", "brick", "security", "filter", "waf", "shield"],
            [
                outline(poly([(0.05, 0.1), (0.95, 0.1), (0.95, 0.9), (0.05, 0.9)])),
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
            "lock",
            "Auth / Lock",
            "network",
            ["lock", "padlock", "auth", "iam", "security", "secrets", "kms", "tls", "oauth"],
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
        shape(
            "boundary",
            "Boundary",
            category="network",
            keywords=["boundary", "vpc", "subnet", "region", "zone", "namespace", "group", "frame", "c4"],
            size=(320, 200),
            parts=dashed_frame_parts(0, 0, 1, 1, 0.04),
            label_spec=label("inside", [0.06, 0.06, 0.88, 0.18]),
            port_spec="box",
        )
    )

    return pack(
        "network",
        "Tech & Cloud",
        "Curated hand-drawn icons for devices, services, data, networking and system boundaries.",
        CATEGORIES,
        shapes,
    )
