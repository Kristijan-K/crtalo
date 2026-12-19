"""Cloud pack: generic, vendor-neutral cloud architecture shapes (MIT)."""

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
    rect,
    rounded_rect,
    shape,
    stroke,
)

CATEGORIES = [
    ("compute", "Compute"),
    ("containers", "Containers"),
    ("integration", "Integration"),
    ("storage", "Storage"),
    ("data", "Data"),
    ("networking", "Networking"),
    ("security", "Security"),
    ("operations", "Operations"),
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


def frame(shape_id: str, name: str, keywords, size, label_box, *, width=0.8, dash="dashed") -> dict:
    return shape(
        shape_id,
        name,
        category="networking",
        keywords=keywords,
        size=size,
        parts=dashed_frame_parts(0, 0, 1, 1, 0.04, on=0.045 * width / 0.8, off=0.03 * width / 0.8),
        label_spec=label("inside", label_box),
        port_spec="box",
    )


def build() -> dict:
    shapes = []

    # --- Compute -----------------------------------------------------------
    pins = []
    for x in (0.36, 0.5, 0.64):
        pins.append(stroke(line(x, 0.1, x, 0.22), width=0.9))
        pins.append(stroke(line(x, 0.78, x, 0.9), width=0.9))
    for y in (0.36, 0.5, 0.64):
        pins.append(stroke(line(0.1, y, 0.22, y), width=0.9))
        pins.append(stroke(line(0.78, y, 0.9, y), width=0.9))
    shapes.append(
        icon(
            "compute",
            "Compute",
            "compute",
            ["compute", "vm", "instance", "server", "cpu", "processor"],
            [
                outline(rounded_rect(0.22, 0.22, 0.78, 0.78, 0.06)),
                stroke(rounded_rect(0.36, 0.36, 0.64, 0.64, 0.03), width=0.8),
                *pins,
            ],
        )
    )
    shapes.append(
        icon(
            "function",
            "Function",
            "compute",
            ["function", "faas", "serverless", "lambda", "event", "code"],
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

    # --- Containers --------------------------------------------------------
    shapes.append(
        icon(
            "container-service",
            "Container service",
            "containers",
            ["container", "containers", "service", "orchestration", "ecs", "cloud run"],
            [
                outline(rounded_rect(0.1, 0.14, 0.9, 0.86, 0.1)),
                stroke(
                    poly([(0.5, 0.28), (0.72, 0.4), (0.72, 0.64), (0.5, 0.76), (0.28, 0.64), (0.28, 0.4)]),
                    width=0.8,
                ),
                stroke(polyline([(0.28, 0.4), (0.5, 0.52), (0.72, 0.4)], closed=False), width=0.8),
                stroke(line(0.5, 0.52, 0.5, 0.76), width=0.8),
            ],
        )
    )
    shapes.append(
        icon(
            "kubernetes-cluster",
            "Kubernetes cluster",
            "containers",
            ["kubernetes", "k8s", "cluster", "orchestration", "nodes", "pods"],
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

    # --- Integration -------------------------------------------------------
    shapes.append(
        icon(
            "queue",
            "Queue",
            "integration",
            ["queue", "message queue", "buffer", "broker", "sqs", "service bus", "pubsub"],
            [
                outline(rounded_rect(0.06, 0.28, 0.94, 0.72, 0.1)),
                stroke(line(0.38, 0.28, 0.38, 0.72), width=0.8),
                stroke(line(0.62, 0.28, 0.62, 0.72), width=0.8),
                ink(circle(0.18, 0.5, 0.035)),
            ],
        )
    )
    shapes.append(
        icon(
            "topic-stream",
            "Topic / stream",
            "integration",
            ["topic", "stream", "events", "event bus", "pubsub", "kafka", "sns"],
            [
                outline(rounded_rect(0.08, 0.08, 0.92, 0.92, 0.12)),
                stroke("M0.18 0.34 C0.3 0.26 0.42 0.42 0.54 0.34 C0.66 0.26 0.74 0.34 0.82 0.32", width=0.9),
                stroke("M0.18 0.5 C0.3 0.42 0.42 0.58 0.54 0.5 C0.66 0.42 0.74 0.5 0.82 0.48", width=0.9),
                stroke("M0.18 0.66 C0.3 0.58 0.42 0.74 0.54 0.66 C0.66 0.58 0.74 0.66 0.82 0.64", width=0.9),
                ink(circle(0.82, 0.32, 0.025)),
                ink(circle(0.82, 0.48, 0.025)),
                ink(circle(0.82, 0.64, 0.025)),
            ],
        )
    )

    # --- Storage -----------------------------------------------------------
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
            "Object bucket",
            "storage",
            ["object storage", "bucket", "s3", "blob", "object", "files"],
            [
                outline(bucket),
                stroke("M0.3 0.22 C0.3 0.02 0.7 0.02 0.7 0.22", width=1.0),
                stroke(line(0.18, 0.36, 0.82, 0.36), width=0.7),
            ],
        )
    )
    shapes.append(
        icon(
            "block-storage",
            "Block storage",
            "storage",
            ["block storage", "disk", "volume", "drive", "ebs", "persistent disk"],
            [
                outline(rounded_rect(0.06, 0.22, 0.94, 0.78, 0.06)),
                stroke(circle(0.3, 0.5, 0.16), width=0.8),
                stroke(circle(0.3, 0.5, 0.04), width=0.7),
                stroke(line(0.3, 0.5, 0.72, 0.34), width=0.9),
                stroke(circle(0.74, 0.34, 0.035), width=0.8),
                ink(circle(0.82, 0.66, 0.022)),
            ],
        )
    )
    shapes.append(
        icon(
            "cdn",
            "CDN",
            "networking",
            ["cdn", "content delivery", "edge", "cache", "cloudfront"],
            [
                outline(circle(0.5, 0.5, 0.42)),
                stroke(ellipse(0.5, 0.5, 0.18, 0.42), width=0.8),
                stroke(line(0.08, 0.5, 0.92, 0.5), width=0.8),
                ink(circle(0.5, 0.08, 0.035)),
                ink(circle(0.92, 0.5, 0.035)),
                ink(circle(0.5, 0.92, 0.035)),
                ink(circle(0.08, 0.5, 0.035)),
            ],
        )
    )
    shapes.append(
        icon(
            "dns",
            "DNS",
            "networking",
            ["dns", "domain", "name resolution", "route 53", "records"],
            [
                outline(
                    " ".join(
                        [
                            rounded_rect(0.35, 0.08, 0.65, 0.26, 0.04),
                            rounded_rect(0.06, 0.7, 0.36, 0.88, 0.04),
                            rounded_rect(0.64, 0.7, 0.94, 0.88, 0.04),
                        ]
                    )
                ),
                stroke(
                    "M0.5 0.26 V0.48 M0.21 0.48 H0.79 M0.21 0.48 V0.7 M0.79 0.48 V0.7",
                    width=0.9,
                ),
            ],
        )
    )

    # --- Data --------------------------------------------------------------
    shapes.append(
        icon(
            "api-gateway",
            "API gateway",
            "networking",
            ["api gateway", "gateway", "ingress", "api", "routing", "apigee"],
            [
                outline(
                    poly([(0.5, 0.08), (0.88, 0.3), (0.88, 0.7), (0.5, 0.92), (0.12, 0.7), (0.12, 0.3)])
                ),
                stroke(
                    polyline([(0.24, 0.5), (0.76, 0.5), (0.64, 0.38), (0.76, 0.5), (0.64, 0.62)]),
                    width=1.0,
                ),
            ],
        )
    )
    shapes.append(
        icon(
            "cache",
            "Cache",
            "data",
            ["cache", "redis", "memcached", "memory", "low latency", "elasticache"],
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
    cylinder = " ".join(
        [
            "M0.1 0.18",
            "C0.1 0.1 0.28 0.05 0.5 0.05",
            "C0.72 0.05 0.9 0.1 0.9 0.18",
            "L0.9 0.82",
            "C0.9 0.9 0.72 0.95 0.5 0.95",
            "C0.28 0.95 0.1 0.9 0.1 0.82 Z",
        ]
    )
    rim = "M0.1 0.18 C0.1 0.26 0.28 0.31 0.5 0.31 C0.72 0.31 0.9 0.26 0.9 0.18"
    shapes.append(
        icon(
            "sql-db",
            "SQL database",
            "data",
            ["sql", "relational", "database", "postgres", "mysql", "rds", "cloud sql"],
            [
                outline(cylinder),
                stroke(rim, width=0.8),
                stroke("M0.1 0.5 C0.1 0.58 0.28 0.63 0.5 0.63 C0.72 0.63 0.9 0.58 0.9 0.5", width=0.8),
            ],
        )
    )
    shapes.append(
        icon(
            "nosql-db",
            "NoSQL database",
            "data",
            ["nosql", "document", "key-value", "dynamodb", "firestore", "cosmos db", "mongodb"],
            [
                outline(
                    " ".join(
                        [
                            rounded_rect(0.22, 0.06, 0.9, 0.72, 0.05),
                            rounded_rect(0.12, 0.18, 0.8, 0.84, 0.05),
                            rounded_rect(0.02, 0.3, 0.7, 0.96, 0.05),
                        ]
                    )
                ),
                stroke(line(0.12, 0.5, 0.58, 0.5), width=0.7),
                stroke(line(0.12, 0.62, 0.48, 0.62), width=0.7),
                stroke(line(0.12, 0.74, 0.52, 0.74), width=0.7),
            ],
        )
    )
    shapes.append(
        icon(
            "data-warehouse",
            "Data warehouse",
            "data",
            ["data warehouse", "analytics", "olap", "bigquery", "redshift", "snowflake", "synapse"],
            [
                outline(poly([(0.08, 0.42), (0.5, 0.1), (0.92, 0.42), (0.84, 0.42), (0.84, 0.9), (0.16, 0.9), (0.16, 0.42)])),
                stroke(line(0.36, 0.48, 0.36, 0.84), width=0.8),
                stroke(line(0.5, 0.48, 0.5, 0.84), width=0.8),
                stroke(line(0.64, 0.48, 0.64, 0.84), width=0.8),
                stroke(line(0.24, 0.84, 0.76, 0.84), width=0.8),
            ],
        )
    )

    # --- Security ----------------------------------------------------------
    shapes.append(
        icon(
            "identity",
            "Identity",
            "security",
            ["identity", "auth", "login", "user", "iam", "entra id", "cognito"],
            [
                outline(circle(0.5, 0.5, 0.42)),
                stroke(circle(0.5, 0.38, 0.095), width=0.9),
                stroke("M0.31 0.72 C0.31 0.54 0.69 0.54 0.69 0.72", width=0.9),
            ],
        )
    )
    shapes.append(
        icon(
            "secrets",
            "Secrets",
            "security",
            ["secrets", "vault", "key management", "kms", "secret manager", "key vault"],
            [
                outline(rounded_rect(0.12, 0.12, 0.88, 0.88, 0.1)),
                stroke(circle(0.5, 0.5, 0.24), width=0.8),
                stroke(circle(0.5, 0.5, 0.16), width=0.7),
                ink(circle(0.5, 0.5, 0.04)),
                stroke(line(0.5, 0.54, 0.5, 0.64), width=0.8),
            ],
        )
    )

    # --- Operations --------------------------------------------------------
    shapes.append(
        icon(
            "monitoring",
            "Monitoring",
            "operations",
            ["monitoring", "metrics", "observability", "cloudwatch", "monitor", "alerting"],
            [
                outline(rounded_rect(0.08, 0.1, 0.92, 0.78, 0.05)),
                stroke(
                    polyline([(0.16, 0.5), (0.34, 0.5), (0.42, 0.32), (0.5, 0.68), (0.58, 0.42), (0.64, 0.5), (0.84, 0.5)]),
                    width=1.0,
                ),
                stroke(line(0.5, 0.78, 0.5, 0.88), width=0.9),
                stroke(line(0.32, 0.9, 0.68, 0.9), width=0.9),
            ],
        )
    )
    log_page = poly([(0.2, 0.08), (0.62, 0.08), (0.8, 0.26), (0.8, 0.92), (0.2, 0.92)])
    shapes.append(
        icon(
            "logs",
            "Logs",
            "operations",
            ["logs", "logging", "audit", "cloudtrail", "log analytics", "events"],
            [
                outline(log_page),
                stroke(polyline([(0.62, 0.08), (0.62, 0.26), (0.8, 0.26)]), width=0.8),
                stroke(line(0.3, 0.38, 0.7, 0.38), width=0.7),
                stroke(line(0.3, 0.5, 0.7, 0.5), width=0.7),
                stroke(line(0.3, 0.62, 0.7, 0.62), width=0.7),
                stroke(line(0.3, 0.74, 0.58, 0.74), width=0.7),
            ],
        )
    )

    # --- Boundaries --------------------------------------------------------
    shapes.append(
        frame(
            "vpc-boundary",
            "VPC / network boundary",
            ["vpc", "network", "boundary", "isolation", "subnet", "frame"],
            (380, 240),
            [0.06, 0.06, 0.88, 0.16],
        )
    )
    shapes.append(
        frame(
            "region-boundary",
            "Region boundary",
            ["region", "zone", "datacenter", "location", "boundary", "frame"],
            (460, 320),
            [0.05, 0.05, 0.9, 0.15],
            width=0.8,
        )
    )
    shapes.append(
        frame(
            "zone-boundary",
            "Zone boundary",
            ["availability zone", "zone", "az", "region", "boundary", "frame"],
            (340, 220),
            [0.08, 0.06, 0.84, 0.16],
            width=0.6,
        )
    )

    return pack(
        "cloud",
        "Cloud (generic)",
        "Vendor-neutral cloud architecture shapes: compute, containers, messaging, storage, data, networking, security, operations and dashed boundaries.",
        CATEGORIES,
        shapes,
    )
