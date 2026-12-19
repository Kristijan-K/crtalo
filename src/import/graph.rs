//! The neutral diagram every graph-like format parses into before layout.
use super::colour::{self, Swatch};
use crate::scene::{Arrowhead, Dash, Relation, UmlClassData};
use serde::{Deserialize, Serialize};

/// The most nodes, edges and clusters one import draws. Anything past it is left out with a warning.
pub const MAX_NODES: usize = 400;
pub const MAX_EDGES: usize = 1_000;
pub const MAX_CLUSTERS: usize = 120;
pub const MAX_ROWS: usize = 60;
/// The deepest nesting of clusters, frames or blocks.
pub const MAX_DEPTH: usize = 24;
/// Longer than any label or table cell a person would actually want to read; bounded before any
/// measuring or wrapping touches it, since re-measuring a shrinking huge token is what made a
/// single oversized label quadratic.
pub const MAX_LABEL: usize = 600;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    #[default]
    Down,
    Up,
    Right,
    Left,
}

impl Direction {
    pub fn name(self) -> &'static str {
        match self {
            Self::Down => "down",
            Self::Up => "up",
            Self::Right => "right",
            Self::Left => "left",
        }
    }
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_uppercase().as_str() {
            "TB" | "TD" | "V" => Some(Self::Down),
            "BT" | "^" => Some(Self::Up),
            "LR" | ">" => Some(Self::Right),
            "RL" | "<" => Some(Self::Left),
            _ => None,
        }
    }
    /// Ranks run along the screen's x axis.
    pub fn across(self) -> bool {
        matches!(self, Self::Right | Self::Left)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Rect,
    Round,
    Stadium,
    Subroutine,
    Cylinder,
    Circle,
    DoubleCircle,
    Ellipse,
    Diamond,
    Hexagon,
    LeanRight,
    LeanLeft,
    /// Wide at the bottom.
    Trapezoid,
    /// Wide at the top.
    TrapezoidAlt,
    Flag,
    Note,
    /// The filled start state.
    Start,
    /// The ringed end state.
    End,
    /// A fork or join.
    Bar,
    Table,
    /// Text with no box.
    Bare,
    /// A square box.
    Square,
    /// A horizontal queue: a box with a rounded right end.
    Queue,
    /// A page with a folded corner.
    Page,
    /// A document with a wavy bottom.
    Document,
    /// A cloud outline.
    Cloud,
    /// A person figure.
    Person,
    /// A package with a tab.
    Package,
    /// A chevron step.
    Step,
    /// A speech bubble callout.
    Callout,
}

/// What a node stands for. Decides its colours when the source names none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    Plain,
    Client,
    Service,
    Store,
    Queue,
    Worker,
    Decision,
    Terminal,
    Data,
    External,
    Note,
    Alert,
}

impl Role {
    pub fn swatch(self) -> Swatch {
        match self {
            Role::Plain | Role::Client => colour::BLUE,
            Role::Service => colour::ORANGE,
            Role::Store => colour::TEAL,
            Role::Queue | Role::Terminal => colour::GREEN,
            Role::Worker => colour::PURPLE,
            Role::Decision | Role::Note => colour::YELLOW,
            Role::Data => colour::PINK,
            Role::External => colour::GREY,
            Role::Alert => colour::RED,
        }
    }

