//! Splitting a command line into simple commands and their words, as a shell would, well
//! enough to classify them: quotes, escapes, pipes, separators, redirections and heredocs.

use std::iter::Peekable;
use std::str::Chars;

use super::nesting::{Nesting, Within};

/// Split a command line into simple commands (separated by `|`, `&&`, `||`, `;` and
/// newlines), each a list of words with quotes removed. Redirections stay as words (`>`,
/// `>>`, `<`, `2>&1`). Heredoc bodies and `$(…)` contents are not interpreted.
pub fn split(line: &str) -> Vec<Vec<String>> {
    split_simple(line).into_iter().map(|c| c.words).collect()
}

/// As `split`, with each command marked when it reads the previous one's output (it follows a
/// single `|`).
pub fn split_piped(line: &str) -> Vec<(Vec<String>, bool)> {
    split_simple(line)
        .into_iter()
        .map(|c| (c.words, c.piped))
        .collect()
}

/// One simple command of a command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Simple {
    pub words: Vec<String>,
    /// Whether it reads the previous command's output (it follows a single `|`).
    pub piped: bool,
    /// The body of a heredoc it reads (`<<EOF` … `EOF`), without the delimiter's line: its
    /// input, not commands.
    pub heredoc: Option<String>,
    /// For each word, what a shell is still inside where it ends.
    pub(crate) within: Vec<Within>,
}

/// As `split`, with each command's pipe mark and heredoc body.
pub fn split_simple(line: &str) -> Vec<Simple> {
    let mut lexer = Lexer {
        chars: Source {
            chars: line.chars().peekable(),
            nesting: Nesting::default(),
        },
        commands: Vec::new(),
        piped: false,
        words: Vec::new(),
        within: Vec::new(),
        in_quotes: false,
        word: String::new(),
        has_word: false,
        heredoc: None,
    };
    while let Some(c) = lexer.chars.next() {
        match c {
            '\'' => lexer.single_quoted(),
            '"' => lexer.double_quoted(),
            '\\' => lexer.escaped(),
            ' ' | '\t' => lexer.end_word(),
            '\n' | ';' => lexer.separator(c),
            '|' | '&' => lexer.operator(c),
            '<' if lexer.chars.peek() == Some(&'<') => lexer.heredoc_or_string(),
            '>' | '<' => lexer.redirection(c),
            _ => lexer.push(c),
        }
    }
    lexer.end_command(false);
    lexer.commands
}

/// The line's characters, each one also read for what it opens or closes.
struct Source<'a> {
    chars: Peekable<Chars<'a>>,
    nesting: Nesting,
}

impl Iterator for Source<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        let c = self.chars.next()?;
        self.nesting.read(c);
        Some(c)
    }
}

impl Source<'_> {
    fn peek(&mut self) -> Option<&char> {
        self.chars.peek()
    }

    fn next_if(&mut self, want: impl Fn(char) -> bool) -> Option<char> {
        match self.peek() {
            Some(&c) if want(c) => self.next(),
            _ => None,
        }
    }
}

/// The state of reading one command line.
struct Lexer<'a> {
    chars: Source<'a>,
    commands: Vec<Simple>,
    /// Whether the command being read follows a `|`.
    piped: bool,
    words: Vec<String>,
    within: Vec<Within>,
    /// Whether the command being read was cut off inside quotes: it is no command at all, and
    /// each of its words is text of a value.
    in_quotes: bool,
    word: String,
    /// Whether a word has started (`''` is an empty word, not none).
    has_word: bool,
    /// A heredoc's delimiter, once `<<WORD` is seen, and the index the command reading it
    /// has (or will have) in `commands`: its body (the lines after this one, up to the
    /// delimiter) is that command's input, not commands.
    heredoc: Option<(String, usize)>,
}

