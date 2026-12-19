//! `crtalo pack build`: make an icon pack from a local folder of SVG files.
//!
//! The tool reads only the folder it is given and never downloads anything. Names and
//! keywords come from file names, categories from sub-folders or the file-name prefix,
//! and each SVG is checked by the image sniffer before it is inlined.

use super::format::{
    LabelAt, MAX_NAME_CHARS, MAX_SVG_BYTES, PACK_FORMAT, Pack, PackCategory, PackError, PackLabel,
    PackLicense, PackPorts, PackShape, PackStyle, PortsPreset, ShapeType, validate,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Where an icon's category comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CategoriesFrom {
    /// The SVG's sub-folder (the default).
    #[default]
    Dirs,
    /// The first underscore/hyphen-separated token of the file name.
    Prefix,
}

impl CategoriesFrom {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "dirs" | "folders" => Some(CategoriesFrom::Dirs),
            "prefix" => Some(CategoriesFrom::Prefix),
            _ => None,
        }
    }
}

/// Inputs for [`build_icon_pack`].
#[derive(Clone, Debug)]
pub struct BuildOptions {
    pub svg_dir: PathBuf,
    pub id: String,
    pub name: String,
    pub license_name: Option<String>,
    pub license_url: Option<String>,
    pub attribution: Option<String>,
    pub categories_from: CategoriesFrom,
}

impl BuildOptions {
    pub fn new(
        svg_dir: impl Into<PathBuf>,
        id: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        Self {
            svg_dir: svg_dir.into(),
            id: id.into(),
            name: name.into(),
            license_name: None,
            license_url: None,
            attribution: None,
            categories_from: CategoriesFrom::Dirs,
        }
    }
}

/// The built pack plus any SVG files that were listed and skipped.
#[derive(Clone, Debug)]
pub struct BuildOutcome {
    pub pack: Pack,
    pub warnings: Vec<String>,
    /// One `path: reason` line per skipped SVG or link.
    pub skipped: Vec<String>,
}

/// Builds and validates an icon pack from a folder of SVGs.
pub fn build_icon_pack(options: &BuildOptions) -> Result<BuildOutcome, PackError> {
    let root = &options.svg_dir;
    let meta = fs::symlink_metadata(root)
        .map_err(|e| PackError::one(format!("cannot read {}: {e}", root.display())))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(PackError::one(format!(
            "{} is not a plain folder",
            root.display()
        )));
    }

    let mut files = Vec::new();
    let mut skipped = Vec::new();
    collect_svgs(root, Path::new(""), &mut files, &mut skipped);
    files.sort_by(|a, b| a.1.cmp(&b.1));

    let mut categories: Vec<PackCategory> = Vec::new();
    let mut category_by_id: BTreeMap<String, ()> = BTreeMap::new();
    let mut shapes = Vec::new();
    let mut used_ids: BTreeMap<String, usize> = BTreeMap::new();

    for (path, relative) in &files {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => {
                skipped.push(format!("{}: cannot read: {e}", path.display()));
                continue;
            }
        };
        if bytes.len() > MAX_SVG_BYTES {
            skipped.push(format!(
                "{}: larger than {MAX_SVG_BYTES} bytes",
                path.display()
            ));
            continue;
        }
        let natural = match crate::assets::sniff(&bytes) {
            Ok(("svg", size)) => size,
            Ok((other, _)) => {
                skipped.push(format!("{}: not SVG data ({other})", path.display()));
                continue;
            }
            Err(reason) => {
                skipped.push(format!("{}: {reason}", path.display()));
                continue;
            }
        };
        let svg = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                skipped.push(format!("{}: not UTF-8 text", path.display()));
                continue;
            }
        };
        let Some((stem, parent_tokens)) = file_parts(relative) else {
            continue;
        };
        let tokens = name_tokens(&stem);
        if tokens.is_empty() {
            skipped.push(format!("{}: no name in the file name", path.display()));
            continue;
        }
        let (category_id, remaining) = match options.categories_from {
            CategoriesFrom::Prefix => {
                let category = slugify(&tokens[0], 40);
                let rest: Vec<String> = tokens[1..].to_vec();
                (category, rest)
            }
            CategoriesFrom::Dirs => {
                let rest: Vec<String> = if is_asset_prefix(&tokens[0]) && tokens.len() > 1 {
                    tokens[1..].to_vec()
                } else {
                    tokens.clone()
                };
                let id = if parent_tokens.is_empty() {
                    "general".to_string()
                } else {
                    slugify(&parent_tokens.join("-"), 40)
                };
                (id, rest)
            }
        };
        let name_parts: Vec<String> = if remaining.is_empty() {
            tokens.clone()
        } else {
            remaining.clone()
        };
        let name = title_words(&name_parts);
        if name.is_empty() {
            skipped.push(format!("{}: no name in the file name", path.display()));
            continue;
        }
        let category_id = if category_id.is_empty() {
            "general".to_string()
        } else {
            category_id
        };
        if !category_by_id.contains_key(&category_id) {
            let category_name = if options.categories_from == CategoriesFrom::Prefix {
                title_words(&[tokens[0].clone()])
            } else if parent_tokens.is_empty() {
                "General".to_string()
            } else {
                title_words(&[parent_tokens
                    .last()
                    .cloned()
                    .unwrap_or_else(|| "General".into())])
            };
            category_by_id.insert(category_id.clone(), ());
            categories.push(PackCategory {
                id: category_id.clone(),
                name: truncate_chars(&category_name, MAX_NAME_CHARS),
            });
        }

        let base_id = slugify(&name_parts.join("-"), 48);
        let base_id = if base_id.is_empty() {
            "icon".to_string()
        } else {
            base_id
        };
        let count = used_ids.entry(base_id.clone()).or_insert(0);
        *count += 1;
        let id = if *count == 1 {
            base_id
        } else {
            format!("{base_id}-{}", *count)
        };

        let long = natural[0].max(natural[1]).max(1.0);
        let scale = 64.0 / long;
        let round2 = |v: f32| (v * 100.0).round() / 100.0;
        let size = [
            round2((natural[0] * scale).max(0.01)),
            round2((natural[1] * scale).max(0.01)),
        ];
        let keywords: Vec<String> = {
            let mut list: Vec<String> = Vec::new();
            for token in &name_parts {
                let lower = token.to_ascii_lowercase();
                if !lower.is_empty() && !list.contains(&lower) {
                    list.push(lower);
                }
            }
            list
        };
        shapes.push(PackShape {
            id,
            name: truncate_chars(&name, MAX_NAME_CHARS),
            category: Some(category_id),
            keywords,
            kind: ShapeType::Icon,
            size,
            keep_aspect: true,
            parts: Vec::new(),
            svg: Some(svg),
            label: PackLabel {
                at: LabelAt::Below,
                label_box: None,
            },
            ports: PackPorts::Preset(PortsPreset::Box),
            style: Some(PackStyle::default()),
            default_relation: None,
        });
    }

    if shapes.is_empty() {
        let detail = if skipped.is_empty() {
            "the folder has no .svg files".to_string()
        } else {
            format!("no usable SVG files (skipped: {})", skipped.join("; "))
        };
        return Err(PackError::one(format!(
            "cannot build a pack from {}: {detail}",
            root.display()
        )));
    }

    let pack = Pack {
        format: PACK_FORMAT.into(),
        id: options.id.clone(),
        name: options.name.clone(),
        version: "1.0.0".into(),
        license: PackLicense {
            name: options
                .license_name
                .clone()
                .unwrap_or_else(|| "Unspecified".into()),
            url: options.license_url.clone(),
            attribution: options.attribution.clone(),
        },
        description: format!(
            "Icon pack built from SVG files in {}.",
            root.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "a local folder".into())
        ),
        categories,
        tokens: BTreeMap::new(),
        shapes,
        components: None,
    };
    let warnings = validate(&pack)?;
    Ok(BuildOutcome {
        pack,
        warnings,
        skipped,
    })
}

