//! Splitting a command line into simple commands and their words, as a shell would, well
//! enough to classify them: quotes, escapes, pipes, separators, redirections and heredocs.

use std::iter::Peekable;
use std::str::Chars;

/// Split a command line into simple commands (separated by `|`, `&&`, `||`, `;` and
/// newlines), each a list of words with quotes removed. Redirections stay as words (`>`,
/// `>>`, `<`, `2>&1`). Heredoc bodies and `$(…)` contents are not interpreted.
pub fn split(line: &str) -> Vec<Vec<String>> {
    split_piped(line)
        .into_iter()
        .map(|(words, _)| words)
        .collect()
}

/// As `split`, with each command marked when it reads the previous one's output (it follows a
/// single `|`).
pub fn split_piped(line: &str) -> Vec<(Vec<String>, bool)> {
    let mut lexer = Lexer {
        chars: line.chars().peekable(),
        commands: Vec::new(),
        piped: false,
        words: Vec::new(),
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

/// The state of reading one command line.
struct Lexer<'a> {
    chars: Peekable<Chars<'a>>,
    commands: Vec<(Vec<String>, bool)>,
    /// Whether the command being read follows a `|`.
    piped: bool,
    words: Vec<String>,
    word: String,
    /// Whether a word has started (`''` is an empty word, not none).
    has_word: bool,
    /// A heredoc's delimiter, once `<<WORD` is seen: its body (the lines after this one, up
    /// to the delimiter) is input, not commands.
    heredoc: Option<String>,
}

impl Lexer<'_> {
    fn push(&mut self, c: char) {
        self.word.push(c);
        self.has_word = true;
    }

    fn end_word(&mut self) {
        if self.has_word {
            self.words.push(std::mem::take(&mut self.word));
            self.has_word = false;
        }
    }

    /// End the command being read; the next one follows a pipe when `piped`.
    fn end_command(&mut self, piped: bool) {
        self.end_word();
        if !self.words.is_empty() {
            self.commands
                .push((std::mem::take(&mut self.words), self.piped));
        }
        self.piped = piped;
    }

    fn single_quoted(&mut self) {
        self.has_word = true;
        for n in self.chars.by_ref() {
            if n == '\'' {
                break;
            }
            self.word.push(n);
        }
    }

    fn double_quoted(&mut self) {
        self.has_word = true;
        while let Some(n) = self.chars.next() {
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
            && let Some(delimiter) = self.heredoc.take()
        {
            self.skip_heredoc_body(&delimiter);
        }
    }

    /// Skip a heredoc's body, through the delimiter's line.
    fn skip_heredoc_body(&mut self, delimiter: &str) {
        loop {
            let mut body_line = String::new();
            for n in self.chars.by_ref() {
                if n == '\n' {
                    break;
                }
                body_line.push(n);
            }
            if body_line.trim() == delimiter || self.chars.peek().is_none() {
                break;
            }
        }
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
            self.heredoc = Some(delimiter);
        }
    }

    /// A redirection is its own word, with any digits before it (`2>`, `>>`, `2>&1`).
    fn redirection(&mut self, c: char) {
        let digits = !self.word.is_empty() && self.word.chars().all(|d| d.is_ascii_digit());
        if !digits {
            self.end_word();
        }
        self.word.push(c);
        if let Some(n) = self.chars.next_if_eq(&'>') {
            self.word.push(n);
        }
        if let Some(n) = self.chars.next_if_eq(&'&') {
            self.word.push(n);
            while let Some(d) = self.chars.next_if(|d| d.is_ascii_digit() || *d == '-') {
                self.word.push(d);
            }
        }
        self.has_word = true;
        self.end_word();
    }
}
