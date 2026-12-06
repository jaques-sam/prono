# Surveys

Example survey definitions. They are **not** part of any binary: production code never reads this folder. Surveys live
in the backend's database and are uploaded with `prono-cli`, see
[Adding a questionnaire](../README.md#adding-a-questionnaire):

```sh
cargo run --bin prono-cli -- surveys upload surveys/rust_course.json
```

Uploading replaces the survey with the same `survey_id`. A survey stays closed until a pass phrase is set
(`prono-cli surveys pass-phrase <survey id> <phrase>`).

The format is documented in `api/src/definition.rs`.

## Files

| File                     | `survey_id` | What it shows                                                              |
|--------------------------|-------------|----------------------------------------------------------------------------|
| `spacex_starship.json`   | 1           | A minimal survey with date predictions                                     |
| `rust_course.json`       | 2           | A scored survey (every question has a `correct_answer`)                    |
| `test_all_features.json` | 3           | Every answer type, a `link`, a `name_list`, correct answers, long questions |
| `rust_quiz.json`         | 4           | A scored 20-question quiz                                                  |

## Writing questions

- A question and its answers share a row, until the longest line of the question plus the widest option
  (a text field counts as nothing) plus 50 characters is more than 120 characters: then the app shows the question
  above its answers, over the full width. Nothing to configure.
- Text between backticks in a question or an option, like `` `Vec::new()` ``, is shown as code (a smaller monospace font, on
  a code background), without the backticks. A backtick without its partner is shown as it is.
- A `\n` in a question starts a new line. Handy to keep a question over 100 characters readable.
- Use only characters the app's fonts can draw. Most emoji work, a few (like 🦀) do not and show as a box: the
  test `the_text_of_every_shipped_survey_can_be_drawn` checks the surveys in this folder.

## Tests

`spacex_starship.json` and `rust_course.json` are also compiled into the tests of every crate, through the `samples`
feature of `prono_api` (`api/src/samples.rs`, only a dev-dependency), and `e2e/e2e.py` reads `spacex_starship.json`.
Changing those two means checking the tests, in particular `existing_question_ids_are_stable`: stored answers
reference the question ids, which hash the question text and answer kind.
