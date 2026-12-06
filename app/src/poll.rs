//! The poll question: radio buttons to answer it and a bar chart of what
//! everyone answered. The counting lives in `Question::poll_tally`; this
//! module turns it into rows and draws them, like [`crate::timeline`].

use std::collections::HashSet;

use egui::{CornerRadius, Id, Sense, Stroke, StrokeKind, TextStyle, TextWrapMode, Vec2};
use prono_api::{Answer, Question, UserAnswer};

use crate::code::{Emphasis, formatted};
use crate::verdict;

/// The widest part of the row the labels may take, before they wrap.
const MAX_LABEL_SHARE: f32 = 0.65;
/// The widest bar, so a large one never crowds out the labels.
const MAX_BAR_WIDTH: f32 = 120.0;
/// The diameter of the radio dot that marks the participant's own choice when
/// the votes are hidden, as a share of a line of text. Painted, not a glyph:
/// the bundled fonts lack the filled circle.
const MARKER_SIZE: f32 = 0.6;
/// Space between the label, the bar and the count.
const GAP: f32 = 8.0;
/// The narrowest bar of an option that got votes, so it stays visible.
const MIN_BAR_WIDTH: f32 = 4.0;
/// Vertical padding of a row, around its text.
const ROW_PADDING: f32 = 4.0;
const BAR_RADIUS: u8 = 4;

/// One row of the bar chart: an option, or an "other" answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The option or the typed answer.
    pub text: String,
    pub votes: usize,
    /// Whether this is a typed answer, not one of the question's options.
    pub other: bool,
    /// Whether the question names its typed answers itself, so the chart does
    /// not need to tag them as "other".
    pub named_other: bool,
    /// Whether this option is the correct answer of a scored survey.
    pub correct: bool,
}

impl Row {
    /// What the row is called in the chart.
    pub fn label(&self) -> String {
        if self.other && !self.named_other {
            format!("{} (other)", self.text)
        } else {
            self.text.clone()
        }
    }

    /// `3 votes (60%)` of `total` votes.
    pub fn summary(&self, total: usize) -> String {
        let noun = if self.votes == 1 { "vote" } else { "votes" };
        format!("{} {noun} ({:.0}%)", self.votes, percentage(self.votes, total))
    }
}

/// The rows of the chart of `question`: its options in order, then the other
/// answers. `correct` is the correct answer, if the survey is scored.
pub fn rows(question: &Question, answers: &[UserAnswer], correct: Option<&Answer>) -> Vec<Row> {
    question
        .poll_tally(answers)
        .into_iter()
        .enumerate()
        .map(|(index, (text, votes))| Row {
            correct: correct.is_some_and(|correct| Answer::Poll(text.clone()).is_correct(correct)),
            text,
            votes,
            other: index >= question.possible_answers.len(),
            named_other: question.other_label.is_some(),
        })
        .collect()
}

/// The share of `votes` among `total`, in percent.
#[allow(clippy::cast_precision_loss)]
pub fn percentage(votes: usize, total: usize) -> f32 {
    if total == 0 {
        0.0
    } else {
        votes as f32 * 100.0 / total as f32
    }
}

/// The width of the bar for `votes`, where `max_votes` fills `max_width`.
#[allow(clippy::cast_precision_loss)]
pub fn bar_width(votes: usize, max_votes: usize, max_width: f32) -> f32 {
    if votes == 0 || max_votes == 0 {
        return 0.0;
    }
    (votes as f32 / max_votes as f32 * max_width).max(MIN_BAR_WIDTH.min(max_width))
}

/// Whether the "Other" radio button is selected: the participant chose it, or
/// the answer is text that is none of the `options` (an answer filled in
/// again).
pub fn other_selected(options: &[String], answer: &str, chosen: bool) -> bool {
    chosen || (!answer.is_empty() && !options.contains(&answer.to_string()))
}

/// The questions whose "Other" radio button the participant selected. An
/// empty answer is both "nothing chosen" and "Other, not typed yet", so this
/// one bit lives here, in egui's memory, not in the answers.
#[derive(Clone, Default)]
struct OtherChosen(HashSet<Id>);

fn other_chosen_id() -> Id {
    Id::new("poll_other_chosen")
}

/// Forgets every selection of "Other": the answers were reset or left.
pub fn forget_other(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<OtherChosen>(other_chosen_id()));
}

/// Draws the radio buttons of `question` and writes the choice to `answer`:
/// the option, or whatever is typed next to the question's other label.
pub fn input(ui: &mut egui::Ui, question: &Question, answer: &mut String) {
    let key = Id::new(question.id);
    let chosen = ui.data(|data| {
        data.get_temp::<OtherChosen>(other_chosen_id())
            .is_some_and(|chosen| chosen.0.contains(&key))
    });
    let mut other = other_selected(&question.possible_answers, answer, chosen);

    ui.vertical(|ui| {
        for option in &question.possible_answers {
            if ui
                .radio(!other && answer == option, formatted(ui, option, Emphasis::Plain))
                .clicked()
            {
                answer.clone_from(option);
                other = false;
            }
        }
        if ui
            .radio(other, formatted(ui, question.other_label(), Emphasis::Plain))
            .clicked()
            && !other
        {
            answer.clear();
            other = true;
        }
        if other {
            ui.add(egui::TextEdit::singleline(answer).hint_text("your own answer"));
        }
    });

    ui.data_mut(|data| {
        let chosen = data.get_temp_mut_or_default::<OtherChosen>(other_chosen_id());
        if other {
            chosen.0.insert(key);
        } else {
            chosen.0.remove(&key);
        }
    });
}