fn collect_svgs(
    root: &Path,
    relative: &Path,
    files: &mut Vec<(PathBuf, PathBuf)>,
    skipped: &mut Vec<String>,
) {
    let folder = if relative.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(relative)
    };
    let Ok(entries) = fs::read_dir(&folder) else {
        skipped.push(format!("{}: cannot list folder", folder.display()));
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .collect();
    paths.sort();
    for path in paths {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let rel = relative.join(&name);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            skipped.push(format!("{}: cannot read", path.display()));
            continue;
        };
        if meta.file_type().is_symlink() {
            skipped.push(format!(
                "{}: symbolic links are not followed",
                path.display()
            ));
            continue;
        }
        if meta.is_dir() {
            collect_svgs(root, &rel, files, skipped);
            continue;
        }
        if meta.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("svg"))
        {
            files.push((path, rel));
        }
    }
}

/// The file stem with its size suffix (`_64`, `-32`) removed, plus the folder path tokens.
fn file_parts(relative: &Path) -> Option<(String, Vec<String>)> {
    let stem = relative.file_stem()?.to_string_lossy().into_owned();
    let mut tokens: Vec<String> = stem
        .split(['_', '-', ' '])
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    if tokens.len() > 1
        && tokens
            .last()
            .is_some_and(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
    {
        tokens.pop();
    }
    let parent_tokens: Vec<String> = relative
        .parent()
        .map(|p| {
            p.components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(part) => {
                        let text = part.to_string_lossy().into_owned();
                        let slug = slugify(&text, 40);
                        (!slug.is_empty()).then_some(slug)
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    Some((tokens.join("_"), parent_tokens))
}

fn name_tokens(stem: &str) -> Vec<String> {
    stem.split(['_', '-', ' '])
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

fn is_asset_prefix(token: &str) -> bool {
    token.eq_ignore_ascii_case("arch") || token.eq_ignore_ascii_case("res")
}

fn display_token(token: &str) -> String {
    if token.is_empty() {
        return String::new();
    }
    let all_upper = token
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    if all_upper && token.chars().any(|c| c.is_ascii_uppercase()) {
        return token.to_string();
    }
    let all_lower = token
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if all_lower {
        // Short letter+digits names such as ec2 or s3 read as acronyms.
        let mut chars = token.chars();
        let first = chars.next().unwrap();
        let rest = chars.as_str();
        if first.is_ascii_alphabetic()
            && !rest.is_empty()
            && rest.len() <= 3
            && rest.bytes().all(|b| b.is_ascii_digit())
        {
            return token.to_ascii_uppercase();
        }
        let first = first.to_ascii_uppercase();
        format!("{first}{rest}")
    } else {
        let mut chars = token.chars();
        let first = chars.next().unwrap().to_ascii_uppercase();
        format!("{first}{}", chars.as_str())
    }
}

fn title_words(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|t| display_token(t))
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn slugify(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            dash = true;
        }
        if out.len() >= max {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        text.chars().take(max).collect()
    }
}

/// Marker used by the CLI help to list the build limits.
pub fn build_limits() -> String {
    format!(
        "SVG at most {} KiB; shape names at most {MAX_NAME_CHARS} characters",
        MAX_SVG_BYTES / 1024
    )
}