impl Lexer<'_> {
    fn push(&mut self, c: char) {
        self.word.push(c);
        self.has_word = true;
    }

    fn end_word(&mut self) {
        if self.has_word {
            self.words.push(std::mem::take(&mut self.word));
            self.within.push(if self.in_quotes {
                Within::Quotes
            } else {
                self.chars.nesting.within()
            });
            self.has_word = false;
        }
    }

    /// End the command being read; the next one follows a pipe when `piped`.
    fn end_command(&mut self, piped: bool) {
        self.end_word();
        if self.words.is_empty()
            && let Some((_, owner)) = &mut self.heredoc
            && *owner == self.commands.len()
        {
            // A heredoc on no command reads into nothing.
            *owner = usize::MAX;
        }
        if !self.words.is_empty() {
            self.commands.push(Simple {
                words: std::mem::take(&mut self.words),
                piped: self.piped,
                heredoc: None,
                within: std::mem::take(&mut self.within),
            });
        }
        self.piped = piped;
        self.in_quotes = self.chars.nesting.within() == Within::Quotes;
    }

    fn single_quoted(&mut self) {
        self.has_word = true;
        while let Some(n) = self.chars.next() {
            if n == '\'' {
                break;
            }
            self.chars.nesting.still_quoted();
            self.word.push(n);
        }
    }

    fn double_quoted(&mut self) {
        self.has_word = true;
        while let Some(n) = self.chars.next() {
            if n != '"' {
                self.chars.nesting.still_quoted();
            }
            match n {
                '"' => break,
                // In double quotes a backslash only escapes $ ` " \ and a newline.
                '\\' => match self.chars.next() {
                    Some(e @ ('$' | '`' | '"' | '\\')) => self.word.push(e),
                    Some('\n') => {}
                    Some(e) => {
                        self.word.push('\\');
                        self.word.push(e);
                    }
                    None => self.word.push('\\'),
                },
                _ => self.word.push(n),
            }
        }
    }

    fn escaped(&mut self) {
        if let Some(n) = self.chars.next()
            && n != '\n'
        {
            self.push(n);
        }
    }

    /// `;` or a newline: the end of a command, and after a newline any heredoc body.
    fn separator(&mut self, c: char) {
        self.end_command(false);
        if c == '\n'
            && let Some((delimiter, owner)) = self.heredoc.take()
        {
            let body = self.heredoc_body(&delimiter);
            if let Some(cmd) = self.commands.get_mut(owner) {
                cmd.heredoc = Some(body);
            }
        }
    }

    /// Read a heredoc's body, through the delimiter's line.
    fn heredoc_body(&mut self, delimiter: &str) -> String {
        let mut body = String::new();
        loop {
            let mut body_line = String::new();
            for n in self.chars.by_ref() {
                if n == '\n' {
                    break;
                }
                body_line.push(n);
            }
            if body_line.trim() == delimiter {
                break;
            }
            body.push_str(&body_line);
            body.push('\n');
            if self.chars.peek().is_none() {
                break;
            }
        }
        body
    }

    /// `|`, `||`, `&&` end a command; `&` alone backgrounds it; `2>&1` stays a word.
    fn operator(&mut self, c: char) {
        if c == '&' && self.word.ends_with('>') {
            self.push(c);
            return;
        }
        let doubled = self.chars.peek() == Some(&c);
        if doubled {
            self.chars.next();
        }
        self.end_command(c == '|' && !doubled);
    }

    /// After `<<`: a here-string (`<<<`), whose word follows as for any redirection, or a
    /// heredoc, whose delimiter is remembered.
    fn heredoc_or_string(&mut self) {
        self.chars.next();
        if self.chars.peek() == Some(&'<') {
            self.chars.next();
            self.end_word();
            self.words.push("<<<".into());
            self.within.push(self.chars.nesting.within());
            return;
        }
        if self.chars.peek() == Some(&'-') {
            self.chars.next();
        }
        while self.chars.peek() == Some(&' ') {
            self.chars.next();
        }
        let mut delimiter = String::new();
        while let Some(&n) = self.chars.peek() {
            if n.is_whitespace() || matches!(n, ';' | '|' | '&' | '>' | '<') {
                break;
            }
            if n != '\'' && n != '"' {
                delimiter.push(n);
            }
            self.chars.next();
        }
        if !delimiter.is_empty() {
            self.heredoc = Some((delimiter, self.commands.len()));
        }
    }

    /// A redirection is its own word, with any digits before it (`2>`, `>>`, `2>&1`).
    fn redirection(&mut self, c: char) {
        let digits = !self.word.is_empty() && self.word.chars().all(|d| d.is_ascii_digit());
        if !digits {
            self.end_word();
        }
        self.word.push(c);
        if let Some(n) = self.chars.next_if(|d| d == '>') {
            self.word.push(n);
        }
        if let Some(n) = self.chars.next_if(|d| d == '&') {
            self.word.push(n);
            while let Some(d) = self.chars.next_if(|d| d.is_ascii_digit() || d == '-') {
                self.word.push(d);
            }
        }
        self.has_word = true;
        self.end_word();
    }
}
