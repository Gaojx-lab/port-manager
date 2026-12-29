//! 独立纯 Rust 多槽位文本输入状态机（参考 Velt `components/text_input.rs`）。
//! 不依赖 Win32、Direct2D 或应用动作枚举，支持 UTF-8 字符边界、光标移动、选区与剪贴板交互。

pub const CARET_END: usize = usize::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputSlot {
    Palette = 0,
    HomeSearch = 1,
    ProjSearch = 2,
    ScriptSearch = 3,
    PortSearch = 4,
    QuickPort = 5,
    FileLockPath = 6,
    PurityCustomProxy = 7,
    PurityV2Search = 8,
    PurityV2Dir = 9,
    PurityAbuseKey = 10,
    PurityIpqsKey = 11,
    LogFilter = 12,
    FormField0 = 13,
    FormField1 = 14,
    FormField2 = 15,
    FormField3 = 16,
    FormField4 = 17,
    FormField5 = 18,
    FormField6 = 19,
    FormField7 = 20,
    ProcSearch = 21,
    StartupSearch = 22,
    ServiceSearch = 23,
}

impl InputSlot {
    pub const COUNT: usize = 24;

    pub const fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaretMove {
    Left,
    Right,
    Home,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextField {
    caret: usize,
    sel_anchor: Option<usize>,
    selected_all: bool,
}

impl Default for TextField {
    fn default() -> Self {
        Self::new()
    }
}

impl TextField {
    pub const fn new() -> Self {
        Self {
            caret: CARET_END,
            sel_anchor: None,
            selected_all: false,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn caret_in(&self, text: &str) -> usize {
        if self.caret == CARET_END {
            text.len()
        } else {
            clamp_char_boundary(text, self.caret)
        }
    }

    pub fn selection_range(&self, text: &str) -> Option<(usize, usize)> {
        if self.selected_all && !text.is_empty() {
            return Some((0, text.len()));
        }
        let anchor = clamp_char_boundary(text, self.sel_anchor?);
        let caret = self.caret_in(text);
        if anchor == caret {
            None
        } else if anchor < caret {
            Some((anchor, caret))
        } else {
            Some((caret, anchor))
        }
    }

    pub fn clear_selection(&mut self) {
        self.sel_anchor = None;
        self.selected_all = false;
    }

    pub fn select_all(&mut self, text: &str) {
        self.caret = text.len();
        if text.is_empty() {
            self.sel_anchor = None;
            self.selected_all = false;
        } else {
            self.sel_anchor = Some(0);
            self.selected_all = true;
        }
    }

    pub fn selected_text<'a>(&self, text: &'a str) -> &'a str {
        match self.selection_range(text) {
            Some((s, e)) => &text[s..e],
            None => "",
        }
    }

    pub fn delete_selection(&mut self, text: &mut String) -> bool {
        let Some((s, e)) = self.selection_range(text) else {
            return false;
        };
        text.replace_range(s..e, "");
        self.caret = s;
        self.clear_selection();
        true
    }

    pub fn insert_str(&mut self, text: &mut String, insert: &str) {
        let cleaned = insert.replace(['\r', '\n'], " ");
        if self.selection_range(text).is_some() {
            self.delete_selection(text);
        }
        let pos = self.caret_in(text);
        text.insert_str(pos, &cleaned);
        self.caret = pos + cleaned.len();
        self.clear_selection();
    }

    pub fn insert_char(&mut self, text: &mut String, ch: char) {
        if ch.is_control() {
            return;
        }
        if self.selection_range(text).is_some() {
            self.delete_selection(text);
        }
        let pos = self.caret_in(text);
        text.insert(pos, ch);
        self.caret = pos + ch.len_utf8();
        self.clear_selection();
    }

    pub fn pop_char(&mut self, text: &mut String) -> bool {
        if self.delete_selection(text) {
            return true;
        }
        let pos = self.caret_in(text);
        if pos == 0 {
            return false;
        }
        let prev = prev_char_boundary(text, pos);
        text.replace_range(prev..pos, "");
        self.caret = prev;
        self.clear_selection();
        true
    }

    pub fn delete_forward(&mut self, text: &mut String) -> bool {
        if self.delete_selection(text) {
            return true;
        }
        let pos = self.caret_in(text);
        if pos >= text.len() {
            return false;
        }
        let next = next_char_boundary(text, pos);
        text.replace_range(pos..next, "");
        self.caret = pos;
        self.clear_selection();
        true
    }

    pub fn cut_selection(&mut self, text: &mut String) -> String {
        let selected = self.selected_text(text).to_owned();
        if !selected.is_empty() {
            self.delete_selection(text);
        }
        selected
    }

    pub fn move_caret(&mut self, text: &str, mv: CaretMove, extend_sel: bool) {
        let cur = self.caret_in(text);
        if extend_sel {
            if self.sel_anchor.is_none() {
                self.sel_anchor = Some(cur);
            }
            self.selected_all = false;
        } else if let Some((s, e)) = self.selection_range(text) {
            self.clear_selection();
            self.caret = match mv {
                CaretMove::Left | CaretMove::Home => s,
                CaretMove::Right | CaretMove::End => e,
            };
            return;
        }

        let next = match mv {
            CaretMove::Left => prev_char_boundary(text, cur),
            CaretMove::Right => next_char_boundary(text, cur),
            CaretMove::Home => 0,
            CaretMove::End => text.len(),
        };
        self.caret = next;
        if !extend_sel {
            self.clear_selection();
        } else if self.sel_anchor == Some(next) {
            self.clear_selection();
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextInputManager {
    focused: Option<InputSlot>,
    fields: [TextField; InputSlot::COUNT],
}

impl Default for TextInputManager {
    fn default() -> Self {
        Self {
            focused: None,
            fields: [TextField::new(); InputSlot::COUNT],
        }
    }
}

impl TextInputManager {
    pub fn focused(&self) -> Option<InputSlot> {
        self.focused
    }

    pub fn focus(&mut self, slot: InputSlot) {
        if self.focused != Some(slot) {
            for f in &mut self.fields {
                f.clear_selection();
            }
            self.fields[slot.index()].caret = CARET_END;
            self.focused = Some(slot);
        }
    }

    pub fn blur(&mut self) {
        for f in &mut self.fields {
            f.clear_selection();
        }
        self.focused = None;
    }

    pub fn field(&self, slot: InputSlot) -> &TextField {
        &self.fields[slot.index()]
    }

    pub fn field_mut(&mut self, slot: InputSlot) -> &mut TextField {
        &mut self.fields[slot.index()]
    }
}

pub fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    let mut i = idx;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = clamp_char_boundary(s, idx);
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = clamp_char_boundary(s, idx);
    if i >= s.len() {
        return s.len();
    }
    i += 1;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}
