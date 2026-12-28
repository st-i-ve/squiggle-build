//! Colours for code. A small scanner of our own instead of a grammar engine: it adds a few
//! kilobytes, needs no start-up work, and looks at one block at a time. It knows comments,
//! strings, numbers, keywords, calls and types, not the meaning of the code.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Plain,
    Rust,
    JavaScript,
    TypeScript,
    Python,
    Json,
    Html,
    Css,
    Sql,
    Bash,
    C,
    Cpp,
    CSharp,
    Go,
    Java,
    Php,
    Yaml,
    Toml,
    Mermaid,
    Latex,
}

use Language as L;

/// The language, its name in the page file, its name on the screen and other names for it.
const LANGUAGES: &[(L, &str, &str, &[&str])] = &[
    (L::Plain, "plain", "Plain text", &["text", "txt"]),
    (L::Bash, "bash", "Bash", &["sh", "shell", "zsh"]),
    (L::C, "c", "C", &["h"]),
    (L::Cpp, "cpp", "C++", &["c++", "cc", "hpp"]),
    (L::CSharp, "csharp", "C#", &["cs", "c#"]),
    (L::Css, "css", "CSS", &["scss", "less"]),
    (L::Go, "go", "Go", &["golang"]),
    (L::Html, "html", "HTML", &["xml", "svg", "vue"]),
    (L::Java, "java", "Java", &["kotlin", "kt"]),
    (L::JavaScript, "javascript", "JavaScript", &["js", "jsx", "mjs"]),
    (L::Json, "json", "JSON", &["jsonc", "json5"]),
    (L::Latex, "latex", "LaTeX", &["tex"]),
    (L::Mermaid, "mermaid", "Mermaid diagram", &["mmd"]),
    (L::Php, "php", "PHP", &[]),
    (L::Python, "python", "Python", &["py"]),
    (L::Rust, "rust", "Rust", &["rs"]),
    (L::Sql, "sql", "SQL", &["mysql", "sqlite", "postgres"]),
    (L::Toml, "toml", "TOML", &["ini"]),
    (L::TypeScript, "typescript", "TypeScript", &["ts", "tsx"]),
    (L::Yaml, "yaml", "YAML", &["yml"]),
];

impl Language {
    pub fn all() -> impl Iterator<Item = Language> {
        LANGUAGES.iter().map(|row| row.0)
    }

    /// Unknown names give `Plain`.
    pub fn from_name(name: &str) -> Language {
        let name = name.to_ascii_lowercase();
        LANGUAGES
            .iter()
            .find(|row| row.1 == name || row.3.contains(&name.as_str()))
            .map_or(L::Plain, |row| row.0)
    }

    fn row(self) -> &'static (L, &'static str, &'static str, &'static [&'static str]) {
        LANGUAGES.iter().find(|row| row.0 == self).unwrap_or(&LANGUAGES[0])
    }

    /// Its keywords and the names of its fixed values.
    pub fn words(self) -> impl Iterator<Item = &'static str> {
        let rules = rules(self);
        rules.keywords.split_whitespace().chain(rules.literals.split_whitespace())
    }

    pub fn name(self) -> &'static str {
        self.row().1
    }

    pub fn label(self) -> &'static str {
        self.row().2
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Keyword,
    Comment,
    Str,
    /// Numbers, true, false, null.
    Number,
    Function,
    Type,
    Tag,
    /// Attributes, object keys, CSS properties.
    Property,
    Operator,
}

struct Rules {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    /// Quotes that may run over line ends.
    long_quotes: &'static [&'static str],
    keywords: &'static str,
    literals: &'static str,
    /// Names that start with a capital letter are types.
    capitals: bool,
    ignore_case: bool,
}

const BASE: Rules = Rules {
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: "\"'",
    long_quotes: &[],
    keywords: "",
    literals: "true false null",
    capitals: true,
    ignore_case: false,
};

const JS: &str = "async await break case catch class const continue debugger default delete do else \
    export extends finally for from function get if import in instanceof let new of return set \
    static super switch this throw try typeof var void while with yield";

