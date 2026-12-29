//! Turning a streamed turn's chunks into live deltas and the finished parts.

use super::types::CompletionDelta;

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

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
}

impl StreamSplitter {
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
        self.text(&reply, on_delta);
    }

    /// Flush what was held and return `(reply, reasoning)`.
    pub(crate) fn finish(
        mut self,
        on_delta: &mut impl FnMut(CompletionDelta<'_>),
    ) -> (String, Option<String>) {
        let rest = std::mem::take(&mut self.pending);
        match self.think {
            Think::Inside => self.reasoning(&rest, on_delta),
            Think::Undecided | Think::After => self.text(&rest, on_delta),
        }
        let reasoning = self.reasoning.text;
        (self.text.text, (!reasoning.is_empty()).then_some(reasoning))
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
        let finished = splitter.finish(&mut on_delta);
        (finished, text, reasoning)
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
            splitter.finish(&mut on_delta),
            ("Done.".to_string(), Some("Thinking hard.".to_string()))
        );
    }
}
