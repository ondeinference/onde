//! Turning a streamed turn's chunks into live deltas and the finished parts.

use super::types::{CompletionDelta, ToolDefinition};

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";
const CALL_OPEN: &str = "<tool_call>";
/// Where a call ends.
const FUNCTION_CLOSE: &str = "</function>";

/// Stop sequences that end a turn at a broken call: a parameter closed with its
/// own name, then the function. The engine holds back text that may be a call
/// until the turn ends, so the model has to stop by itself. A well-formed call
/// closes with `</parameter>` and is not affected.
pub(crate) fn broken_call_stops(tools: &[ToolDefinition]) -> Vec<String> {
    let mut stops: Vec<String> = tools
        .iter()
        .filter_map(|tool| serde_json::from_str::<serde_json::Value>(&tool.parameters_schema).ok())
        .filter_map(|schema| schema["properties"].as_object().cloned())
        .flat_map(|properties| properties.into_iter().map(|(name, _)| name))
        .filter(|name| name != "parameter")
        .map(|name| format!("</{name}>\n{FUNCTION_CLOSE}"))
        .collect();
    stops.sort();
    stops.dedup();
    stops
}

/// Read a call the engine's parser left in the reply, as `(name, arguments)`.
///
/// Small Qwen models write `<tool_call><function=NAME><parameter=KEY>VALUE`, and
/// after a failed call often close a parameter with its own name (`</notes>`).
/// The engine rejects that, so the call arrives as text and the model goes on
/// writing until it runs out of tokens. Only a tool that was offered counts.
///
/// The reply must not have been cut off by the token limit: without a closing
/// `</function>` it is taken to be complete, as it is after a stop sequence.
pub(crate) fn recover_tool_call(reply: &str, tools: &[ToolDefinition]) -> Option<(String, String)> {
    let body = reply.trim_start().strip_prefix(CALL_OPEN)?;
    let (name, body) = body
        .trim_start()
        .strip_prefix("<function=")?
        .split_once('>')?;
    let tool = tools.iter().find(|tool| tool.name == name)?;
    // Only the first call: what follows it is the model talking to itself.
    let body = body.split(FUNCTION_CLOSE).next()?;
    let schema: serde_json::Value = serde_json::from_str(&tool.parameters_schema).ok()?;

    let mut parts = body.split("<parameter=");
    if !parts.next()?.trim().is_empty() {
        return None;
    }
    let mut arguments = serde_json::Map::new();
    for part in parts {
        let (key, value) = part.split_once('>')?;
        let mut value = value.trim_end();
        for tag in ["parameter", key] {
            if let Some(rest) = value.strip_suffix(&format!("</{tag}>")) {
                value = rest;
                break;
            }
        }
        let value = value.strip_prefix('\n').unwrap_or(value);
        let value = value.strip_suffix('\n').unwrap_or(value);
        let text = schema["properties"][key]["type"] == "string";
        let value = serde_json::from_str(value)
            .ok()
            .filter(|_| !text)
            .unwrap_or_else(|| serde_json::Value::String(value.to_string()));
        arguments.insert(key.to_string(), value);
    }
    Some((
        name.to_string(),
        serde_json::Value::Object(arguments).to_string(),
    ))
}

/// Text that is passed on as it arrives and still ends up trimmed: leading
/// whitespace is dropped, and trailing whitespace is held back until more follows.
#[derive(Debug, Default)]
struct Trimmed {
    text: String,
    held: String,
}

impl Trimmed {
    /// Add a piece, returning what can be passed on now.
    fn push(&mut self, piece: &str) -> Option<String> {
        let piece = if self.text.is_empty() {
            piece.trim_start()
        } else {
            piece
        };
        self.held.push_str(piece);
        let ready = self.held.trim_end().len();
        if ready == 0 {
            return None;
        }
        let rest = self.held.split_off(ready);
        let ready = std::mem::replace(&mut self.held, rest);
        self.text.push_str(&ready);
        Some(ready)
    }
}

/// Counts the tokens a turn spends thinking. The engine sends one token a chunk.
#[derive(Debug)]
pub(crate) struct ReasoningBudget {
    limit: Option<u64>,
    spent: u64,
}

impl ReasoningBudget {
    pub(crate) fn new(limit: Option<u64>) -> Self {
        Self { limit, spent: 0 }
    }