fn rules(language: L) -> Rules {
    match language {
        L::Rust => Rules {
            quotes: "\"",
            long_quotes: &["\""],
            keywords: "as async await break const continue crate dyn else enum extern fn for if impl \
                in let loop match mod move mut pub ref return self Self static struct super trait \
                type unsafe use where while bool char str u8 u16 u32 u64 u128 usize i8 i16 i32 i64 \
                i128 isize f32 f64",
            literals: "true false",
            ..BASE
        },
        L::JavaScript => Rules {
            long_quotes: &["`"],
            keywords: JS,
            literals: "true false null undefined NaN Infinity",
            ..BASE
        },
        L::TypeScript => Rules {
            long_quotes: &["`"],
            keywords: "async await break case catch class const continue debugger default delete do \
                else export extends finally for from function get if import in instanceof let new \
                of return set static super switch this throw try typeof var void while with yield \
                abstract any as boolean declare enum implements interface is keyof namespace never \
                number object private protected public readonly satisfies string symbol type unknown",
            literals: "true false null undefined NaN Infinity",
            ..BASE
        },
        L::Python => Rules {
            line_comments: &["#"],
            block_comment: None,
            long_quotes: &["\"\"\"", "'''"],
            keywords: "and as assert async await break class continue def del elif else except \
                finally for from global if import in is lambda match nonlocal not or pass raise \
                return self try while with yield",
            literals: "True False None",
            ..BASE
        },
        L::Json => Rules { capitals: false, ..BASE },
        L::Sql => Rules {
            line_comments: &["--"],
            keywords: "add all alter and as asc begin between by case check column commit constraint \
                create cross database default delete desc distinct drop else end exists foreign from \
                full group having if in index inner insert into is join key left like limit not \
                offset on or order outer primary references replace returning right rollback select \
                set table then to transaction trigger union unique update using values view when \
                where with bigint boolean char date decimal double float int integer numeric real \
                serial smallint text time timestamp varchar",
            capitals: false,
            ignore_case: true,
            ..BASE
        },
        L::Bash => Rules {
            line_comments: &["#"],
            block_comment: None,
            long_quotes: &["\"", "'"],
            keywords: "case do done elif else esac exit export fi for function if in local readonly \
                return select set shift source then trap unset until while",
            literals: "true false",
            capitals: false,
            ..BASE
        },
        L::C => Rules {
            keywords: "auto break case char const continue default do double else enum extern float \
                for goto if inline int long register return short signed sizeof static struct \
                switch typedef union unsigned void volatile while bool",
            literals: "true false NULL",
            capitals: false,
            ..BASE
        },
        L::Cpp => Rules {
            keywords: "auto bool break case catch char class const constexpr continue default delete \
                do double else enum explicit export extern float for friend goto if inline int long \
                mutable namespace new noexcept operator override private protected public return \
                short signed sizeof static struct switch template this throw try typedef typename \
                union unsigned using virtual void volatile while",
            literals: "true false nullptr NULL",
            ..BASE
        },
        L::CSharp => Rules {
            keywords: "abstract as async await base bool break byte case catch char class const \
                continue decimal default do double else enum event explicit extern finally float for \
                foreach get if implicit in int interface internal is long namespace new object out \
                override params private protected public readonly record ref return sbyte sealed set \
                short sizeof static string struct switch this throw try typeof uint ulong using var \
                virtual void volatile while yield",
            ..BASE
        },
        L::Go => Rules {
            long_quotes: &["`"],
            keywords: "break case chan const continue default defer else fallthrough for func go \
                goto if import interface map package range return select struct switch type var bool \
                byte error float32 float64 int int8 int16 int32 int64 rune string uint uint8 uint16 \
                uint32 uint64",
            literals: "true false nil iota",
            ..BASE
        },
        L::Java => Rules {
            keywords: "abstract assert boolean break byte case catch char class const continue \
                default do double else enum extends final finally float for fun if implements import \
                in instanceof int interface long native new object override package private \
                protected public record return short static super switch synchronized this throw \
                throws try val var void volatile when while",
            ..BASE
        },
        L::Php => Rules {
            line_comments: &["//", "#"],
            long_quotes: &["\"", "'"],
            keywords: "abstract and array as break callable case catch class clone const continue \
                declare default do echo else elseif empty extends final finally fn for foreach \
                function global if implements include instanceof interface isset match namespace new \
                or print private protected public readonly require require_once return static switch \
                throw trait try unset use var while yield",
            literals: "true false null TRUE FALSE NULL",
            ..BASE
        },
        L::Yaml | L::Toml => Rules {
            line_comments: &["#"],
            block_comment: None,
            literals: "true false null yes no on off",
            capitals: false,
            ..BASE
        },
        L::Mermaid => Rules {
            line_comments: &["%%"],
            block_comment: None,
            quotes: "\"",
            keywords: "flowchart graph subgraph end direction sequenceDiagram participant actor \
                activate deactivate note over loop alt else opt par and as class classDiagram state \
                stateDiagram erDiagram gantt title section dateFormat pie mindmap timeline journey \
                gitGraph commit branch checkout merge quadrantChart style classDef click LR RL TB TD \
                BT",
            literals: "",
            capitals: false,
            ..BASE
        },
        L::Latex => Rules {
            line_comments: &["%"],
            block_comment: None,
            quotes: "",
            literals: "",
            capitals: false,
            ..BASE
        },
        L::Plain | L::Html | L::Css => BASE,
    }
}

