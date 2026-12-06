//! The AI's questions with choices (capability `questions`).
//!
//! A question comes from Octet's own tool `ask` (`Request::AskTool`, any
//! program, a thread that may only look too) or from the AI's program
//! itself (Claude Code's `AskUserQuestion`, mapped by its backend). Either
//! way the thread's runner writes it into the conversation
//! (`EventKind::QuestionRequest`), holds the thread at `WaitingApproval`
//! while it is open and says so in its state; the engine keeps what the
//! runner says (`ThreadMeta::asks_question`, and the questions an answer is
//! checked against), gives the alert a thread gives when it needs an
//! answer, checks the person's answer (`Request::Answer`) and hands it to
//! the runner. Octet's own question is answered back to the tool that asked
//! (`RunnerMessage::QuestionAnswered`). Closed without an answer (the
//! person's ×, the turn ended or stopped, the runner or the AI's program
//! gone), the AI is told so and goes on by its own judgement.

use octet_core::event::{
    question_title, Question, QuestionAnswer, QuestionOption, OPTIONS_MAX, QUESTIONS_MAX, QUESTION_DISMISSED,
};
use octet_core::proto::OpenQuestion;
use serde_json::{json, Value};

use super::*;

/// The `ask` tool is refused when the thread's AI is not working.
pub(super) const NOT_WORKING: &str = "The ask tool works only while this thread's AI is working.";

/// The refusals of an answer, one plain sentence each.
pub(super) const NO_SUCH_QUESTION: &str = "This thread has no such question waiting for an answer.";
pub(super) const ALREADY_RESOLVED: &str = "That question has already been answered or closed.";
pub(super) const NOT_ASKED: &str = "The answer names a question that was not asked.";
pub(super) const TWICE: &str = "The answer names one question twice.";
pub(super) const ONE_CHOICE: &str = "That question takes only one choice.";
pub(super) const NO_TYPING: &str = "That question takes one of its choices, not a typed answer.";
pub(super) const NOT_BOTH: &str = "That question takes one choice or a typed answer, not both.";
pub(super) const EMPTY: &str = "Every question needs an answer: a choice or some typed text.";

/// The ids of Octet's own questions (`ask`) begin so; a program's own
/// keep the id the program gave.
const OWN_PREFIX: &str = "q-";

/// What the `ask` tool says when the person answers: given to whoever asked.
type AskDone = Box<dyn FnOnce(&mut Engine, String, bool) + Send>;

/// One of Octet's own questions (`ask`), waiting for the person.
struct Asked {
    thread: String,
    questions: Vec<Question>,
    done: AskDone,
}

/// What the engine knows of the threads' questions with choices.
#[derive(Default)]
pub(super) struct Questions {
    /// Each thread's open questions, as its runner last said.
    open: HashMap<String, Vec<OpenQuestion>>,
    /// Questions that were answered or closed (thread, id): a late answer
    /// is told so. In memory only.
    resolved: HashSet<(String, String)>,
    /// Octet's own questions waiting for the person, by id.
    asked: HashMap<String, Asked>,
}

/// The `ask` tool's input as questions, or the sentence that tells the AI
/// what does not fit: one to four questions, each with its text; at most
/// nine options, each with a label, the labels of a question all different.
/// Texts are trimmed. A typed answer is always allowed; ids are `q1`, `q2`, ….
pub(super) fn ask_input(input: &Value) -> Result<Vec<Question>, String> {
    let fail = |sentence: &str| Err(sentence.to_string());
    let Some(asked) = input["questions"].as_array() else {
        return fail("Give `questions`: a list of one to four questions.");
    };
    if asked.is_empty() || asked.len() > QUESTIONS_MAX {
        return fail("Ask one to four questions at a time.");
    }
    let text = |value: &Value| value.as_str().map(str::trim).unwrap_or_default().to_string();
    let mut questions = Vec::new();
    for (index, one) in asked.iter().enumerate() {
        let question = text(&one["question"]);
        if !one.is_object() || question.is_empty() {
            return fail("Each question needs its text, as `question`.");
        }
        if !(one["header"].is_null() || one["header"].is_string()) {
            return fail("A question's `header` is a short text.");
        }
        let given = match &one["options"] {
            Value::Null => Vec::new(),
            Value::Array(options) => options.clone(),
            _ => return fail("A question's `options` is a list of choices."),
        };
        if given.len() > OPTIONS_MAX {
            return fail("A question offers at most nine options.");
        }
        let mut options: Vec<QuestionOption> = Vec::new();
        for option in &given {
            let label = text(&option["label"]);
            if label.is_empty() {
                return fail("Each option needs its text, as `label`.");
            }
            if options.iter().any(|known| known.label == label) {
                return fail("The options of a question must each have a different label.");
            }
            let description = text(&option["description"]);
            options.push(QuestionOption {
                label,
                description: (!description.is_empty()).then_some(description),
                preview: None,
            });
        }
        questions.push(Question {
            id: format!("q{}", index + 1),
            header: text(&one["header"]),
            question,
            multiple: one["multiple"] == true && !options.is_empty(),
            options,
            other: true,
        });
    }
    Ok(questions)
}

