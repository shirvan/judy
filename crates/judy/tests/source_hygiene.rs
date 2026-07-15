//! Repository-level readability guardrails for production source.
//!
//! This intentionally checks only durable, objective conventions: module-level
//! narrative documentation, crate-root missing-doc enforcement, the 600-line
//! split threshold, and resolvable repository-local Markdown links. It does not
//! attempt to judge prose or comment quality; those would become brittle style
//! parsers.

use std::path::{Path, PathBuf};

fn repository_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("repo root")
}

fn collect_files(root: &Path, extension: &str) -> Vec<PathBuf> {
    fn visit(directory: &Path, extension: &str, files: &mut Vec<PathBuf>) {
        let mut entries = std::fs::read_dir(directory)
            .unwrap_or_else(|error| panic!("could not read {}: {error}", directory.display()))
            .map(|entry| entry.expect("source directory entry should be readable").path())
            .collect::<Vec<_>>();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                visit(&path, extension, files);
            } else if path.extension().and_then(|value| value.to_str()) == Some(extension) {
                files.push(path);
            }
        }
    }

    let mut files = Vec::new();
    visit(root, extension, &mut files);
    files
}

fn is_production_rust(path: &Path) -> bool {
    let name = path.file_name().and_then(|value| value.to_str()).unwrap_or_default();
    !matches!(name, "tests.rs") && !name.ends_with("_tests.rs")
}

fn human_markdown_files(root: &Path) -> Vec<PathBuf> {
    let mut markdown = collect_files(&root.join("docs"), "md");
    markdown.extend([
        root.join("README.md"),
        root.join("AGENTS.md"),
        root.join("SECURITY.md"),
        root.join("THIRD_PARTY_NOTICES.md"),
        root.join("conformance/README.md"),
    ]);
    markdown
}

/// Extract repository-local inline-link targets outside fenced code blocks.
///
/// This deliberately checks the simple `CommonMark` link form used in Judy's
/// guides. Remote URLs and same-page anchors have no local filesystem target.
fn local_markdown_targets(source: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut in_fence = false;
    for line in source.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find("](") {
            rest = &rest[start + 2..];
            let Some(end) = rest.find(')') else {
                break;
            };
            let raw = rest[..end].trim();
            rest = &rest[end + 1..];
            let target = raw
                .strip_prefix('<')
                .and_then(|value| value.strip_suffix('>'))
                .unwrap_or(raw)
                .split('#')
                .next()
                .unwrap_or_default()
                .trim();
            if !target.is_empty()
                && !target.starts_with('/')
                && !target.contains("://")
                && !target.starts_with("mailto:")
            {
                targets.push(target.to_owned());
            }
        }
    }
    targets
}

#[test]
fn production_rust_modules_explain_their_bounded_context() {
    let root = repository_root();
    let crates = root.join("crates");
    let mut missing = Vec::new();
    for path in collect_files(&crates, "rs").into_iter().filter(|path| {
        path.components().any(|part| part.as_os_str() == "src") && is_production_rust(path)
    }) {
        let source = std::fs::read_to_string(&path).expect("Rust source should be UTF-8");
        if !source.lines().any(|line| line.trim_start().starts_with("//!")) {
            missing.push(path.strip_prefix(&root).unwrap_or(&path).display().to_string());
        }
    }
    assert!(missing.is_empty(), "production Rust modules missing `//!` narrative: {missing:?}");
}

#[test]
fn every_rust_crate_root_denies_missing_public_docs() {
    let root = repository_root();
    let mut roots = collect_files(&root.join("crates"), "rs")
        .into_iter()
        .filter(|path| {
            matches!(path.file_name().and_then(|value| value.to_str()), Some("lib.rs" | "main.rs"))
                && path.parent().is_some_and(|parent| parent.ends_with("src"))
        })
        .collect::<Vec<_>>();
    roots.sort();
    for path in roots {
        let source = std::fs::read_to_string(&path).expect("crate root should be UTF-8");
        assert!(
            source.contains("#![deny(missing_docs)]"),
            "{} must deny missing public documentation",
            path.strip_prefix(&root).unwrap_or(&path).display()
        );
    }
}

