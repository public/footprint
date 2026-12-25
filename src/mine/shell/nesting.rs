//! What a shell is still inside at a point of a command line: quotes, substitutions and
//! extglob patterns, nested in each other as deep as they go.
//!
//! The splitter reads one level of quotes, so it cuts `"$(cat "a b")"` into words and may cut
//! it into commands. This follows the same characters and says where such a cut falls, so that
//! a value can be taken whole. A quoted or escaped `$(`, bracket or backtick is only text.
//!
//! What stands in `${…}` is text too, as in `${v#a|b}`, except in a `$(…)` or backticks in it.
//!
//! `@(…)`, `?(…)`, `*(…)`, `+(…)` and `!(…)` are read as the patterns bash takes them for
//! after `shopt -s extglob`, which an earlier line may have run: a pattern's content is text,
//! so its words are part of a value and a `|` in it starts no command. Without extglob,
//! `!(a && b)` runs `a` and `b`: they are then recorded as `unknown`.
//!
//! Where the splitter takes for quoted what a shell does not (`$'a\'b'`, a quote in a comment),
//! it has run words together, and from there on neither where a value ends nor which word is a
//! command can be told.

/// What a word of the split ends inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Within {
    /// Nothing: the word ends there for a shell too.
    Nothing,
    /// A `$(…)`, `=(…)` or backticks: the next word is part of the same value.
    Substitution,
    /// Quotes, `${…}` or an extglob pattern: the split is wrong there, and what was taken for
    /// words or commands is text.
    Quotes,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inside {
    Single,
    /// `$'…'`, where a backslash escapes.
    Ansi,
    Double,
    Paren,
    Brace,
    Backtick,
    /// An extglob pattern, or a bracket in one.
    Glob,
}

/// Fed the line a character at a time.
#[derive(Default)]
pub(super) struct Nesting {
    stack: Vec<Inside>,
    escaped: bool,
    comment: bool,
    /// The character before, `\0` at the start.
    before: char,
    /// The letters of the unquoted word being read.
    letters: String,
    /// Set where this can no longer follow the line: the splitter runs words together, or a
    /// `case` inside a substitution has patterns whose `)` close nothing.
    lost: bool,
    /// Whether a substitution holds the word `case`.
    case: bool,
    /// A heredoc's delimiter while it is read, then until its line ends.
    delimiter: Option<String>,
    delimited: bool,
    /// The line of a heredoc's body being read.
    body: Option<String>,
    /// Whether the body's last line, the delimiter, has been read.
    ended: bool,
    /// Whether the character last read is of a heredoc's body.
    in_body: bool,
}

/// Whether what stands directly inside is text, not words or commands.
fn is_text(inside: &Inside) -> bool {
    matches!(
        inside,
        Inside::Single | Inside::Ansi | Inside::Double | Inside::Brace | Inside::Glob
    )
}

impl Nesting {
    pub(super) fn within(&self) -> Within {
        if self.lost || self.in_body {
            return Within::Quotes;
        }
        match self.stack.last() {
            Some(top) if is_text(top) => Within::Quotes,
            Some(_) => Within::Substitution,
            None => Within::Nothing,
        }
    }

    /// The splitter takes the character just read for quoted. If a shell is out of every
    /// quote and substitution there, the splitter is running words together. (In a comment
    /// or a heredoc's body, it has yet to pass the end of one.)
    pub(super) fn still_quoted(&mut self) {
        self.lost |= self.stack.is_empty() && !self.comment && self.body.is_none();
    }

    pub(super) fn read(&mut self, c: char) {
        if self.in_heredoc(c) {
            return;
        }
        let top = self.stack.last().copied();
        if self.comment {
            if c != '\n' && !(c == '`' && top == Some(Inside::Backtick)) {
                return;
            }
            self.comment = false;
        }
        if self.escaped {
            self.escaped = false;
            // An escaped character is part of a word, and opens nothing after it.
            self.before = 'a';
            return;
        }
        let before = std::mem::replace(&mut self.before, c);
        // `$$` is the shell's process id.
        if before == '$' && c == '$' {
            self.before = 'a';
            return;
        }
        match top {
            Some(Inside::Single) => {
                if c == '\'' {
                    self.stack.pop();
                }
            }
            Some(Inside::Ansi) => match c {
                '\\' => self.escaped = true,
                '\'' => {
                    self.stack.pop();
                }
                _ => {}
            },
            Some(Inside::Double) => match c {
                '\\' => self.escaped = true,
                '"' => {
                    self.stack.pop();
                }
                '`' => self.stack.push(Inside::Backtick),
                '(' if before == '$' => self.stack.push(Inside::Paren),
                '{' if before == '$' => self.stack.push(Inside::Brace),
                _ => {}
            },
            _ => self.unquoted(c, before, top),
        }
    }

