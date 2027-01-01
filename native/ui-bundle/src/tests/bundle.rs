use super::edited;
use crate::error::UiError;
use crate::files::{BundleFiles, classify};
use crate::*;

fn problems(path: &str, content: &str) -> Vec<Diagnostic> {
    match UiSnapshot::from_files(&edited(&[(path, Some(content))])) {
        Err(UiError::Invalid(list)) => list,
        other => panic!("expected problems, got {:?}", other.map(|s| s.revision)),
    }
}

fn only(path: &str, content: &str) -> Diagnostic {
    let mut list = problems(path, content);
    assert_eq!(list.len(), 1, "{list:?}");
    list.remove(0)
}

/// The text of an embedded file with one part replaced.
fn replaced(path: &str, from: &str, to: &str) -> String {
    let text = String::from_utf8(BundleFiles::embedded().files[path].to_vec()).unwrap();
    assert!(text.contains(from), "{path} has no {from}");
    text.replacen(from, to, 1)
}

fn line_with(text: &str, part: &str) -> Option<usize> {
    text.lines().position(|l| l.contains(part)).map(|i| i + 1)
}

#[test]
fn the_embedded_bundle_looks_like_the_desktop_app() {
    let ui = UiSnapshot::builtin();
    let light = ui.tokens.colors.palette("default", false);
    assert_eq!((light.accent.rgb(), light.sidebar.rgb(), light.text.rgb()), (0x6750A4, 0xF1F1F5, 0x222126));
    // `BUILTIN_PALETTES` in theme.rs are the light accents of each scheme.
    for scheme in &ui.tokens.colors.schemes {
        let accent = ui.tokens.colors.palette(&scheme.id, false).accent;
        assert_eq!(scheme.swatch.dark, ui.tokens.colors.palette(&scheme.id, true).accent, "{}", scheme.id);
        assert_eq!(scheme.id == "default".into(), accent == light.accent);
    }
    // The dark theme keeps its grays in every scheme.
    let (dark, blue) = (ui.tokens.colors.palette("default", true), ui.tokens.colors.palette("default/blue", true));
    assert_eq!((dark.canvas, dark.accent == blue.accent), (blue.canvas, false));
    assert_eq!(ui.components.composer.regular.radius, 24.0);
    assert_eq!(ui.tokens.motion.modal.duration, 160);
    assert_eq!(ui.tokens.shadows.popup[0].color, Color(0x1710232B));
    assert!(ui.icon("mic").unwrap().starts_with("icons/mic.svg?"));
    assert!(ui.asset(&ui.icon("mic").unwrap()).is_some());
    assert_eq!(ui.tokens.breakpoints.size_class(390.0), SizeClass::Compact);
}

#[test]
fn a_built_in_theme_brings_its_own_colors() {
    let colors = &UiSnapshot::builtin().tokens.colors;
    let clean = colors.theme("builtin/clean").unwrap();
    for dark in [false, true] {
        assert_eq!(colors.palette("builtin/clean", dark), clean.palette.get(dark));
        assert_ne!(colors.palette("builtin/clean", dark), colors.palette("default", dark));
    }
    // A theme this version does not know falls back to the default one.
    assert_eq!(colors.palette("builtin/unknown", false), colors.palette("default", false));
}

#[test]
fn only_a_built_in_theme_changes_the_style() {
    let colors = &UiSnapshot::builtin().tokens.colors;
    let clean = colors.style("builtin/clean");
    assert!(clean.plain_shapes && clean.outlined_composer && clean.round < 1.0 && clean.shadow_strength < 1.0);
    for id in ["default", "default/blue", "builtin/unknown"] {
        assert_eq!(colors.style(id), ThemeStyle::default());
    }
}

