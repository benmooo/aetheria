//! Stateful single-line text input with UTF-8 char-safe editing and selection.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Serializable text-input editing action consumed by [`TextInput::apply`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum UiTextAction {
    /// Give keyboard focus to the input.
    Focus,
    /// Remove keyboard focus from the input.
    Blur,
    /// Insert literal text at the caret (replacing the selection); ignored when blurred.
    InsertText {
        /// Text to insert.
        text: String,
    },
    /// Delete the character before the caret or the current selection; ignored when blurred.
    Backspace,
    /// Delete the character after the caret or the current selection; ignored when blurred.
    DeleteForward,
    /// Move the caret one character left (optionally extending selection); ignored when blurred.
    MoveCaretLeft {
        /// Extend selection instead of collapsing it.
        #[serde(default)]
        select: bool,
    },
    /// Move the caret one character right (optionally extending selection); ignored when blurred.
    MoveCaretRight {
        /// Extend selection instead of collapsing it.
        #[serde(default)]
        select: bool,
    },
    /// Move the caret to the start of the text (optionally extending selection).
    MoveCaretHome {
        /// Extend selection instead of collapsing it.
        #[serde(default)]
        select: bool,
    },
    /// Move the caret to the end of the text (optionally extending selection).
    MoveCaretEnd {
        /// Extend selection instead of collapsing it.
        #[serde(default)]
        select: bool,
    },
    /// Select the entire text.
    SelectAll,
    /// Clear the text programmatically.
    Clear,
    /// Replace the text programmatically (clamped to `max_length`).
    SetText {
        /// New raw text value.
        text: String,
    },
    /// Copy the current selection to the clipboard without mutating state.
    Copy,
    /// Copy and remove the current selection.
    Cut,
}

/// Events emitted when a [`TextInput`] processes an interaction.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TextInputEvent {
    /// Input gained keyboard focus.
    Focused,
    /// Input lost keyboard focus.
    Blurred,
    /// Text value changed.
    ValueChanged {
        /// Resulting raw stored text.
        value: String,
        /// Resulting caret char index.
        caret: usize,
    },
    /// Caret moved without a selection change.
    CaretMoved {
        /// New caret char index.
        caret: usize,
    },
    /// Selection range or anchor changed.
    SelectionChanged {
        /// Selection anchor char index (`None` when collapsed).
        anchor: Option<usize>,
        /// Caret char index (active end of selection).
        caret: usize,
    },
    /// Selection was copied to the clipboard.
    ClipboardCopied {
        /// Copied text content.
        text: String,
    },
}

/// Stateful single-line text input.
///
/// Indices (`caret`, `selection_anchor`, ranges) are UTF-8 **char** indices, so editing
/// operations can never split a multi-byte codepoint.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextInput {
    /// Raw stored text value.
    pub text: String,
    /// Caret position as a UTF-8 char index in `0..=char_count`.
    pub caret: usize,
    /// Selection anchor char index when a selection is active; `None` when collapsed.
    pub selection_anchor: Option<usize>,
    /// Optional maximum length in Unicode scalar values (chars).
    pub max_length: Option<usize>,
    /// Whether the input currently holds keyboard focus.
    pub focused: bool,
    /// When `true`, [`TextInput::display_text`] masks characters as `*`.
    pub password: bool,
}

impl Default for TextInput {
    fn default() -> Self {
        Self::new("")
    }
}

