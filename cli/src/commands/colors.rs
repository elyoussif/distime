use colors::{PALETTES, Scheme};
use diagnostics::{Error, Result};

use crate::components::ui;

pub fn run(palette_name: Option<&str>, json: bool) -> Result<()> {
    if let Some(name) = palette_name {
        let Some(palette) = colors::palette(name) else {
            let names: Vec<&str> = colors::palette_names().collect();
            let hint = diagnostics::suggest(name, &names)
                .map(|value| format!(" — did you mean '{value}'?"))
                .unwrap_or_default();
            return Err(Error::project(
                format!("unknown color family '{name}'{hint}"),
                "run `distime colors` to browse the available families",
            ));
        };

        if json {
            let body = serde_json::json!({
                "name": palette.name,
                "light": palette.light,
                "dark": palette.dark,
            });
            println!("{}", serde_json::to_string_pretty(&body).unwrap_or_default());
            return Ok(());
        }

        ui::header(
            "color reference",
            &format!("{} scale", palette.name),
            "Twelve semantic steps, available in both light and dark schemes. A bare family token resolves to step 9 in the selected scheme; use family.step or family.dark.step / family.light.step to choose a specific color.",
        );
        let mut rows = vec![vec![
            "Step".to_owned(),
            "Light".to_owned(),
            "Light RGB".to_owned(),
            "Dark".to_owned(),
            "Dark RGB".to_owned(),
        ]];
        for step in 1..=12 {
            let light = palette.color(step, Scheme::Light).expect("valid palette scale");
            let dark = palette.color(step, Scheme::Dark).expect("valid palette scale");
            rows.push(vec![
                step.to_string(),
                ui::swatch(light),
                light.to_hex(),
                ui::swatch(dark),
                dark.to_hex(),
            ]);
        }
        ui::table(&rows);
        ui::section("how the steps are intended to be used");
        ui::rows(&[
            ("1–2", "background", "App and large-area backgrounds"),
            ("3–5", "surface", "Component surfaces and subtle hover states"),
            ("6–8", "border", "Borders, separators, and interactive outlines"),
            ("9–10", "solid", "Solid accents and stronger interactive states"),
            ("11–12", "text", "Readable text and high-contrast foregrounds"),
        ]);
        ui::section("use it");
        ui::code_block_labeled(
            Some("json"),
            &format!("{{\n  \"accent_color\": \"{}.9\"\n}}", palette.name),
        );
        ui::note("Theme roles also accept these tokens: `distime set theme.accent violet.11`.");
        return Ok(());
    }

    if json {
        let body = serde_json::json!({
            "palettes": PALETTES.iter().map(|palette| serde_json::json!({
                "name": palette.name,
                "light": palette.light,
                "dark": palette.dark,
            })).collect::<Vec<_>>(),
            "token_syntax": "family or family.step (1..12), family.dark.step, family.light.step, plus #RRGGBB",
        });
        println!("{}", serde_json::to_string_pretty(&body).unwrap_or_default());
        return Ok(());
    }

    ui::header(
        "color reference",
        "Distime color scales",
        "Browse the built-in Radix color families. Each family has twelve light and dark steps. Theme tokens follow the configured scheme; explicit .dark or .light tokens select a scale directly. The same registry powers Discord accent_color fields.",
    );
    let mut rows = vec![vec![
        "Family".to_owned(),
        "Light 9".to_owned(),
        "Dark 9".to_owned(),
        "Usage".to_owned(),
    ]];
    for palette in PALETTES {
        let light = palette.color(9, Scheme::Light).expect("valid palette scale");
        let dark = palette.color(9, Scheme::Dark).expect("valid palette scale");
        rows.push(vec![
            palette.name.to_owned(),
            ui::swatch(light),
            ui::swatch(dark),
            format!("{}.9", palette.name),
        ]);
    }
    ui::table(&rows);
    ui::section("scale semantics");
    ui::rows(&[
        ("1–2", "background", "App and large-area backgrounds"),
        ("3–5", "surface", "Component surfaces and subtle hover states"),
        ("6–8", "border", "Borders, separators, and interactive outlines"),
        ("9–10", "solid", "Solid accents and stronger interactive states"),
        ("11–12", "text", "Readable text and high-contrast foregrounds"),
    ]);
    ui::callout(
        "info",
        "Inspect a family with `distime colors violet`. Tokens accept `violet`, `violet.9`, `violet.dark.11`, `violet.light.11`, or a custom `#RRGGBB` value.",
    );
    ui::note("The color scales are shared by the CLI theme system and manifest accent colors. Alpha and Display-P3 variants are not part of this RGB-only interface.");
    Ok(())
}
