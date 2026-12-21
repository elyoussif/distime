use std::{env, fs, path::Path};

fn main() {
    let manifest = env::var("CARGO_MANIFEST_DIR").expect("cargo sets this");
    let docs = Path::new(&manifest).join("./src/commands/guide/chapters");
    println!("cargo:rerun-if-changed={}", docs.display());

    let mut out = String::from("pub static CHAPTERS: &[Chapter] = &[\n");

    if let Ok(read) = fs::read_dir(&docs) {
        let mut files: Vec<_> = read
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
            .collect();
        files.sort();

        for path in files {
            println!("cargo:rerun-if-changed={}", path.display());
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();

            // `03-pipelines` -> `pipelines`; an unprefixed name is its own slug.
            let slug = match stem.split_once('-') {
                Some((n, rest)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
                    rest.to_string()
                }
                _ => stem.clone(),
            };

            let body = fs::read_to_string(&path).unwrap_or_default();
            let title = body
                .lines()
                .find_map(|l| l.strip_prefix("# "))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| slug.clone());
            let summary = summary_of(&body);
            let src = path.display().to_string().replace('\\', "/");

            out.push_str(&format!(
                "    Chapter {{ slug: {slug:?}, title: {title:?}, summary: {summary:?}, body: include_str!({src:?}) }},\n"
            ));
        }
    }

    out.push_str("];\n");
    let dest = Path::new(&env::var("OUT_DIR").expect("cargo sets this")).join("guide_chapters.rs");
    fs::write(dest, out).expect("write guide chapters");
}

/// First prose paragraph, stripped of markup, capped for the index row.
fn summary_of(body: &str) -> String {
    let mut in_code = false;
    let mut found = String::new();
    for line in body.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || t.is_empty() || t.starts_with('#') || t.starts_with('>') {
            if !found.is_empty() {
                break;
            }
            continue;
        }
        if t.starts_with("- ") || t.starts_with("* ") {
            continue;
        }
        if !found.is_empty() {
            found.push(' ');
        }
        found.push_str(t);
    }
    let plain: String = found.replace("**", "").replace('`', "").replace('*', "");
    if plain.chars().count() > 96 {
        let cut: String = plain.chars().take(93).collect();
        format!("{cut}...")
    } else {
        plain
    }
}