impl TextInput {
    /// Creates an unfocused input with `text` and caret at the end.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let caret = text.chars().count();
        Self {
            text,
            caret,
            selection_anchor: None,
            max_length: None,
            focused: false,
            password: false,
        }
    }

    /// Sets the maximum length in chars, truncating existing text and normalizing indices.
    #[must_use]
    pub fn with_max_length(mut self, max_length: Option<usize>) -> Self {
        self.max_length = max_length;
        self.normalize();
        self
    }

    /// Enables or disables password masking.
    #[must_use]
    pub const fn with_password(mut self, password: bool) -> Self {
        self.password = password;
        self
    }

    /// Truncates text to `max_length` chars and clamps caret/anchor to valid char indices.
    pub fn normalize(&mut self) {
        if let Some(max) = self.max_length {
            let count = self.text.chars().count();
            if count > max {
                let byte_end = self
                    .text
                    .char_indices()
                    .nth(max)
                    .map_or(self.text.len(), |(idx, _)| idx);
                self.text.truncate(byte_end);
            }
        }
        let count = self.char_count();
        self.caret = self.caret.min(count);
        self.selection_anchor = self.selection_anchor.map(|a| a.min(count));
    }

    /// Number of Unicode scalar values currently stored.
    #[inline]
    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    /// Converts a char index into a UTF-8 byte index in `text`, clamped to `text.len()`.
    #[must_use]
    pub fn byte_index_of_char(&self, char_index: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_index)
            .map_or(self.text.len(), |(idx, _)| idx)
    }

    /// Byte index of the current caret.
    #[inline]
    pub fn caret_byte_index(&self) -> usize {
        self.byte_index_of_char(self.caret)
    }

    /// Returns the sorted `(start, end)` char range when a non-empty selection is active.
    #[must_use]
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.selection_anchor?;
        if anchor == self.caret {
            None
        } else if anchor < self.caret {
            Some((anchor, self.caret))
        } else {
            Some((self.caret, anchor))
        }
    }

    /// Returns the currently selected text (raw, unmasked).
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        let start_b = self.byte_index_of_char(start);
        let end_b = self.byte_index_of_char(end);
        self.text.get(start_b..end_b).map(ToOwned::to_owned)
    }

    /// Returns masked text when `password` is enabled, otherwise the raw text.
    #[must_use]
    pub fn display_text(&self) -> String {
        if self.password {
            "*".repeat(self.char_count())
        } else {
            self.text.clone()
        }
    }

    /// Focuses or blurs the input, emitting the corresponding event when state changes.
    pub fn set_focused(&mut self, focused: bool) -> Vec<TextInputEvent> {
        if self.focused == focused {
            return Vec::new();
        }
        self.focused = focused;
        vec![if focused {
            TextInputEvent::Focused
        } else {
            TextInputEvent::Blurred
        }]
    }

    /// Gives keyboard focus to the input.
    pub fn focus(&mut self) -> Vec<TextInputEvent> {
        self.set_focused(true)
    }

    /// Removes keyboard focus from the input.
    pub fn blur(&mut self) -> Vec<TextInputEvent> {
        self.set_focused(false)
    }

    /// Dispatches a serializable [`UiTextAction`].
    pub fn apply(&mut self, action: &UiTextAction) -> Vec<TextInputEvent> {
        match action {
            UiTextAction::Focus => self.focus(),
            UiTextAction::Blur => self.blur(),
            UiTextAction::InsertText { text } => self.insert_text(text),
            UiTextAction::Backspace => self.backspace(),
            UiTextAction::DeleteForward => self.delete_forward(),
            UiTextAction::MoveCaretLeft { select } => self.move_caret_left(*select),
            UiTextAction::MoveCaretRight { select } => self.move_caret_right(*select),
            UiTextAction::MoveCaretHome { select } => self.move_caret_home(*select),
            UiTextAction::MoveCaretEnd { select } => self.move_caret_end(*select),
            UiTextAction::SelectAll => self.select_all(),
            UiTextAction::Clear => self.clear(),
            UiTextAction::SetText { text } => self.set_text(text),
            UiTextAction::Copy => self.copy(),
            UiTextAction::Cut => self.cut(),
        }
    }

    /// Inserts `text` at the caret (replacing any selection), honoring `max_length`.
    /// Ignored when the input is not focused.
    pub fn insert_text(&mut self, text: &str) -> Vec<TextInputEvent> {
        if !self.focused {
            return Vec::new();
        }
        let (start, end, had_selection) = match self.selection() {
            Some((s, e)) => (s, e, true),
            None => (self.caret, self.caret, false),
        };
        let count = self.char_count();
        let after_selection = count.saturating_sub(end.saturating_sub(start));
        let allowed = match self.max_length {
            Some(max) => max.saturating_sub(after_selection),
            None => usize::MAX,
        };
        let inserted: String = text.chars().take(allowed).collect();
        if inserted.is_empty() && !had_selection {
            return Vec::new();
        }
        let start_b = self.byte_index_of_char(start);
        let end_b = self.byte_index_of_char(end);
        self.text.replace_range(start_b..end_b, &inserted);
        let inserted_chars = inserted.chars().count();
        self.caret = start + inserted_chars;
        self.selection_anchor = None;
        vec![TextInputEvent::ValueChanged {
            value: self.text.clone(),
            caret: self.caret,
        }]
    }

    /// Deletes the active selection or the character before the caret. Ignored when blurred.
    pub fn backspace(&mut self) -> Vec<TextInputEvent> {
        if !self.focused {
            return Vec::new();
        }
        let (start, end) = match self.selection() {
            Some(range) => range,
            None => {
                if self.caret == 0 {
                    return Vec::new();
                }
                (self.caret - 1, self.caret)
            }
        };
        self.delete_char_range(start, end)
    }

    /// Deletes the active selection or the character after the caret. Ignored when blurred.
    pub fn delete_forward(&mut self) -> Vec<TextInputEvent> {
        if !self.focused {
            return Vec::new();
        }
        let (start, end) = match self.selection() {
            Some(range) => range,
            None => {
                if self.caret >= self.char_count() {
                    return Vec::new();
                }
                (self.caret, self.caret + 1)
            }
        };
        self.delete_char_range(start, end)
    }

    /// Moves the caret left, optionally extending the selection. Ignored when blurred.
    pub fn move_caret_left(&mut self, select: bool) -> Vec<TextInputEvent> {
        if !self.focused {
            return Vec::new();
        }
        let target = if !select {
            match self.selection() {
                Some((start, _)) => start,
                None => self.caret.saturating_sub(1),
            }
        } else {
            self.caret.saturating_sub(1)
        };
        self.move_caret_to(target, select)
    }

    /// Moves the caret right, optionally extending the selection. Ignored when blurred.
    pub fn move_caret_right(&mut self, select: bool) -> Vec<TextInputEvent> {
        if !self.focused {
            return Vec::new();
        }
        let count = self.char_count();
        let target = if !select {
            match self.selection() {
                Some((_, end)) => end,
                None => self.caret.saturating_add(1).min(count),
            }
        } else {
            self.caret.saturating_add(1).min(count)
        };
        self.move_caret_to(target, select)
    }

    /// Moves the caret to the start of the text, optionally extending the selection.
    pub fn move_caret_home(&mut self, select: bool) -> Vec<TextInputEvent> {
        if !self.focused {
            return Vec::new();
        }
        self.move_caret_to(0, select)
    }

    /// Moves the caret to the end of the text, optionally extending the selection.
    pub fn move_caret_end(&mut self, select: bool) -> Vec<TextInputEvent> {
        if !self.focused {
            return Vec::new();
        }
        let target = self.char_count();
        self.move_caret_to(target, select)
    }

    /// Selects the whole text value. Ignored when blurred.
    pub fn select_all(&mut self) -> Vec<TextInputEvent> {
        if !self.focused {
            return Vec::new();
        }
        let old_anchor = self.selection_anchor;
        let old_caret = self.caret;
        self.selection_anchor = Some(0);
        self.caret = self.char_count();
        if old_anchor == self.selection_anchor && old_caret == self.caret {
            return Vec::new();
        }
        vec![TextInputEvent::SelectionChanged {
            anchor: self.selection_anchor,
            caret: self.caret,
        }]
    }

    /// Replaces the text programmatically (clamped to `max_length`), caret at end.
    pub fn set_text(&mut self, text: &str) -> Vec<TextInputEvent> {
        let old_text = self.text.clone();
        let old_caret = self.caret;
        self.text = match self.max_length {
            Some(max) => text.chars().take(max).collect(),
            None => text.to_string(),
        };
        self.caret = self.char_count();
        self.selection_anchor = None;
        if self.text != old_text {
            vec![TextInputEvent::ValueChanged {
                value: self.text.clone(),
                caret: self.caret,
            }]
        } else if self.caret != old_caret {
            vec![TextInputEvent::CaretMoved { caret: self.caret }]
        } else {
            Vec::new()
        }
    }

    /// Clears the text programmatically and resets caret/selection.
    pub fn clear(&mut self) -> Vec<TextInputEvent> {
        let had_state = !self.text.is_empty() || self.caret != 0 || self.selection_anchor.is_some();
        if !had_state {
            return Vec::new();
        }
        self.text.clear();
        self.caret = 0;
        self.selection_anchor = None;
        vec![TextInputEvent::ValueChanged {
            value: String::new(),
            caret: 0,
        }]
    }

    /// Copies the selected text to the clipboard. Ignored when blurred or nothing selected.
    pub fn copy(&self) -> Vec<TextInputEvent> {
        if !self.focused {
            return Vec::new();
        }
        match self.selected_text() {
            Some(text) => vec![TextInputEvent::ClipboardCopied { text }],
            None => Vec::new(),
        }
    }

    /// Copies and deletes the selected text. Ignored when blurred or nothing selected.
    pub fn cut(&mut self) -> Vec<TextInputEvent> {
        if !self.focused {
            return Vec::new();
        }
        let Some((start, end)) = self.selection() else {
            return Vec::new();
        };
        let text = self.selected_text().unwrap_or_default();
        let mut events = vec![TextInputEvent::ClipboardCopied { text }];
        events.extend(self.delete_char_range(start, end));
        events
    }

    fn move_caret_to(&mut self, target: usize, select: bool) -> Vec<TextInputEvent> {
        let target = target.min(self.char_count());
        let old_caret = self.caret;
        let old_anchor = self.selection_anchor;
        if select {
            self.selection_anchor = Some(old_anchor.unwrap_or(old_caret));
            self.caret = target;
            if old_caret == self.caret && old_anchor == self.selection_anchor {
                return Vec::new();
            }
            vec![TextInputEvent::SelectionChanged {
                anchor: self.selection_anchor,
                caret: self.caret,
            }]
        } else {
            self.selection_anchor = None;
            self.caret = target;
            if old_caret == self.caret && old_anchor.is_none() {
                return Vec::new();
            }
            vec![TextInputEvent::CaretMoved { caret: self.caret }]
        }
    }

    fn delete_char_range(&mut self, start: usize, end: usize) -> Vec<TextInputEvent> {
        if start >= end {
            return Vec::new();
        }
        let start_b = self.byte_index_of_char(start);
        let end_b = self.byte_index_of_char(end);
        let old_caret = self.caret;
        let old_anchor = self.selection_anchor;
        self.text.replace_range(start_b..end_b, "");
        self.caret = start.min(self.char_count());
        self.selection_anchor = None;
        if self.caret == old_caret && old_anchor.is_none() && start == end {
            return Vec::new();
        }
        vec![TextInputEvent::ValueChanged {
            value: self.text.clone(),
            caret: self.caret,
        }]
    }
}