#[test]
fn compact_values_start_from_the_regular_ones() {
    let ui = UiSnapshot::from_files(&edited(&[(
        "components/composer.json",
        Some(r#"{ "regular": { "sendIconSize": 20 }, "compact": { "radius": 10 } }"#),
    )]))
    .unwrap();
    let (regular, compact) = (&ui.components.composer.regular, &ui.components.composer.compact);
    assert_eq!((regular.send_icon_size, compact.send_icon_size), (20.0, 20.0));
    assert_eq!((regular.radius, compact.radius, compact.editor_font_size), (24.0, 10.0, 15.0));
}

#[test]
fn schemas_on_disk_are_current() {
    for (name, schema) in schemas() {
        let path = format!("{}/schema/{name}.schema.json", env!("CARGO_MANIFEST_DIR"));
        let saved = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(saved, format!("{schema:#}\n"), "run `tavcode-ui schema` ({name})");
    }
}

#[test]
fn mistakes_name_the_file_the_line_and_the_right_name() {
    let path = "layouts/composer.json";
    let text = replaced(path, "\"VoiceButton\"", "\"VoiceButon\"");
    let problem = only(path, &text);
    assert_eq!((problem.file.as_str(), problem.line), (path, line_with(&text, "VoiceButon")));
    assert_eq!(problem.message, "未知元件「VoiceButon」");
    assert_eq!(problem.suggestion.as_deref(), Some("VoiceButton"));
    assert!(problem.to_string().contains("layouts/composer.json 第 "));

    let path = "components/composer.json";
    let text = replaced(path, "\"editorPaddingX\"", "\"editorPadingX\"");
    let problem = only(path, &text);
    assert_eq!(problem.line, line_with(&text, "editorPadingX"));
    assert_eq!(problem.suggestion.as_deref(), Some("editorPaddingX"));

    let text = replaced(path, "\"radius\": 24", "\"radius\": 240");
    let problem = only(path, &text);
    assert_eq!(problem.line, line_with(&text, "240"));
    assert!(problem.message.contains("0 到 64"), "{}", problem.message);

    let path = "tokens/colors.json";
    let text = replaced(path, "\"#F1F1F5\"", "\"#F1F1F\"");
    assert_eq!(only(path, &text).line, line_with(&text, "\"#F1F1F\""));
}

#[test]
fn broken_json_names_the_line() {
    let problem = only("tokens/radius.json", "{\n  \"xs\": 4,\n  \"sm\": ,\n}");
    assert_eq!(problem.line, Some(3));
}

#[test]
fn nested_nodes_report_their_own_line() {
    let page = r#"{
  "title": "測試",
  "root": { "type": "Column", "children": [
    { "type": "Section", "children": [
      { "type": "Togle", "label": "a", "bind": "settings.closeToTray" },
      { "type": "Toggle", "label": "a", "bind": "settings.closeToTry" },
      { "type": "Icon", "name": "mice" },
      { "type": "Button", "label": "b", "action": "OpenUsag" },
      { "type": "Button", "label": "b", "action": { "OpenPage": { "page": "setings.appearance" } } },
      { "type": "Button", "label": "b", "action": { "OpenSheet": { "sheet": "nowhere" } } },
      { "type": "Text", "text": "c", "colour": "text" },
      { "type": "Text" }
    ] }
  ] }
}"#;
    let list = problems("pages/test.json", page);
    let found: Vec<_> = list.iter().map(|p| (p.line.unwrap(), p.suggestion.as_deref())).collect();
    let expected = [
        (5, Some("Toggle")),
        (6, Some("settings.closeToTray")),
        (8, Some("OpenUsage")),
        (11, Some("color")),
        (12, None),
        // References are looked up once the files themselves are fine to read.
    ];
    assert_eq!(found, expected, "{list:#?}");

    let fixed = page
        .replace("Togle", "Toggle")
        .replace("closeToTry", "closeToTray")
        .replace("OpenUsag\"", "OpenUsage\"")
        .replace("colour", "color")
        .replace("{ \"type\": \"Text\" }", "{ \"type\": \"Divider\" }");
    let found: Vec<_> =
        problems("pages/test.json", &fixed).into_iter().map(|p| (p.line.unwrap(), p.suggestion)).collect();
    assert_eq!(found, [(7, Some("mic".into())), (9, Some("settings.appearance".into())), (10, None)]);
}

