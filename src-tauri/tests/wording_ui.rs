//! Keeps the screens' wording table (ui/wording.js) and the screens that use
//! it (ui/app.js, ui/index.html) from drifting apart.
//!
//! The screens are written in the Windows wording and marked with osText()
//! wherever a Mac or Linux says it differently. If a line is reworded on one
//! side and not the other, the Mac and Linux wording would quietly stop
//! applying. These tests fail instead.

use std::path::PathBuf;

fn ui(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("ui").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).replace("\r\n", "\n")
}

/// The rows of one table in wording.js: Windows, Mac, Linux.
fn table(js: &str, name: &str) -> Vec<[String; 3]> {
    let start = js.find(&format!("var {name} = [")).unwrap_or_else(|| panic!("no {name} table"));
    let end = start + js[start..].find("\n  ];").expect("the table's end");
    let mut strings = Vec::new();
    let mut rest = &js[start..end];
    while let Some(open) = rest.find('"') {
        let after = &rest[open + 1..];
        let close = after.find('"').expect("a closing quote");
        strings.push(after[..close].to_string());
        rest = &after[close + 1..];
    }
    assert!(!strings.is_empty() && strings.len() % 3 == 0, "{name} should hold rows of three, found {} strings", strings.len());
    strings.chunks(3).map(|row| [row[0].clone(), row[1].clone(), row[2].clone()]).collect()
}

#[test]
fn the_wording_file_loads_before_the_screens() {
    let html = ui("index.html");
    let wording = html.find("<script src=\"wording.js\"></script>").expect("index.html loads wording.js");
    let app = html.find("<script src=\"app.js\"></script>").expect("index.html loads app.js");
    assert!(wording < app, "wording.js has to load first: app.js calls osText()");
}

#[test]
fn every_whole_line_in_the_table_is_still_on_a_screen() {
    let js = ui("wording.js");
    let app = ui("app.js");
    let html = ui("index.html");
    for [windows, mac, linux] in table(&js, "LINES") {
        // Either marked in app.js, or written straight into index.html,
        // where wording.js swaps it when the page loads.
        let on_a_screen = app.contains(&format!("osText(\"{windows}\")")) || html.contains(&format!(">{windows}<"));
        assert!(on_a_screen, "no screen has this line any more: {windows}");
        for text in [&mac, &linux] {
            assert!(!text.contains("Windows") && !text.contains("PC"), "{text}");
        }
    }
}

#[test]
fn every_swapped_phrase_is_used_and_free_of_windows_words() {
    let js = ui("wording.js");
    let screens = format!("{}\n{}", ui("app.js"), ui("index.html"));
    for [windows, mac, linux] in table(&js, "WORDS") {
        assert!(screens.contains(&windows), "nothing on the screens says this any more: {windows}");
        for text in [&mac, &linux] {
            assert!(!text.contains("Windows") && !text.contains(" PC") && !text.contains("Explorer"), "{text}");
            assert!(!text.contains('\u{2014}'), "{text}");
        }
    }
}

#[test]
fn text_that_names_the_computer_is_marked() {
    // A line of app.js that says "this PC" and the like must pass that text
    // through osText(), or a Mac would show the Windows wording. Lines that
    // only ever show on Windows (the WinFsp driver, the File Explorer
    // sidebar) are left alone on purpose.
    let js = ui("wording.js");
    let phrases: Vec<String> = table(&js, "WORDS").into_iter().map(|row| row[0].clone()).collect();
    let mut unmarked = Vec::new();
    for (number, line) in ui("app.js").lines().enumerate() {
        if line.trim_start().starts_with("//") || line.contains("WinFsp") || line.contains("OneDrive") {
            continue;
        }
        let quoted = line.matches('"').count() >= 2 || line.matches('\'').count() >= 2;
        if quoted && phrases.iter().any(|p| line.contains(p.as_str())) && !line.contains("osText(") {
            unmarked.push(format!("{}: {}", number + 1, line.trim()));
        }
    }
    assert!(unmarked.is_empty(), "these lines need osText():\n{}", unmarked.join("\n"));
}
