//! Text with code in it: what is between backticks is drawn as code, in a smaller monospace font
//! on the code background, and the backticks themselves are not shown.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};

/// The size of the monospace font, relative to the text around it: it is wider, so it looks
/// bigger at the same size.
const CODE_SCALE: f32 = 0.85;

/// How the text around the code is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Emphasis {
    Plain,
    Strong,
    Italic,
}

/// The parts of `text`, each with whether it is code: the text between two backticks, which are
/// not part of it. A backtick without its partner, and an empty pair, stay as they are.
fn code_spans(text: &str) -> Vec<(&str, bool)> {
    let mut spans = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('`') {
        let Some(len) = rest[open + 1..].find('`') else {
            break;
        };
        if len == 0 {
            // "``": not code, but both backticks are consumed so the next one can open a span.
            spans.push((&rest[..open + 2], false));
            rest = &rest[open + 2..];
            continue;
        }
        if open > 0 {
            spans.push((&rest[..open], false));
        }
        spans.push((&rest[open + 1..open + 1 + len], true));
        rest = &rest[open + 2 + len..];
    }
    if !rest.is_empty() {
        spans.push((rest, false));
    }
    spans
}

/// `text` as a label, with its code spans in the code font.
pub fn formatted(ui: &egui::Ui, text: &str, emphasis: Emphasis) -> LayoutJob {
    let visuals = ui.visuals();
    let color: Color32 = match emphasis {
        Emphasis::Strong => visuals.strong_text_color(),
        Emphasis::Plain | Emphasis::Italic => visuals.text_color(),
    };
    let size = ui.text_style_height(&egui::TextStyle::Body);
    let plain = TextFormat {
        italics: emphasis == Emphasis::Italic,
        ..TextFormat::simple(FontId::proportional(size), color)
    };
    let code = TextFormat {
        font_id: FontId::monospace(size * CODE_SCALE),
        background: visuals.code_bg_color,
        ..plain.clone()
    };
    let mut job = LayoutJob::default();
    for (span, is_code) in code_spans(text) {
        job.append(span, 0.0, if is_code { code.clone() } else { plain.clone() });
    }
    job
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;

    use super::*;

    #[test]
    fn text_between_backticks_is_code() {
        assert_eq!(
            code_spans("Does `a + b` equal `c`? Yes"),
            [
                ("Does ", false),
                ("a + b", true),
                (" equal ", false),
                ("c", true),
                ("? Yes", false)
            ]
        );
        assert_eq!(code_spans("`all`"), [("all", true)]);
        assert_eq!(code_spans("none"), [("none", false)]);
        assert_eq!(code_spans(""), Vec::<(&str, bool)>::new());
    }

    #[test]
    fn a_backtick_without_partner_or_content_is_text() {
        assert_eq!(code_spans("a ` b"), [("a ` b", false)]);
        assert_eq!(code_spans("a `` b `c`"), [("a ``", false), (" b ", false), ("c", true)]);
        assert_eq!(code_spans("`a` and `b"), [("a", true), (" and `b", false)]);
    }

    #[test]
    fn a_code_span_is_drawn_in_monospace() {
        let ui_job = |text: &str| {
            let mut job = None;
            let mut harness = Harness::builder().build_ui(|ui| job = Some(formatted(ui, text, Emphasis::Plain)));
            harness.run();
            drop(harness);
            job.expect("a layout job")
        };
        let job = ui_job("call `foo()` now");
        assert_eq!(job.text, "call foo() now");
        let families: Vec<_> = job.sections.iter().map(|s| s.format.font_id.family.clone()).collect();
        assert_eq!(
            families,
            [
                egui::FontFamily::Proportional,
                egui::FontFamily::Monospace,
                egui::FontFamily::Proportional
            ]
        );
        assert_ne!(job.sections[1].format.background, job.sections[0].format.background);
        assert!(job.sections[1].format.font_id.size < job.sections[0].format.font_id.size);
    }
}