#[test]
fn layouts_keep_what_the_app_cannot_do_without() {
    let path = "layouts/composer.json";
    let text = replaced(path, "\"SendButton\"", "\"VoiceButton\"");
    let messages: Vec<_> = problems(path, &text).into_iter().map(|p| p.message).collect();
    assert_eq!(messages, ["元件「VoiceButton」只能出現一次", "少了必要元件「SendButton」"]);
}

#[test]
fn pages_cannot_reach_anything_sensitive() {
    for action in [
        r#"{ "RunCommand": { "command": "calc" } }"#,
        r#"{ "ReadFile": { "path": "C:/secret" } }"#,
        "\"ApproveRequest\"",
        "\"RemoveDevice\"",
        "\"CopyToken\"",
    ] {
        let page = format!(
            r#"{{ "title": "x", "root": {{ "type": "Button", "label": "x", "action": {action} }} }}"#
        );
        assert!(only("pages/x.json", &page).message.starts_with("未知操作"), "{action}");
    }
    let page = r#"{ "title": "x", "root": { "type": "Slot", "name": "ApprovalCard" } }"#;
    assert!(only("pages/x.json", page).message.starts_with("未知元件"));
    let page = r#"{ "title": "x", "root": { "type": "Toggle", "label": "x", "bind": "settings.voiceApiKey" } }"#;
    assert!(only("pages/x.json", page).message.starts_with("未知資料欄位"));
}

#[test]
fn list_entries_have_to_be_complete() {
    let text = "{\n  \"popup\": [\n    { \"color\": \"#000000\", \"x\": 0, \"y\": 1, \"blur\": 2 }\n  ]\n}";
    let problem = only("tokens/shadows.json", text);
    assert_eq!((problem.line, problem.message.as_str()), (Some(3), "缺少欄位「spread」"));
}

#[test]
fn deep_nesting_is_an_error_and_not_a_crash() {
    let open = "{\"type\":\"Column\",\"children\":[";
    let page = format!("{{\"title\":\"x\",\"root\":{}{}}}", open.repeat(5000), "]}".repeat(5000));
    assert!(!problems("pages/x.json", &page).is_empty());
}

#[test]
fn paths_stay_inside_the_bundle() {
    for path in [
        "../evil.json", "pages/../../x.json", "/etc/passwd", "C:/x.json", "icons\\a.svg", "icons/.a.svg",
        "icons/con.svg", "icons//a.svg", "icons/a/b.svg", "icons/a.exe", "icons/a.svg.", "pages/a b.json", "",
    ] {
        assert!(classify(path).is_err(), "{path}");
    }
    assert_eq!(classify("tokens/color.json").unwrap_err().suggestion.as_deref(), Some("tokens/colors.json"));
}

#[test]
fn drawings_cannot_run_or_load_anything() {
    for body in [
        "<script>1</script>",
        "<image href=\"http://a/b.png\"/>",
        "<path\n fill=\"url(http://a/b)\"/>",
        "<g><use href=\"#a\"/></g>",
    ] {
        let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">\n{body}</svg>");
        assert_eq!(only("icons/x.svg", &svg).line, Some(2), "{body}");
    }
    assert!(only("images/x.png", "not a picture").message.contains("圖片"));
}

#[test]
fn icons_a_bundle_leaves_out_come_from_the_app() {
    let ui = UiSnapshot::from_files(&edited(&[("icons/mic.svg", None)])).unwrap();
    assert!(ui.asset("icons/mic.svg").is_some());
}

#[test]
fn easing_starts_and_ends_where_it_should() {
    use Easing::*;
    for easing in [Linear, EaseInCubic, EaseOutCubic, EaseInOutCubic, EaseOutQuint] {
        assert_eq!((easing.apply(0.0), easing.apply(1.0)), (0.0, 1.0), "{easing:?}");
        assert!((easing.apply(0.4999) - easing.apply(0.5001)).abs() < 0.01, "{easing:?}");
    }
}