/// The coloured parts of a code block, in order and without overlaps. What is not listed has
/// the normal text colour.
pub fn highlight(s: &str, language: Language) -> Vec<(Range<usize>, Token)> {
    let mut out = Vec::new();
    match language {
        L::Plain => {}
        L::Html => html(s, &mut out),
        L::Css => css(s, 0, &mut out),
        _ => code(s, language, 0, &mut out),
    }
    out
}

type Out = Vec<(Range<usize>, Token)>;

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The length of the start of `s` whose characters all pass `test`.
fn run(s: &str, test: impl Fn(char) -> bool) -> usize {
    s.find(|c| !test(c)).unwrap_or(s.len())
}

/// The length of a string that starts `s`, both quotes included.
fn string(s: &str, quote: &str, long: bool) -> usize {
    let mut escaped = false;
    for (i, c) in s.char_indices().skip(quote.chars().count()) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if s[i..].starts_with(quote) {
            return i + quote.len();
        } else if c == '\n' && !long {
            return i;
        }
    }
    s.len()
}

fn number(s: &str) -> usize {
    let mut end = 0;
    let mut last = ' ';
    for (i, c) in s.char_indices() {
        let next_is_digit = s[i + c.len_utf8()..].starts_with(|c: char| c.is_ascii_digit());
        let fits = c.is_ascii_alphanumeric()
            || c == '_'
            || (c == '.' && next_is_digit)
            || (matches!(c, '+' | '-') && matches!(last, 'e' | 'E') && next_is_digit);
        if !fits {
            break;
        }
        end = i + 1;
        last = c;
    }
    end
}

/// `base` is where `s` starts in the whole block.
fn code(s: &str, language: L, base: usize, out: &mut Out) {
    let rules = rules(language);
    let known = |list: &str, word: &str| {
        list.split_ascii_whitespace().any(|w| {
            if rules.ignore_case { w.eq_ignore_ascii_case(word) } else { w == word }
        })
    };
    let mut at = 0;
    let mut last = ' ';
    while at < s.len() {
        let rest = &s[at..];
        let Some(c) = rest.chars().next() else { break };
        let mut token = None;
        let len;
        if rules.line_comments.iter().any(|mark| rest.starts_with(mark))
            && (language != L::Bash || last.is_whitespace())
        {
            len = rest.find('\n').unwrap_or(rest.len());
            token = Some(Token::Comment);
        } else if let Some((open, close)) = rules.block_comment
            && rest.starts_with(open)
        {
            len = rest[open.len()..]
                .find(close)
                .map_or(rest.len(), |i| open.len() + i + close.len());
            token = Some(Token::Comment);
        } else if let Some(quote) = rules.long_quotes.iter().find(|q| rest.starts_with(**q)) {
            len = string(rest, quote, true);
            token = Some(Token::Str);
        } else if rules.quotes.contains(c) {
            len = string(rest, &rest[..1], false);
            token = Some(Token::Str);
        } else if language == L::Rust && c == '\'' {
            // 'a' is a character, 'a without a second quote is a lifetime.
            let mut inside = rest[1..].chars();
            let first = inside.next();
            if first == Some('\\') || (first.is_some() && inside.next() == Some('\'')) {
                len = string(rest, "'", false);
                token = Some(Token::Str);
            } else {
                len = 1 + run(&rest[1..], is_word);
                token = Some(Token::Keyword);
            }
        } else if c.is_ascii_digit() {
            len = number(rest);
            token = Some(Token::Number);
        } else if is_word(c) || (language == L::Php || language == L::Bash) && c == '$' {
            let start = usize::from(c == '$');
            len = start + run(&rest[start..], |c| is_word(c));
            let word = &rest[..len];
            let after = rest[len..].trim_start_matches([' ', '\t']);
            token = if start == 1 {
                Some(Token::Property)
            } else if matches!(language, L::Yaml | L::Toml)
                && after.starts_with(if language == L::Yaml { ':' } else { '=' })
            {
                Some(Token::Property)
            } else if known(rules.keywords, word) {
                Some(Token::Keyword)
            } else if known(rules.literals, word) {
                Some(Token::Number)
            } else if rest[len..].starts_with('(')
                || (language == L::Rust && rest[len..].starts_with("!("))
            {
                Some(Token::Function)
            } else if rules.capitals && c.is_uppercase() {
                Some(Token::Type)
            } else {
                None
            };
        } else if "+-*/%=<>!&|^~?".contains(c) && !matches!(language, L::Json | L::Yaml) {
            len = run(rest, |c| "+-*/%=<>!&|^~?".contains(c)).max(1);
            // A comment can follow right after an operator.
            let len_before_comment = rules
                .line_comments
                .iter()
                .chain(rules.block_comment.as_ref().map(|(open, _)| open))
                .filter_map(|mark| rest[..len].find(mark))
                .min();
            let len = len_before_comment.unwrap_or(len).max(1);
            out.push((base + at..base + at + len, Token::Operator));
            at += len;
            last = c;
            continue;
        } else {
            len = c.len_utf8();
        }
        if language == L::Json
            && token == Some(Token::Str)
            && rest[len..].trim_start().starts_with(':')
        {
            token = Some(Token::Property);
        }
        if let Some(token) = token {
            out.push((base + at..base + at + len, token));
        }
        last = rest[..len].chars().next_back().unwrap_or(' ');
        at += len;
    }
}