/// Draws `rows` as horizontal bars: the label, a bar as long as the votes,
/// and the votes. Without `show_votes` (the survey shows only the participant's
/// own answers, so counts mean nothing) each row is just its label, marked
/// when it is the participant's choice. The correct option is green.
pub fn draw(ui: &mut egui::Ui, rows: &[Row], show_votes: bool) {
    let total: usize = rows.iter().map(|row| row.votes).sum();
    let max_votes = rows.iter().map(|row| row.votes).max().unwrap_or(0);
    let width = ui.available_width();

    let galleys =
        |text: &dyn Fn(&Row) -> String| -> Vec<_> { rows.iter().map(|row| plain_galley(ui, &text(row))).collect() };
    let count_galleys = galleys(&|row| {
        if show_votes {
            row.votes.to_string()
        } else {
            String::new()
        }
    });
    let count_width = widest(&count_galleys);

    let line_height = ui.text_style_height(&TextStyle::Body);
    let marker_width = line_height * MARKER_SIZE;
    let marker_space = if show_votes { 0.0 } else { marker_width + GAP };

    let wrap_width = if show_votes {
        width * MAX_LABEL_SHARE
    } else {
        width - marker_space
    };
    let label_galleys: Vec<_> = rows.iter().map(|row| label_galley(ui, row, wrap_width)).collect();
    let label_width = widest(&label_galleys);
    let max_bar = (width - marker_space - label_width - count_width - 2.0 * GAP).clamp(0.0, MAX_BAR_WIDTH);

    let visuals = ui.visuals().clone();
    for (index, row) in rows.iter().enumerate() {
        let (label, count) = (&label_galleys[index], &count_galleys[index]);
        let height = label.size().y.max(line_height) + 2.0 * ROW_PADDING;
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let summary = row.summary(total);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, description(row, show_votes, &summary))
        });
        let hovered = response.hovered();
        if show_votes {
            response.on_hover_text(&summary);
        }

        let painter = ui.painter_at(rect);
        let text_color = visuals.text_color();
        if !show_votes {
            let center = egui::pos2(
                rect.left() + marker_width / 2.0,
                rect.top() + ROW_PADDING + line_height / 2.0,
            );
            paint_marker(&painter, center, marker_width / 2.0, row.votes > 0, text_color);
        }
        let label_left = rect.left() + marker_space;
        painter.galley(
            egui::pos2(label_left, rect.top() + ROW_PADDING),
            label.clone(),
            text_color,
        );
        if !show_votes {
            continue;
        }

        let track = egui::Rect::from_min_size(
            egui::pos2(label_left + label_width + GAP, rect.top() + ROW_PADDING),
            Vec2::new(max_bar, line_height),
        );
        paint_bar(
            &painter,
            &visuals,
            track,
            row,
            bar_width(row.votes, max_votes, max_bar),
            hovered,
        );

        painter.galley(
            egui::pos2(
                track.right() + GAP + count_width - count.size().x,
                track.top() + (line_height - count.size().y) / 2.0,
            ),
            count.clone(),
            text_color,
        );
    }
}

/// The label of `row`, wrapped at `wrap_width`, green when it is the correct option.
fn label_galley(ui: &egui::Ui, row: &Row, wrap_width: f32) -> std::sync::Arc<egui::Galley> {
    let emphasis = if row.other { Emphasis::Italic } else { Emphasis::Plain };
    let mut job = formatted(ui, &row.label(), emphasis);
    if row.correct {
        for section in &mut job.sections {
            section.format.color = verdict::RIGHT;
        }
    }
    egui::WidgetText::from(job).into_galley(ui, Some(TextWrapMode::Wrap), wrap_width, TextStyle::Body)
}

fn widest(galleys: &[std::sync::Arc<egui::Galley>]) -> f32 {
    galleys.iter().map(|galley| galley.size().x).fold(0.0, f32::max)
}

/// What a screen reader says about `row`; `summary` is its votes.
fn description(row: &Row, show_votes: bool, summary: &str) -> String {
    if show_votes {
        format!("{}: {summary}", row.label())
    } else if row.votes > 0 {
        format!("{} (your answer)", row.label())
    } else {
        row.label()
    }
}

/// A radio dot at `center`: filled when `chosen`, an outline otherwise.
fn paint_marker(painter: &egui::Painter, center: egui::Pos2, radius: f32, chosen: bool, color: egui::Color32) {
    if chosen {
        painter.circle_filled(center, radius, color);
    } else {
        painter.circle_stroke(center, radius - 0.5, Stroke::new(1.0, color));
    }
}