/// The person's answer checked against the questions it answers, in the
/// questions' order, with each question's labels in its options' order and
/// what was typed trimmed; or the sentence that says why it is refused.
/// Closed without an answer, there are no answers.
pub(super) fn check_answer(
    questions: &[Question],
    answers: &[QuestionAnswer],
    dismissed: bool,
) -> Result<Vec<QuestionAnswer>, &'static str> {
    if dismissed {
        return Ok(Vec::new());
    }
    for (index, answer) in answers.iter().enumerate() {
        if !questions.iter().any(|question| question.id == answer.id) {
            return Err(NOT_ASKED);
        }
        if answers[..index].iter().any(|earlier| earlier.id == answer.id) {
            return Err(TWICE);
        }
    }
    let mut checked = Vec::new();
    for question in questions {
        let Some(answer) = answers.iter().find(|answer| answer.id == question.id) else { return Err(EMPTY) };
        if let Some(label) =
            answer.labels.iter().find(|label| !question.options.iter().any(|option| &option.label == *label))
        {
            return Err(if label.trim().is_empty() { EMPTY } else { not_a_choice(label) });
        }
        let labels: Vec<String> = question
            .options
            .iter()
            .filter(|option| answer.labels.contains(&option.label))
            .map(|option| option.label.clone())
            .collect();
        let text = answer.text.trim().to_string();
        if !question.multiple && labels.len() > 1 {
            return Err(ONE_CHOICE);
        }
        if !text.is_empty() && !question.other && !question.options.is_empty() {
            return Err(NO_TYPING);
        }
        if !question.multiple && !labels.is_empty() && !text.is_empty() {
            return Err(NOT_BOTH);
        }
        if labels.is_empty() && text.is_empty() {
            return Err(EMPTY);
        }
        checked.push(QuestionAnswer { id: question.id.clone(), labels, text });
    }
    Ok(checked)
}

/// A label the question does not have. (The sentence names no label: what
/// a window sends is not put into a sentence that is kept.)
fn not_a_choice(_label: &str) -> &'static str {
    "The answer chooses something that is not one of that question's choices."
}

/// What the `ask` tool gives the AI: the answers as JSON text
/// (`{"answers":[{"question":"…","chosen":["…"],"typed":"…"}]}`), or the
/// sentence that no answer was given.
pub(super) fn ask_said(questions: &[Question], answers: &[QuestionAnswer], dismissed: bool) -> String {
    if dismissed {
        return QUESTION_DISMISSED.to_string();
    }
    let answers: Vec<Value> = questions
        .iter()
        .map(|question| {
            let answer = answers.iter().find(|answer| answer.id == question.id);
            json!({
                "question": question.question,
                "chosen": answer.map(|answer| answer.labels.clone()).unwrap_or_default(),
                "typed": answer.map(|answer| answer.text.clone()).unwrap_or_default(),
            })
        })
        .collect();
    json!({ "answers": answers }).to_string()
}