fn html(s: &str, out: &mut Out) {
    let mut at = 0;
    while let Some(start) = s[at..].find('<').map(|i| at + i) {
        let rest = &s[start..];
        if rest.starts_with("<!--") {
            let len = rest.find("-->").map_or(rest.len(), |i| i + 3);
            out.push((start..start + len, Token::Comment));
            at = start + len;
            continue;
        }
        let slash = run(&rest[1..], |c| matches!(c, '/' | '!' | '?'));
        let name_at = start + 1 + slash;
        let name_len = run(&s[name_at..], |c| is_word(c) || matches!(c, '-' | ':'));
        if name_len == 0 {
            at = start + 1;
            continue;
        }
        let name = s[name_at..name_at + name_len].to_ascii_lowercase();
        out.push((start..name_at + name_len, Token::Tag));
        at = name_at + name_len;
        // Attributes, up to the end of the tag.
        while let Some(c) = s[at..].chars().next() {
            let rest = &s[at..];
            if c == '>' {
                out.push((at..at + 1, Token::Tag));
                at += 1;
                break;
            }
            let len = if c == '"' || c == '\'' {
                // HTML knows no backslashes in here.
                let len = rest[1..].find(c).map_or(rest.len(), |i| i + 2);
                out.push((at..at + len, Token::Str));
                len
            } else if is_word(c) || matches!(c, '@' | ':') {
                let len = run(rest, |c| is_word(c) || matches!(c, '-' | ':' | '@' | '.'));
                out.push((at..at + len, Token::Property));
                len
            } else {
                c.len_utf8()
            };
            at += len;
        }
        // Scripts and styles have their own rules.
        if slash == 0 && (name == "script" || name == "style") {
            let end = s[at..].find("</").map_or(s.len(), |i| at + i);
            if name == "script" {
                code(&s[at..end], L::JavaScript, at, out);
            } else {
                css(&s[at..end], at, out);
            }
            at = end;
        }
    }
}

fn css(s: &str, base: usize, out: &mut Out) {
    let mut at = 0;
    let mut depth = 0;
    let mut value = false;
    while at < s.len() {
        let rest = &s[at..];
        let Some(c) = rest.chars().next() else { break };
        let is_name = |c: char| is_word(c) || c == '-';
        let mut token = None;
        let mut len = c.len_utf8();
        if rest.starts_with("/*") {
            len = rest.find("*/").map_or(rest.len(), |i| i + 2);
            token = Some(Token::Comment);
        } else if c == '"' || c == '\'' {
            len = string(rest, &rest[..1], false);
            token = Some(Token::Str);
        } else if c == '{' {
            depth += 1;
            value = false;
        } else if c == '}' {
            depth -= 1;
            value = false;
        } else if c == ';' {
            value = false;
        } else if c == ':' && depth > 0 {
            value = true;
        } else if c == '@' {
            len = 1 + run(&rest[1..], is_name);
            token = Some(Token::Keyword);
        } else if value && (c.is_ascii_digit() || c == '#') {
            len = 1 + run(&rest[1..], |c| c.is_ascii_alphanumeric() || matches!(c, '.' | '%'));
            token = Some(Token::Number);
        } else if is_name(c) || (!value && matches!(c, '.' | '#')) {
            len = c.len_utf8() + run(&rest[c.len_utf8()..], is_name);
            token = if value {
                rest[len..].starts_with('(').then_some(Token::Function)
            } else if depth > 0 && rest[len..].trim_start().starts_with(':') {
                Some(Token::Property)
            } else {
                Some(Token::Tag)
            };
        }
        if let Some(token) = token {
            out.push((base + at..base + at + len, token));
        }
        at += len;
    }
}