    /// Count one token of thinking. `true` once the limit is reached.
    pub(crate) fn spend(&mut self) -> bool {
        self.spent += 1;
        self.limit.is_some_and(|limit| self.spent >= limit)
    }
}

/// Where the content stream is relative to a leading `<think>` block.
#[derive(Debug, Default)]
enum Think {
    #[default]
    Undecided,
    Inside,
    After,
}

/// Splits a streamed turn into reasoning and reply, with the same result as
/// splitting the whole reply at the end.
#[derive(Debug, Default)]
pub(crate) struct StreamSplitter {
    think: Think,
    /// Content not yet known to be reasoning or reply.
    pending: String,
    reasoning: Trimmed,
    text: Trimmed,
    /// The tools offered this turn.
    tools: Vec<ToolDefinition>,
    /// The start of the reply, held while it could be a tool call.
    held_call: String,
    call: Option<(String, String)>,
}

impl StreamSplitter {
    pub(crate) fn new(tools: &[ToolDefinition]) -> Self {
        Self {
            tools: tools.to_vec(),
            ..Self::default()
        }
    }

    /// Reply text, held back while it could be a tool call.
    fn reply(&mut self, piece: &str, on_delta: &mut impl FnMut(CompletionDelta<'_>)) {
        if self.call.is_some() {
            return;
        }
        if self.tools.is_empty() || !self.text.text.is_empty() {
            return self.text(piece, on_delta);
        }
        self.held_call.push_str(piece);
        let start = self.held_call.trim_start();
        if CALL_OPEN.starts_with(start) {
            return;
        }
        if start.starts_with(CALL_OPEN) {
            if !start.contains(FUNCTION_CLOSE) {
                return;
            }
            self.call = recover_tool_call(start, &self.tools);
            if self.call.is_some() {
                self.held_call.clear();
                return;
            }
        }
        let held = std::mem::take(&mut self.held_call);
        self.text(&held, on_delta);
    }

    /// Reasoning the engine already separated from the reply.
    pub(crate) fn reasoning(
        &mut self,
        piece: &str,
        on_delta: &mut impl FnMut(CompletionDelta<'_>),
    ) {
        if let Some(ready) = self.reasoning.push(piece) {
            on_delta(CompletionDelta::Reasoning(&ready));
        }
    }

    fn text(&mut self, piece: &str, on_delta: &mut impl FnMut(CompletionDelta<'_>)) {
        if let Some(ready) = self.text.push(piece) {
            on_delta(CompletionDelta::Text(&ready));
        }
    }

    /// Whether the content so far ends inside an inline `<think>` block.
    pub(crate) fn inside_think(&self) -> bool {
        matches!(self.think, Think::Inside)
    }

    /// A piece of the model's content, which may hold an inline `<think>` block.
    pub(crate) fn content(&mut self, piece: &str, on_delta: &mut impl FnMut(CompletionDelta<'_>)) {
        self.pending.push_str(piece);
        if matches!(self.think, Think::Undecided) {
            let start = self.pending.trim_start();
            if let Some(rest) = start.strip_prefix(OPEN) {
                self.pending = rest.to_string();
                self.think = Think::Inside;
            } else if OPEN.starts_with(start) {
                return;
            } else {
                self.think = Think::After;
            }
        }
        if matches!(self.think, Think::Inside) {
            if let Some((inside, rest)) = self.pending.split_once(CLOSE) {
                let (inside, rest) = (inside.to_string(), rest.to_string());
                self.reasoning(&inside, on_delta);
                self.pending = rest;
                self.think = Think::After;
            } else {
                // Hold back what could be the start of the closing tag.
                let held = (1..CLOSE.len())
                    .rev()
                    .find(|n| self.pending.ends_with(&CLOSE[..*n]))
                    .unwrap_or(0);
                let rest = self.pending.split_off(self.pending.len() - held);
                let inside = std::mem::replace(&mut self.pending, rest);
                self.reasoning(&inside, on_delta);
                return;
            }
        }
        let reply = std::mem::take(&mut self.pending);
        self.reply(&reply, on_delta);
    }

    /// Flush what was held and return `(reply, reasoning, recovered call)`.
    /// `cut_off` says the token limit ended the turn.
    pub(crate) fn finish(
        mut self,
        cut_off: bool,
        on_delta: &mut impl FnMut(CompletionDelta<'_>),
    ) -> (String, Option<String>, Option<(String, String)>) {
        let rest = std::mem::take(&mut self.pending);
        match self.think {
            Think::Inside => self.reasoning(&rest, on_delta),
            Think::Undecided | Think::After => self.reply(&rest, on_delta),
        }
        // A call the model stopped in, or left unclosed, is still held.
        let held = std::mem::take(&mut self.held_call);
        if !held.is_empty() {
            self.call = recover_tool_call(&held, &self.tools)
                .filter(|_| !cut_off || held.contains(FUNCTION_CLOSE));
            if self.call.is_none() {
                self.text(&held, on_delta);
            }
        }
        let reasoning = self.reasoning.text;
        let reasoning = (!reasoning.is_empty()).then_some(reasoning);
        (self.text.text, reasoning, self.call)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stream `content` in pieces of `size` characters. Returns the finished
    /// parts and what was passed on along the way.
    fn run(content: &str, size: usize) -> ((String, Option<String>), String, String) {
        let (mut reasoning, mut text) = (String::new(), String::new());
        let mut on_delta = |delta: CompletionDelta<'_>| match delta {
            CompletionDelta::Reasoning(piece) => reasoning.push_str(piece),
            CompletionDelta::Text(piece) => text.push_str(piece),
        };
        let mut splitter = StreamSplitter::default();
        let chars: Vec<char> = content.chars().collect();
        for piece in chars.chunks(size) {
            splitter.content(&piece.iter().collect::<String>(), &mut on_delta);
        }
        let (reply, thought, _) = splitter.finish(false, &mut on_delta);
        ((reply, thought), text, reasoning)
    }

    #[test]
    fn matches_splitting_the_whole_reply_however_it_is_cut() {
        for content in [
            "<think>\nC major has no sharps.\n</think>\n\nIt has none.",
            "  Plain reply.  ",
            "<think>\n\n</think>Reply",
            "<think>still going",
            "Use <think> tags.",
            "<thi",
            "< not a tag",
            "<think>a </thin b </think> c",
            "<think>nada é fácil</think> é 🎵 ",
            "\n\n",
            "",
        ] {
            let expected = crate::inference::engine::split_think(content);
            for size in 1..=content.chars().count().max(1) {
                let (finished, text, reasoning) = run(content, size);
                assert_eq!(finished, expected, "{content:?} in pieces of {size}");
                assert_eq!(text, finished.0, "{content:?} in pieces of {size}");
                assert_eq!(
                    reasoning,
                    finished.1.clone().unwrap_or_default(),
                    "{content:?} in pieces of {size}"
                );
            }
        }
    }

    #[test]
    fn the_budget_runs_out_at_its_limit() {
        let mut budget = ReasoningBudget::new(Some(3));
        assert!(!budget.spend());
        assert!(!budget.spend());
        assert!(budget.spend());

        let mut unlimited = ReasoningBudget::new(None);
        assert!((0..10_000).all(|_| !unlimited.spend()));
    }

    #[test]
    fn it_knows_when_the_content_is_inside_a_think_block() {
        let mut on_delta = |_: CompletionDelta<'_>| {};
        let mut splitter = StreamSplitter::default();
        assert!(!splitter.inside_think());
        splitter.content("<think>", &mut on_delta);
        assert!(splitter.inside_think());
        splitter.content("Hm.", &mut on_delta);
        assert!(splitter.inside_think());
        splitter.content("</think>Yes.", &mut on_delta);
        assert!(!splitter.inside_think());
    }

    #[test]
    fn reasoning_is_passed_on_before_the_reply_starts() {
        let mut seen = Vec::new();
        let mut on_delta = |delta: CompletionDelta<'_>| seen.push(format!("{delta:?}"));
        let mut splitter = StreamSplitter::default();
        splitter.content("<think>", &mut on_delta);
        splitter.content("First", &mut on_delta);
        assert_eq!(seen, [r#"Reasoning("First")"#]);
    }

    #[test]
    fn engine_reasoning_is_kept_apart_and_trimmed() {
        let mut on_delta = |_: CompletionDelta<'_>| {};
        let mut splitter = StreamSplitter::default();
        splitter.reasoning("\nThinking", &mut on_delta);
        splitter.reasoning(" hard.\n", &mut on_delta);
        splitter.content("Done.", &mut on_delta);
        assert_eq!(
            splitter.finish(false, &mut on_delta),
            (
                "Done.".to_string(),
                Some("Thinking hard.".to_string()),
                None
            )
        );
    }

    fn chord_tool() -> Vec<ToolDefinition> {
        vec![ToolDefinition {
            name: "theory_chord".into(),
            description: "Spell a chord.".into(),
            parameters_schema: r#"{"type":"object","properties":{"symbol":{"type":"string"},"notes":{"type":"array"}}}"#
                .into(),
        }]
    }

    /// What Qwen3 1.7B wrote after its first call failed.
    const BROKEN_CALL: &str = "<tool_call>\n<function=theory_chord>\n<parameter=symbol>Bb13#11</parameter>\n<parameter=notes>[Bb]</notes>\n</function>  \n</tool_call> \n\nWait, the error";

    /// Stream `content` with the chord tool offered.
    fn run_with_tools(content: &str, size: usize) -> (String, Option<(String, String)>, String) {
        let mut shown = String::new();
        let mut on_delta = |delta: CompletionDelta<'_>| {
            if let CompletionDelta::Text(piece) = delta {
                shown.push_str(piece);
            }
        };
        let mut splitter = StreamSplitter::new(&chord_tool());
        let chars: Vec<char> = content.chars().collect();
        for piece in chars.chunks(size) {
            splitter.content(&piece.iter().collect::<String>(), &mut on_delta);
        }
        let (text, _, call) = splitter.finish(false, &mut on_delta);
        (text, call, shown)
    }

    #[test]
    fn a_call_with_a_wrong_closing_tag_is_read_and_not_shown() {
        for size in 1..=BROKEN_CALL.len() {
            let (text, call, shown) = run_with_tools(BROKEN_CALL, size);
            let (name, arguments) = call.expect("a call");
            assert_eq!(name, "theory_chord");
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&arguments).unwrap(),
                serde_json::json!({"symbol": "Bb13#11", "notes": "[Bb]"})
            );
            assert_eq!(
                (text.as_str(), shown.as_str()),
                ("", ""),
                "in pieces of {size}"
            );
        }
    }

    #[test]
    fn a_call_ended_by_the_stop_sequence_is_read_unless_cut_off() {
        let stopped = "<tool_call>\n<function=theory_chord>\n<parameter=symbol>C7</parameter>\n<parameter=notes>[Bb]";
        let (_, call, _) = run_with_tools(stopped, 5);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&call.expect("a call").1).unwrap(),
            serde_json::json!({"symbol": "C7", "notes": "[Bb]"})
        );

        let mut on_delta = |_: CompletionDelta<'_>| {};
        let mut splitter = StreamSplitter::new(&chord_tool());
        splitter.content(stopped, &mut on_delta);
        let (text, _, call) = splitter.finish(true, &mut on_delta);
        assert_eq!((text.as_str(), call), (stopped, None));
    }

    #[test]
    fn broken_call_stops_name_each_parameter_once() {
        let mut tools = chord_tool();
        tools.extend(chord_tool());
        assert_eq!(
            broken_call_stops(&tools),
            ["</notes>\n</function>", "</symbol>\n</function>"]
        );
        assert!(broken_call_stops(&[]).is_empty());
    }

    #[test]
    fn typed_arguments_follow_the_schema_and_the_closing_tag_may_be_missing() {
        let (_, call, _) = run_with_tools(
            "<tool_call><function=theory_chord><parameter=notes>[\"C\",\"E\"]</parameter></function>",
            7,
        );
        assert_eq!(call.expect("a call").1, r#"{"notes":["C","E"]}"#);
    }

    #[test]
    fn replies_that_are_not_a_call_to_an_offered_tool_stay_text() {
        for content in [
            "It is Bb D F Ab C E G.",
            "<tool_call>\n<function=format_disk>\n</function>\n</tool_call>",
            "<tool_call> is the tag models use.",
            "<tool_ca",
        ] {
            for size in [1, 3, 100] {
                let (text, call, shown) = run_with_tools(content, size);
                assert_eq!(call, None, "{content:?}");
                assert_eq!(text, content, "{content:?} in pieces of {size}");
                assert_eq!(shown, content, "{content:?} in pieces of {size}");
            }
        }
    }
}