impl Engine {
    /// Octet's own tool `ask`: checked, then put to the person through the
    /// thread's runner; answered once the person has (`question_answered`).
    pub(super) fn ask_tool(
        &mut self,
        reply: Reply,
        thread: String,
        input: Value,
    ) -> Result<Option<Response>> {
        let done: AskDone = Box::new(move |engine, text, error| {
            engine.answer(reply, Ok(Response::ServerTool { text, error }));
        });
        let snapshot = self.thread(&thread)?;
        let working = snapshot.meta.status.is_busy() || self.turn_started.contains_key(&thread);
        if !working
            || !matches!(self.runners.get(&thread).map(|slot| &slot.phase), Some(Phase::Connected { .. }))
        {
            bail!(NOT_WORKING);
        }
        let questions = match ask_input(&input) {
            Ok(questions) => questions,
            Err(sentence) => {
                done(self, sentence, true);
                return Ok(None);
            }
        };
        let id = format!("{OWN_PREFIX}{}", octet_core::new_id());
        eprintln!("[{}] the AI of {thread} asks a question", Utc::now());
        self.questions
            .asked
            .insert(id.clone(), Asked { thread: thread.clone(), questions: questions.clone(), done });
        self.command_runner(&thread, RunnerCommand::Question { id, questions }, false)?;
        Ok(None)
    }

    /// The person's answer to an open question of the thread (or the ×):
    /// checked, then handed to the runner. The first answer counts.
    pub(super) fn answer_question(
        &mut self,
        thread: String,
        question_id: String,
        answers: Vec<QuestionAnswer>,
        dismissed: bool,
    ) -> Result<Response> {
        self.thread(&thread)?;
        let open = self
            .questions
            .open
            .get(&thread)
            .and_then(|open| open.iter().find(|question| question.id == question_id))
            .cloned();
        let Some(open) = open else {
            if self.questions.resolved.contains(&(thread.clone(), question_id.clone())) {
                bail!(ALREADY_RESOLVED);
            }
            bail!(NO_SUCH_QUESTION);
        };
        let answers =
            check_answer(&open.questions, &answers, dismissed).map_err(|sentence| anyhow!(sentence))?;
        if let Some(open) = self.questions.open.get_mut(&thread) {
            open.retain(|question| question.id != question_id);
        }
        self.questions.resolved.insert((thread.clone(), question_id.clone()));
        self.command_runner(&thread, RunnerCommand::Answer { question_id, answers, dismissed }, false)?;
        Ok(Response::Ok)
    }

    /// The runner said which questions are open (with its state): what an
    /// answer is checked against, and the thread list's mark.
    /// One of Octet's own that this engine did not ask (an engine before it
    /// did) has nobody to give its answer to: it is closed at once.
    pub(super) fn questions_open(&mut self, thread: &str, mut open: Vec<OpenQuestion>) {
        let orphans: Vec<String> = open
            .iter()
            .filter(|question| {
                question.id.starts_with(OWN_PREFIX) && !self.questions.asked.contains_key(&question.id)
            })
            .map(|question| question.id.clone())
            .collect();
        for question_id in orphans {
            open.retain(|question| question.id != question_id);
            self.questions.resolved.insert((thread.to_string(), question_id.clone()));
            let closed = RunnerCommand::Answer { question_id, answers: Vec::new(), dismissed: true };
            let _ = self.command_runner(thread, closed, false);
        }
        if let Some(snapshot) = self.threads.get_mut(thread) {
            snapshot.meta.asks_question = !open.is_empty();
        }
        if open.is_empty() {
            self.questions.open.remove(thread);
        } else {
            self.questions.open.insert(thread.to_string(), open);
        }
    }

    /// A question's event, on its way to the windows: a new one is
    /// something to look at; a resolved one can no longer be answered.
    pub(super) fn question_seen(&mut self, thread: &str, kind: &EventKind) {
        match kind {
            EventKind::QuestionRequest { questions, .. } => {
                self.approval_wanted(thread, &question_title(questions));
            }
            EventKind::QuestionResolved { id, .. } => {
                if let Some(open) = self.questions.open.get_mut(thread) {
                    open.retain(|question| &question.id != id);
                }
                self.questions.resolved.insert((thread.to_string(), id.clone()));
            }
            _ => {}
        }
    }

    /// The answer to one of Octet's own questions (`RunnerMessage::QuestionAnswered`).
    pub(super) fn question_answered(
        &mut self,
        thread: &str,
        id: &str,
        answers: Vec<QuestionAnswer>,
        dismissed: bool,
    ) {
        let Some(asked) = self.questions.asked.remove(id) else { return };
        if asked.thread != thread {
            // Not this thread's: left for its own.
            self.questions.asked.insert(id.to_string(), asked);
            return;
        }
        let said = ask_said(&asked.questions, &answers, dismissed);
        (asked.done)(self, said, false);
    }

