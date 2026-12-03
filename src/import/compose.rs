//! Docker Compose services and their declared dependencies and shared resources.
use super::{
    build::{self, Canvas},
    graph::{Direction, Edge, Graph, Node, Role, Shape},
};
use crate::scene::{Arrowhead, Hand};
use serde_yaml_ng::Value;
use std::collections::HashMap;

fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_mapping()?.get(Value::String(key.into()))
}
fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
fn names(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Sequence(xs)) => xs.iter().filter_map(scalar).collect(),
        Some(Value::Mapping(m)) => m.keys().filter_map(scalar).collect(),
        _ => vec![],
    }
}
fn ports(value: Option<&Value>) -> Vec<String> {
    let Some(items) = value.and_then(Value::as_sequence) else {
        return vec![];
    };
    items
        .iter()
        .filter_map(|item| {
            if let Some(short) = scalar(item) {
                return Some(short);
            }
            let target = get(item, "target").and_then(scalar)?;
            let published = get(item, "published").and_then(scalar);
            let protocol = get(item, "protocol").and_then(scalar);
            let mut port = published.map_or(target.clone(), |p| format!("{p}:{target}"));
            if let Some(protocol) = protocol.filter(|p| p != "tcp") {
                port.push('/');
                port.push_str(&protocol);
            }
            Some(port)
        })
        .collect()
}
fn volumes(value: Option<&Value>) -> Vec<String> {
    let Some(items) = value.and_then(Value::as_sequence) else {
        return vec![];
    };
    items
        .iter()
        .filter_map(|item| {
            scalar(item)
                .map(|v| v.split(':').next().unwrap_or("").to_owned())
                .or_else(|| get(item, "source").and_then(scalar))
        })
        .collect()
}
pub fn import(s: &str, hand: Hand) -> Result<Canvas, String> {
    super::preflight::yaml(s)?;
    let v: Value = serde_yaml_ng::from_str(s).map_err(|e| format!("Invalid Compose YAML: {e}"))?;
    let services = get(&v, "services")
        .and_then(Value::as_mapping)
        .ok_or("Compose file has no services mapping")?;
    let mut g = Graph {
        title: get(&v, "name").and_then(scalar),
        direction: Direction::Right,
        ..Graph::default()
    };
    let mut ids = HashMap::new();
    for (name, spec) in services {
        let Some(name) = scalar(name) else {
            continue;
        };
        let mut label = name.clone();
        if let Some(image) = get(spec, "image").and_then(scalar) {
            label.push_str(&format!("\n{image}"));
        }
        let ports = ports(get(spec, "ports"));
        if ports.len() > 6 {
            g.warn(format!(
                "Only the first six published ports are shown for {name}"
            ));
        }
        if !ports.is_empty() {
            label.push_str(&format!(
                "\nports: {}",
                ports.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        if let Some(id) = g.node(Node {
            label,
            shape: Shape::Round,
            role: Some(Role::Service),
            ..Node::default()
        }) {
            ids.insert(name, id);
        }
    }
    let mut resources = HashMap::<String, usize>::new();
    for kind in ["networks", "volumes"] {
        if let Some(mapping) = get(&v, kind).and_then(Value::as_mapping) {
            for name in mapping.keys().filter_map(scalar) {
                let key = format!("{kind}:{name}");
                if let Some(id) = g.node(Node {
                    label: format!("{name}\n{}", kind.trim_end_matches('s')),
                    shape: if kind == "volumes" {
                        Shape::Cylinder
                    } else {
                        Shape::Round
                    },
                    role: Some(if kind == "volumes" {
                        Role::Store
                    } else {
                        Role::External
                    }),
                    ..Node::default()
                }) {
                    resources.insert(key, id);
                }
            }
        }
    }
    for (name, spec) in services {
        let Some(name) = scalar(name) else {
            continue;
        };
        let Some(&from) = ids.get(&name) else {
            continue;
        };
        for dependency in names(get(spec, "depends_on")) {
            if let Some(&to) = ids.get(&dependency) {
                g.edge(Edge {
                    from,
                    to,
                    end: Some(Arrowhead::Arrow),
                    label: Some("depends on".into()),
                    span: 1,
                    ..Edge::default()
                });
            } else {
                g.warn(format!(
                    "Service {name} depends on unknown service {dependency}"
                ));
            }
        }
        for network in names(get(spec, "networks")) {
            if let Some(&to) = resources.get(&format!("networks:{network}")) {
                g.edge(Edge {
                    from,
                    to,
                    span: 1,
                    ..Edge::default()
                });
            }
        }
        for volume in volumes(get(spec, "volumes")) {
            let resource = volume.as_str();
            if let Some(&to) = resources.get(&format!("volumes:{resource}")) {
                g.edge(Edge {
                    from,
                    to,
                    span: 1,
                    ..Edge::default()
                });
            }
        }
    }
    if g.nodes.is_empty() {
        return Err("Compose file has no services to draw".into());
    }
    super::preflight::graph(g.nodes.len(), g.edges.len())?;
    Ok(build::build(&g, hand))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_form_ports_and_volumes() {
        let s = "services:\n  api:\n    image: api:1\n    ports:\n      - target: 80\n        published: '8080'\n        protocol: udp\n    volumes:\n      - type: volume\n        source: data\n        target: /data\nvolumes:\n  data: {}";
        let c = import(s, Hand::Clean).unwrap();
        assert!(c.elements.iter().any(|e| {
            e.label
                .as_deref()
                .is_some_and(|s| s.contains("8080:80/udp"))
        }));
        assert_eq!(c.elements.iter().filter(|e| e.kind == "arrow").count(), 1);
    }
    #[test]
    fn services_dependencies_and_resources() {
        let s = "services:\n  web:\n    image: nginx:latest\n    ports: ['8080:80']\n    depends_on: [db]\n    networks: [private]\n  db:\n    image: postgres:16\n    volumes: ['data:/data']\nnetworks:\n  private: {}\nvolumes:\n  data: {}";
        let c = import(s, Hand::Clean).unwrap();
        assert!(c.elements.iter().any(|e| {
            e.label
                .as_deref()
                .is_some_and(|s| s.contains("nginx:latest"))
        }));
        assert_eq!(c.elements.iter().filter(|e| e.kind == "arrow").count(), 3);
        crate::scene::Document {
            elements: c.elements,
            ..Default::default()
        }
        .validate()
        .unwrap();
    }
}