/// Paints the `track` of `row` with its bar of `bar_width` in it.
fn paint_bar(
    painter: &egui::Painter,
    visuals: &egui::Visuals,
    track: egui::Rect,
    row: &Row,
    bar_width: f32,
    hovered: bool,
) {
    let radius = CornerRadius::same(BAR_RADIUS);
    painter.rect_filled(track, radius, visuals.extreme_bg_color);
    if bar_width <= 0.0 {
        return;
    }
    let fill = if row.other {
        visuals.weak_text_color().gamma_multiply(0.6)
    } else {
        visuals.selection.bg_fill
    };
    let bar = egui::Rect::from_min_size(track.min, Vec2::new(bar_width, track.height()));
    painter.rect_filled(bar, radius, fill);
    if hovered {
        painter.rect_stroke(
            bar,
            radius,
            Stroke::new(1.0, visuals.selection.stroke.color),
            StrokeKind::Inside,
        );
    }
}

fn plain_galley(ui: &egui::Ui, text: &str) -> std::sync::Arc<egui::Galley> {
    egui::WidgetText::from(text).into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Body)
}

#[cfg(test)]
mod tests {
    use prono_api::AnswerKind;
    use uuid::Uuid;

    use super::*;

    fn question() -> Question {
        Question {
            id: Uuid::nil(),
            text: "Background?".into(),
            kind: AnswerKind::Poll,
            possible_answers: vec!["C".into(), "C++".into()],
            answer_optional: false,
            multiline: false,
            other_label: None,
            correct_answer: None,
        }
    }

    fn vote(user: &str, text: &str) -> UserAnswer {
        UserAnswer {
            user: user.into(),
            answer: Answer::Poll(text.into()),
        }
    }

    #[test]
    fn rows_follow_the_tally_and_mark_other_answers() {
        let answers = [vote("a", "C"), vote("b", "Rust"), vote("c", "C"), vote("d", "Rust")];
        assert_eq!(
            rows(&question(), &answers, None),
            [
                Row {
                    text: "C".into(),
                    votes: 2,
                    other: false,
                    named_other: false,
                    correct: false
                },
                Row {
                    text: "C++".into(),
                    votes: 0,
                    other: false,
                    named_other: false,
                    correct: false
                },
                Row {
                    text: "Rust".into(),
                    votes: 2,
                    other: true,
                    named_other: false,
                    correct: false
                },
            ]
        );
    }

    #[test]
    fn the_correct_option_is_marked_ignoring_case() {
        let rows = rows(&question(), &[], Some(&Answer::Poll(" c++ ".into())));
        assert_eq!(rows.iter().map(|row| row.correct).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn no_row_is_correct_without_a_correct_answer() {
        assert!(rows(&question(), &[], None).iter().all(|row| !row.correct));
    }

    #[test]
    fn options_are_listed_without_answers() {
        let rows = rows(&question(), &[], None);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.votes == 0 && !row.other));
    }

    #[test]
    fn other_rows_are_labelled() {
        let rows = rows(&question(), &[vote("a", "Rust")], None);
        assert_eq!(rows[0].label(), "C");
        assert_eq!(rows[2].label(), "Rust (other)");
    }

    #[test]
    fn named_other_rows_are_not_tagged() {
        let mut question = question();
        question.other_label = Some("Yes, namely:".into());
        let rows = rows(&question, &[vote("a", "Rust")], None);
        assert!(rows[2].other);
        assert_eq!(rows[2].label(), "Rust");
    }

    #[test]
    fn summary_shows_votes_and_share() {
        let row = |votes| Row {
            text: String::new(),
            votes,
            other: false,
            named_other: false,
            correct: false,
        };
        assert_eq!(row(1).summary(4), "1 vote (25%)");
        assert_eq!(row(3).summary(4), "3 votes (75%)");
        assert_eq!(row(0).summary(0), "0 votes (0%)");
    }

    #[test]
    fn bars_are_proportional_to_the_most_voted() {
        assert!((bar_width(4, 4, 200.0) - 200.0).abs() < f32::EPSILON);
        assert!((bar_width(1, 4, 200.0) - 50.0).abs() < f32::EPSILON);
    }

    #[test]
    fn no_votes_draw_no_bar() {
        assert!(bar_width(0, 4, 200.0).abs() < f32::EPSILON);
        assert!(bar_width(0, 0, 200.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_few_votes_stay_visible_and_within_the_space() {
        assert!((bar_width(1, 1000, 200.0) - MIN_BAR_WIDTH).abs() < f32::EPSILON);
        assert!(bar_width(1, 1, 2.0) <= 2.0);
    }

    #[test]
    fn other_is_selected_for_unknown_text_or_when_chosen() {
        let options = question().possible_answers;
        assert!(!other_selected(&options, "", false));
        assert!(!other_selected(&options, "C", false));
        assert!(other_selected(&options, "Rust", false));
        assert!(other_selected(&options, "", true));
    }
}