    fn unquoted(&mut self, c: char, before: char, top: Option<Inside>) {
        if c.is_alphanumeric() {
            self.letters.push(c);
        } else {
            if top.is_some() && c.is_whitespace() {
                self.case |= self.letters == "case";
                self.lost |= self.case && self.letters == "in";
            }
            self.letters.clear();
        }
        match c {
            '\\' => self.escaped = true,
            '\'' if before == '$' => self.stack.push(Inside::Ansi),
            '\'' => self.stack.push(Inside::Single),
            '"' => self.stack.push(Inside::Double),
            '`' if top == Some(Inside::Backtick) => {
                self.stack.pop();
            }
            '`' => self.stack.push(Inside::Backtick),
            '(' if before == '$' => self.stack.push(Inside::Paren),
            // Directly in `${…}` a `(` is text, as in `${x:-(}`: there bash reads no pattern,
            // and the `+` of `${v:+(}` is the expansion's operator.
            '(' if top == Some(Inside::Brace) => {}
            '(' if top == Some(Inside::Glob) || matches!(before, '@' | '?' | '*' | '+' | '!') => {
                self.stack.push(Inside::Glob);
            }
            '(' if before == '=' || top.is_some() => self.stack.push(Inside::Paren),
            '{' if before == '$' => self.stack.push(Inside::Brace),
            ')' if matches!(top, Some(Inside::Paren | Inside::Glob)) => {
                self.stack.pop();
            }
            '}' if top == Some(Inside::Brace) => {
                self.stack.pop();
            }
            '#' if !matches!(top, Some(Inside::Brace | Inside::Glob))
                && (before.is_whitespace() || matches!(before, '\0' | ';' | '|' | '&' | '(')) =>
            {
                self.comment = true;
            }
            '<' if before == '<' && !self.in_arithmetic() => {
                // The splitter reads a heredoc even in a pattern, and may take its `)`.
                self.lost |= top == Some(Inside::Glob);
                self.delimiter = Some(String::new());
                self.delimited = false;
            }
            _ => {}
        }
    }

    /// Whether this is inside `$((…))`, where `<<` is a shift. A `*(` there looks like a
    /// pattern.
    fn in_arithmetic(&self) -> bool {
        let mut stack = self.stack.as_slice();
        while let [outer @ .., Inside::Glob] = stack {
            stack = outer;
        }
        stack.ends_with(&[Inside::Paren, Inside::Paren])
    }

    /// Whether `c` belongs to a heredoc's delimiter or body, where quotes and brackets are
    /// text. Both are read as the splitter reads them.
    fn in_heredoc(&mut self, c: char) -> bool {
        self.in_body = false;
        let Some(delimiter) = &mut self.delimiter else {
            return false;
        };
        if self.ended {
            (self.body, self.delimiter, self.ended) = (None, None, false);
            self.before = '\n';
            return false;
        }
        if let Some(line) = &mut self.body {
            self.in_body = true;
            if c != '\n' {
                line.push(c);
            } else if line.trim() == delimiter {
                self.ended = true;
            } else {
                line.clear();
            }
            return true;
        }
        if !self.delimited {
            match c {
                // `<<<` is a here-string.
                '<' if delimiter.is_empty() => {
                    self.delimiter = None;
                    self.before = ' ';
                    return true;
                }
                '-' | ' ' if delimiter.is_empty() => return true,
                '\'' | '"' => return true,
                _ if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '>' | '<' | ')') => {
                    if delimiter.is_empty() {
                        self.delimiter = None;
                        return false;
                    }
                    self.delimited = true;
                }
                _ => {
                    delimiter.push(c);
                    return true;
                }
            }
        }
        // The rest of the line is commands still; the body starts after it.
        if c == '\n' {
            self.body = Some(String::new());
        }
        false
    }
}