#[test]
fn production_rust_and_janet_files_stay_below_the_split_threshold() {
    let root = repository_root();
    let rust = collect_files(&root.join("crates"), "rs").into_iter().filter(|path| {
        path.components().any(|part| part.as_os_str() == "src") && is_production_rust(path)
    });
    let janet = collect_files(&root.join("janet"), "janet").into_iter();
    let mut oversized = Vec::new();
    for path in rust.chain(janet) {
        let source = std::fs::read_to_string(&path).expect("production source should be UTF-8");
        let lines = source.lines().count();
        if lines > 600 {
            oversized.push(format!(
                "{} ({lines} lines)",
                path.strip_prefix(&root).unwrap_or(&path).display()
            ));
        }
    }
    assert!(
        oversized.is_empty(),
        "production files exceed the 600-line split threshold: {oversized:?}"
    );
}

#[test]
fn repository_markdown_relative_links_resolve() {
    let root = repository_root();
    let mut broken = Vec::new();
    for path in human_markdown_files(&root) {
        let source = std::fs::read_to_string(&path).expect("Markdown source should be UTF-8");
        let parent = path.parent().expect("Markdown file must have a parent");
        for target in local_markdown_targets(&source) {
            if !parent.join(&target).exists() {
                broken.push(format!(
                    "{} -> {target}",
                    path.strip_prefix(&root).unwrap_or(&path).display()
                ));
            }
        }
    }
    assert!(broken.is_empty(), "repository-local Markdown links do not resolve: {broken:?}");
}

#[test]
fn repository_human_docs_name_the_local_emulator_instead_of_an_aws_connection() {
    let root = repository_root();
    let ambiguous = ["aws boundary", "aws not contacted", "provider connection", "provider route"];
    let mut violations = Vec::new();
    for path in human_markdown_files(&root) {
        let source = std::fs::read_to_string(&path).expect("Markdown source should be UTF-8");
        let lowercase = source.to_ascii_lowercase();
        for phrase in ambiguous {
            if lowercase.contains(phrase) {
                violations.push(format!(
                    "{} contains {phrase:?}",
                    path.strip_prefix(&root).unwrap_or(&path).display()
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "human docs must name Judy's local emulator or an explicit external-calibration workflow: {violations:?}"
    );
}

#[test]
fn public_docs_do_not_embed_private_machine_paths_or_agent_notes() {
    let root = repository_root();
    let private_markers =
        ["/Users/", "/home/", "C:\\Users\\", "CODEX_", "FABLE_", "written for me", "my laptop"];
    let mut violations = Vec::new();
    for path in human_markdown_files(&root) {
        let source = std::fs::read_to_string(&path).expect("Markdown source should be UTF-8");
        for marker in private_markers {
            if source.contains(marker) {
                violations.push(format!(
                    "{} contains private marker {marker:?}",
                    path.strip_prefix(&root).unwrap_or(&path).display()
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "public documentation must not depend on a contributor's machine or private review notes: {violations:?}"
    );
}

#[test]
fn public_status_and_disclosure_limits_are_prominent() {
    let root = repository_root();
    let readme = std::fs::read_to_string(root.join("README.md")).expect("README should be UTF-8");
    let security =
        std::fs::read_to_string(root.join("SECURITY.md")).expect("security policy should be UTF-8");
    assert!(readme.contains("Judy is experimental"));
    assert!(readme.contains("not AWS certification"));
    assert!(security.contains("not yet an operating-system security sandbox"));
    assert!(security.contains("Do not open a public issue"));
}

#[test]
fn public_docs_match_the_initial_schema_contract() {
    let root = repository_root();
    let protocol =
        std::fs::read_to_string(root.join("docs/PROTOCOL.md")).expect("protocol guide should read");
    let scenarios = std::fs::read_to_string(root.join("docs/SCENARIOS.md"))
        .expect("scenario guide should read");

    assert!(protocol.contains("schema version `1`"));
    assert!(scenarios.contains("initial schema version is `1`"));
    for (name, source) in [("protocol guide", protocol), ("scenario guide", scenarios)] {
        assert!(
            !source.contains("schema version `2`") && !source.contains("schema version is `2`"),
            "{name} must not publish a pre-release schema history"
        );
    }
}

#[test]
fn experimental_crates_cannot_be_published_accidentally() {
    let root = repository_root();
    let workspace = std::fs::read_to_string(root.join("Cargo.toml"))
        .expect("workspace manifest should be UTF-8");
    assert!(workspace.contains("publish = false"));
    for manifest in collect_files(&root.join("crates"), "toml") {
        let source = std::fs::read_to_string(&manifest).expect("crate manifest should be UTF-8");
        assert!(
            source.contains("publish.workspace = true"),
            "{} must inherit the experimental no-publish policy",
            manifest.strip_prefix(&root).unwrap_or(&manifest).display()
        );
    }
}