    /// The thread's runner went: its questions cannot be answered now.
    /// Octet's own are answered so; windows watching are told each is
    /// closed (its next runner writes that into the conversation).
    pub(super) fn questions_runner_gone(&mut self, thread: &str) {
        let mine: Vec<String> = self
            .questions
            .asked
            .iter()
            .filter(|(_, asked)| asked.thread == thread)
            .map(|(id, _)| id.clone())
            .collect();
        for id in mine {
            if let Some(asked) = self.questions.asked.remove(&id) {
                (asked.done)(self, QUESTION_DISMISSED.to_string(), false);
            }
        }
        let open = self.questions.open.remove(thread).unwrap_or_default();
        for question in open {
            self.questions.resolved.insert((thread.to_string(), question.id.clone()));
            let closed =
                EventKind::QuestionResolved { id: question.id, answers: Vec::new(), dismissed: true };
            self.forward_event(thread, Event::ephemeral(closed));
        }
        let asked = self.threads.get(thread).is_some_and(|snapshot| snapshot.meta.asks_question);
        if asked {
            if let Some(snapshot) = self.threads.get_mut(thread) {
                snapshot.meta.asks_question = false;
            }
            self.saved(thread);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(id: &str, labels: &[&str], multiple: bool, other: bool) -> Question {
        Question {
            id: id.into(),
            header: String::new(),
            question: format!("Question {id}?"),
            options: labels
                .iter()
                .map(|label| QuestionOption { label: label.to_string(), description: None, preview: None })
                .collect(),
            multiple,
            other,
        }
    }

    fn answer(id: &str, labels: &[&str], text: &str) -> QuestionAnswer {
        QuestionAnswer {
            id: id.into(),
            labels: labels.iter().map(|label| label.to_string()).collect(),
            text: text.into(),
        }
    }

    #[test]
    fn the_ask_tools_input_becomes_questions_and_what_does_not_fit_is_said() {
        let asked = ask_input(&json!({ "questions": [
            { "question": " Which database? ", "header": " Database ",
              "options": [{ "label": "SQLite", "description": "One file." }, { "label": "Postgres", "description": " " }] },
            { "question": "Which checks?", "options": [{ "label": "Lint" }, { "label": "Tests" }], "multiple": true },
            { "question": "Anything else?" }
        ] }))
        .unwrap();
        assert_eq!(
            serde_json::to_value(&asked).unwrap(),
            json!([
                { "id": "q1", "header": "Database", "question": "Which database?",
                  "options": [{ "label": "SQLite", "description": "One file." }, { "label": "Postgres" }],
                  "multiple": false, "other": true },
                { "id": "q2", "header": "", "question": "Which checks?",
                  "options": [{ "label": "Lint" }, { "label": "Tests" }], "multiple": true, "other": true },
                { "id": "q3", "header": "", "question": "Anything else?", "options": [],
                  "multiple": false, "other": true }
            ])
        );
        let nine: Vec<Value> = (1..=9).map(|n| json!({ "label": format!("{n}") })).collect();
        assert!(ask_input(&json!({ "questions": [{ "question": "Pick", "options": nine }] })).is_ok());
        let ten: Vec<Value> = (1..=10).map(|n| json!({ "label": format!("{n}") })).collect();
        let five: Vec<Value> = (1..=5).map(|n| json!({ "question": format!("{n}?") })).collect();
        for (input, sentence) in [
            (json!({}), "Give `questions`: a list of one to four questions."),
            (json!({ "questions": "Which?" }), "Give `questions`: a list of one to four questions."),
            (json!({ "questions": [] }), "Ask one to four questions at a time."),
            (json!({ "questions": five }), "Ask one to four questions at a time."),
            (json!({ "questions": [{ "question": "  " }] }), "Each question needs its text, as `question`."),
            (json!({ "questions": ["Which?"] }), "Each question needs its text, as `question`."),
            (
                json!({ "questions": [{ "question": "Which?", "header": 3 }] }),
                "A question's `header` is a short text.",
            ),
            (
                json!({ "questions": [{ "question": "Which?", "options": "a, b" }] }),
                "A question's `options` is a list of choices.",
            ),
            (
                json!({ "questions": [{ "question": "Which?", "options": ten }] }),
                "A question offers at most nine options.",
            ),
            (
                json!({ "questions": [{ "question": "Which?", "options": [{ "label": "" }] }] }),
                "Each option needs its text, as `label`.",
            ),
            (
                json!({ "questions": [{ "question": "Which?", "options": [{ "label": "A" }, { "label": " A " }] }] }),
                "The options of a question must each have a different label.",
            ),
        ] {
            assert_eq!(ask_input(&input), Err(sentence.to_string()), "{input}");
        }
    }

    #[test]
    fn an_answer_is_checked_and_put_in_the_questions_order() {
        let questions = [
            question("q1", &["SQLite", "Postgres"], false, true),
            question("q2", &["Lint", "Tests", "Types"], true, true),
            question("q3", &[], false, true),
        ];
        // In the questions' order, labels in the options' order, typed text
        // trimmed; several labels and typed text stand together for `multiple`.
        let given = [
            answer("q3", &[], " No. "),
            answer("q2", &["Types", "Lint"], "a smoke run"),
            answer("q1", &["SQLite"], ""),
        ];
        assert_eq!(
            check_answer(&questions, &given, false),
            Ok(vec![
                answer("q1", &["SQLite"], ""),
                answer("q2", &["Lint", "Types"], "a smoke run"),
                answer("q3", &[], "No.")
            ])
        );
        // A typed answer in place of a choice.
        let typed = [answer("q1", &[], "MySQL"), answer("q2", &[], "none"), answer("q3", &[], "x")];
        assert!(check_answer(&questions, &typed, false).is_ok());
        // Closed: no answers, whatever came with it.
        assert_eq!(check_answer(&questions, &given, true), Ok(Vec::new()));

        let only_choices = [question("q1", &["Yes", "No"], false, false)];
        let refused = |questions: &[Question], answers: &[QuestionAnswer]| {
            check_answer(questions, answers, false).unwrap_err()
        };
        let rest = [answer("q2", &["Lint"], ""), answer("q3", &[], "x")];
        let with = |first: QuestionAnswer| -> Vec<QuestionAnswer> {
            std::iter::once(first).chain(rest.clone()).collect()
        };
        assert_eq!(refused(&questions, &[answer("q9", &[], "x")]), NOT_ASKED);
        assert_eq!(
            refused(&questions, &[answer("q1", &["SQLite"], ""), answer("q1", &["SQLite"], "")]),
            TWICE
        );
        assert_eq!(
            refused(&questions, &with(answer("q1", &["MySQL"], ""))),
            "The answer chooses something that is not one of that question's choices."
        );
        assert_eq!(refused(&questions, &with(answer("q1", &["SQLite", "Postgres"], ""))), ONE_CHOICE);
        assert_eq!(refused(&only_choices, &[answer("q1", &[], "Maybe")]), NO_TYPING);
        assert_eq!(refused(&questions, &with(answer("q1", &["SQLite"], "MySQL"))), NOT_BOTH);
        assert_eq!(refused(&questions, &with(answer("q1", &[], "  "))), EMPTY);
        assert_eq!(refused(&questions, &rest), EMPTY, "a question left without an answer");
        assert_eq!(refused(&questions, &with(answer("q1", &[""], ""))), EMPTY);
        // Each refusal is one plain sentence.
        for sentence in
            [NO_SUCH_QUESTION, ALREADY_RESOLVED, NOT_ASKED, TWICE, ONE_CHOICE, NO_TYPING, NOT_BOTH, EMPTY]
        {
            assert!(sentence.ends_with('.') && sentence.matches(". ").count() == 0, "{sentence}");
        }
    }

    #[test]
    fn the_ai_is_told_the_answers_as_json_or_that_none_was_given() {
        let questions =
            [question("q1", &["SQLite", "Postgres"], false, true), question("q2", &[], false, true)];
        let said = ask_said(&questions, &[answer("q1", &["SQLite"], ""), answer("q2", &[], "Soon.")], false);
        assert_eq!(
            serde_json::from_str::<Value>(&said).unwrap(),
            json!({ "answers": [
                { "question": "Question q1?", "chosen": ["SQLite"], "typed": "" },
                { "question": "Question q2?", "chosen": [], "typed": "Soon." }
            ] })
        );
        assert_eq!(
            ask_said(&questions, &[], true),
            "The person gave no answer. Go on by your own judgement."
        );
    }
}