    /// The role a box most likely has, from the words on it.
    pub fn guess(label: &str) -> Option<Role> {
        let lower = label.to_lowercase();
        let words: Vec<&str> = lower
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let has = |list: &[&str]| {
            words
                .iter()
                .any(|w| list.contains(w) || list.contains(&w.trim_end_matches('s')))
        };
        if has(&[
            "db",
            "database",
            "postgre",
            "postgresql",
            "postgres",
            "mysql",
            "mariadb",
            "mongo",
            "mongodb",
            "redis",
            "s3",
            "bucket",
            "cache",
            "storage",
            "dynamodb",
            "sqlite",
            "elasticsearch",
            "warehouse",
            "snowflake",
            "bigquery",
            "valkey",
            "memcached",
            "blob",
            "minio",
            "clickhouse",
            "cassandra",
            "neo4j",
            "opensearch",
            "datastore",
        ]) {
            return Some(Role::Store);
        }
        if has(&[
            "queue",
            "kafka",
            "rabbitmq",
            "sqs",
            "sns",
            "topic",
            "pubsub",
            "eventbridge",
            "nats",
            "broker",
            "bus",
            "stream",
            "kinesis",
        ]) {
            return Some(Role::Queue);
        }
        if has(&[
            "worker",
            "job",
            "cron",
            "scheduler",
            "lambda",
            "consumer",
            "processor",
            "celery",
            "sidekiq",
        ]) {
            return Some(Role::Worker);
        }
        if has(&[
            "client", "browser", "user", "customer", "frontend", "mobile", "web", "spa", "ui",
            "website", "ios", "android", "admin",
        ]) {
            return Some(Role::Client);
        }
        if has(&[
            "api",
            "service",
            "server",
            "gateway",
            "backend",
            "proxy",
            "nginx",
            "microservice",
            "lb",
        ]) {
            return Some(Role::Service);
        }
        if has(&[
            "error", "fail", "failed", "failure", "reject", "rejected", "abort", "denied",
            "invalid",
        ]) {
            return Some(Role::Alert);
        }
        None
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paint {
    pub stroke: Option<String>,
    pub fill: Option<String>,
    pub text: Option<String>,
    pub bold: Option<bool>,
    pub width: Option<f32>,
    pub dash: Option<Dash>,
}

impl Paint {
    /// Later settings win.
    pub fn merge(&mut self, other: &Paint) {
        let Paint {
            stroke,
            fill,
            text,
            bold,
            width,
            dash,
        } = other.clone();
        self.stroke = stroke.or(self.stroke.take());
        self.fill = fill.or(self.fill.take());
        self.text = text.or(self.text.take());
        self.bold = bold.or(self.bold);
        self.width = width.or(self.width);
        self.dash = dash.or(self.dash);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    /// The source identifier of the node, for marks and saved positions.
    pub id: String,
    pub label: String,
    pub shape: Shape,
    pub role: Option<Role>,
    pub cluster: Option<usize>,
    pub paint: Paint,
    /// Table rows, the first being the header.
    pub rows: Vec<Vec<String>>,
    /// An entity relationship table: its rows get the stable field IDs that new ERD tables use.
    pub erd: bool,
    /// Native UML class data, when this node is a class diagram class.
    pub uml: Option<UmlClassData>,
    /// A bundled shape-pack shape to draw instead of the generic outline: (pack id, shape id).
    pub stencil: Option<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    /// The table row each end attaches to.
    pub from_row: Option<usize>,
    pub to_row: Option<usize>,
    /// The end meets the border of this cluster instead of the node, which must be inside it.
    pub from_cluster: Option<usize>,
    pub to_cluster: Option<usize>,
    pub label: Option<String>,
    /// Small text beside each end, such as a multiplicity.
    pub from_text: Option<String>,
    pub to_text: Option<String>,
    pub start: Option<Arrowhead>,
    pub end: Option<Arrowhead>,
    pub dash: Dash,
    pub thick: bool,
    pub paint: Paint,
    /// Ranks the edge spans at least.
    pub span: usize,
    /// Takes part in layout but is not drawn.
    pub hidden: bool,
    /// Native UML relationship meaning on a connector, when the source names one.
    pub relation: Option<Relation>,
    /// The relation's semantic source and target are the reverse of `from` and `to`
    /// (for a class relationship written from target to source, such as `Parent <|-- Child`).
    pub reversed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Cluster {
    pub title: String,
    pub parent: Option<usize>,
    pub paint: Paint,
    /// Layout direction inside this container; absent inherits the parent's direction.
    pub direction: Option<Direction>,
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub title: Option<String>,
    pub direction: Direction,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub clusters: Vec<Cluster>,
    /// Edges say how things relate, not what comes first, so either end may lead.
    pub undirected: bool,
    pub warnings: Vec<String>,
}

impl Graph {
    /// Adds a node unless the graph is full. Labels and cells are bounded here, once, so no
    /// later measuring or layout step ever has to deal with an unbounded string.
    pub fn node(&mut self, mut node: Node) -> Option<usize> {
        if self.nodes.len() >= MAX_NODES {
            self.warn(format!("Only the first {MAX_NODES} shapes were drawn"));
            return None;
        }
        if node.label.len() > MAX_LABEL {
            node.label = super::text::clip(&node.label, MAX_LABEL);
            self.warn("A label was too long and was shortened".into());
        }
        for row in &mut node.rows {
            for cell in row {
                if cell.len() > MAX_LABEL {
                    *cell = super::text::clip(cell, MAX_LABEL);
                    self.warn("A label was too long and was shortened".into());
                }
            }
        }
        self.nodes.push(node);
        Some(self.nodes.len() - 1)
    }

    pub fn edge(&mut self, mut edge: Edge) {
        if self.edges.len() >= MAX_EDGES {
            self.warn(format!("Only the first {MAX_EDGES} connections were drawn"));
            return;
        }
        if edge.from < self.nodes.len() && edge.to < self.nodes.len() {
            for text in [&mut edge.label, &mut edge.from_text, &mut edge.to_text] {
                if text.as_ref().is_some_and(|t| t.len() > MAX_LABEL) {
                    *text = text.as_deref().map(|t| super::text::clip(t, MAX_LABEL));
                    self.warn("A label was too long and was shortened".into());
                }
            }
            self.edges.push(edge);
        }
    }

    pub fn cluster(&mut self, mut cluster: Cluster) -> Option<usize> {
        if self.clusters.len() >= MAX_CLUSTERS {
            self.warn(format!("Only the first {MAX_CLUSTERS} groups were drawn"));
            return None;
        }
        if cluster.title.len() > MAX_LABEL {
            cluster.title = super::text::clip(&cluster.title, MAX_LABEL);
            self.warn("A label was too long and was shortened".into());
        }
        self.clusters.push(cluster);
        Some(self.clusters.len() - 1)
    }

    pub fn warn(&mut self, text: String) {
        if !self.warnings.contains(&text) && self.warnings.len() < 20 {
            self.warnings.push(text);
        }
    }

    /// The clusters around a node, innermost first.
    pub fn chain(&self, cluster: Option<usize>) -> Vec<usize> {
        let mut out = Vec::new();
        let mut at = cluster;
        while let Some(c) = at {
            if out.contains(&c) || c >= self.clusters.len() {
                break;
            }
            out.push(c);
            at = self.clusters[c].parent;
        }
        out
    }
}
