//! A description: what Python's `describe`
//! (`python/tests/planner/snapshot/__init__.py`) writes for a query. It is a
//! `query:` section, then what each stage makes of the query, up to the first
//! error.

/// A part of running a query, in the order they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Ast,
    Type,
    Plan,
    Result,
}

impl Stage {
    /// Every stage, in order.
    pub const ALL: [Stage; 4] = [Stage::Ast, Stage::Type, Stage::Plan, Stage::Result];

    /// The stage's name in `unmatched.json`.
    pub fn name(self) -> &'static str {
        match self {
            Stage::Ast => "ast",
            Stage::Type => "type",
            Stage::Plan => "plan",
            Stage::Result => "result",
        }
    }
}

/// What a stage's section holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Header {
    Ast,
    ParseError,
    Type,
    Plan,
    AnnotationError,
    Unsupported,
    Result,
    ExecutionError,
    /// Rust panicked in this stage. Python writes no such section, so
    /// `ALL` leaves it out.
    Panic(Stage),
}

impl Header {
    const ALL: [Header; 8] = [
        Header::Ast,
        Header::ParseError,
        Header::Type,
        Header::Plan,
        Header::AnnotationError,
        Header::Unsupported,
        Header::Result,
        Header::ExecutionError,
    ];

    /// The header as a description writes it, without the colon.
    pub fn name(self) -> &'static str {
        match self {
            Header::Ast => "ast",
            Header::ParseError => "parse error",
            Header::Type => "type",
            Header::Plan => "plan",
            Header::AnnotationError => "annotation error",
            Header::Unsupported => "unsupported",
            Header::Result => "result",
            Header::ExecutionError => "execution error",
            Header::Panic(_) => "panic",
        }
    }

    /// The stage that writes this section.
    pub fn stage(self) -> Stage {
        match self {
            Header::Ast | Header::ParseError => Stage::Ast,
            Header::Type => Stage::Type,
            // An annotation error or `unsupported` ends a query before it has
            // a type, so it is compared as the plan.
            Header::Plan | Header::AnnotationError | Header::Unsupported => Stage::Plan,
            Header::Result | Header::ExecutionError => Stage::Result,
            Header::Panic(stage) => stage,
        }
    }
}

/// A header and its text.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub header: Header,
    /// The text, without its indent.
    pub text: String,
}

impl Section {
    /// The section as a description writes it.
    fn to_text(&self) -> String {
        match self.header {
            Header::Type => on_header_line(self.header.name(), &self.text),
            _ => on_lines_below(self.header.name(), &self.text),
        }
    }
}

fn on_header_line(name: &str, text: &str) -> String {
    format!("{name}: {text}")
}

fn on_lines_below(name: &str, text: &str) -> String {
    let indented: Vec<String> = text.split('\n').map(indent).collect();
    format!("{name}:\n{}", indented.join("\n"))
}

/// `line` indented as in a section. Like Python's `textwrap.indent`, it leaves
/// a blank line alone.
fn indent(line: &str) -> String {
    if is_blank(line) {
        line.to_string()
    } else {
        format!("  {line}")
    }
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// One query's description: the query and the stages' sections.
#[derive(Debug, Clone, PartialEq)]
pub struct Description {
    query: String,
    sections: Vec<Section>,
}

impl Description {
    /// The description of `query` with `sections`. Panics, naming `at`, unless
    /// each section is of a later stage than the one before.
    pub fn new(query: String, sections: Vec<Section>, at: &str) -> Description {
        let in_order = sections
            .windows(2)
            .all(|pair| pair[0].header.stage() < pair[1].header.stage());
        let headers: Vec<&str> = sections.iter().map(|s| s.header.name()).collect();
        assert!(
            in_order,
            "{at}: sections of one stage twice or out of order: {headers:?}"
        );
        Description { query, sections }
    }

    /// Reads a description that starts on line `first_line` of `file`. Panics,
    /// naming the line, if it does not fit the format.
    pub fn parse(text: &str, file: &str, first_line: usize) -> Description {
        let mut blocks: Vec<Block> = Vec::new();
        for (line, number) in text.split('\n').zip(first_line..) {
            let at = format!("{file}:{number}");
            if is_blank(line) {
                add_line(&mut blocks, line, &at);
            } else if let Some(text_line) = line.strip_prefix("  ") {
                add_line(&mut blocks, text_line, &at);
            } else {
                blocks.push(parse_header_line(line, at));
            }
        }

        // The first block is the query, the others are stages' sections.
        let start = format!("{file}:{first_line}");
        let mut blocks = blocks.into_iter();
        let Some(query) = blocks.next().filter(|block| block.name == "query") else {
            panic!("{start}: the description does not start with a query");
        };
        let sections = blocks.map(Block::into_section).collect();
        let description = Description::new(query.lines.join("\n"), sections, &start);

        // A change to the format in Python fails here.
        assert!(
            description.to_text() == text,
            "{start}: writing the description's sections back gives other text"
        );
        description
    }

    /// The description as text.
    pub fn to_text(&self) -> String {
        let query = if self.query.contains('\n') {
            on_lines_below("query", &self.query)
        } else {
            on_header_line("query", &self.query)
        };
        let mut texts = vec![query];
        texts.extend(self.sections.iter().map(Section::to_text));
        texts.join("\n")
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// The stages' sections, in the stages' order.
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The section `stage` wrote, if it wrote one.
    pub fn section_of(&self, stage: Stage) -> Option<&Section> {
        self.sections
            .iter()
            .find(|section| section.header.stage() == stage)
    }
}

/// A header and the lines under it, as read.
struct Block<'a> {
    /// The file and line of the header.
    at: String,
    name: &'a str,
    lines: Vec<&'a str>,
}

impl Block<'_> {
    fn into_section(self) -> Section {
        let Some(header) = Header::ALL.into_iter().find(|h| h.name() == self.name) else {
            panic!("{}: no stage writes a {:?} section", self.at, self.name);
        };
        Section {
            header,
            text: self.lines.join("\n"),
        }
    }
}

/// Adds a line to the last block.
fn add_line<'a>(blocks: &mut [Block<'a>], line: &'a str, at: &str) {
    let Some(block) = blocks.last_mut() else {
        panic!("{at}: expected a header, found {line:?}");
    };
    block.lines.push(line);
}

/// The block that a line such as `ast:` or `type: int` starts.
fn parse_header_line(line: &str, at: String) -> Block<'_> {
    let Some((name, rest)) = line.split_once(':') else {
        panic!("{at}: expected a header or two spaces of indent, found {line:?}");
    };
    let lines = match rest.strip_prefix(' ') {
        Some(text) => vec![text],
        None => Vec::new(),
    };
    Block { at, name, lines }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Description {
        Description::parse(text, "test_x.ambr", 1)
    }

    #[test]
    fn a_multi_line_query_is_read_without_its_indent() {
        let description = parse("query:\n  a\n    .b\ntype: int");

        assert_eq!(description.query(), "a\n  .b");
    }

    #[test]
    fn a_blank_line_belongs_to_its_section() {
        let description = parse("query: a\nannotation error:\n  no\n\n  1 | a");

        let error = description.section_of(Stage::Plan).unwrap();
        assert_eq!(error.text, "no\n\n1 | a");
    }

    #[test]
    fn each_error_is_the_section_of_its_stage() {
        let errors = [
            ("parse error", Stage::Ast),
            ("annotation error", Stage::Plan),
            ("unsupported", Stage::Plan),
            ("execution error", Stage::Result),
        ];
        for (name, stage) in errors {
            let description = parse(&format!("query: a\n{name}:\n  no"));

            let section = description.section_of(stage).unwrap();
            assert_eq!(section.header.name(), name);
        }
    }

    #[test]
    #[should_panic(expected = "test_x.ambr:2: no stage writes a \"tokens\" section")]
    fn an_unknown_header_is_rejected() {
        parse("query: a\ntokens:\n  a");
    }

    #[test]
    #[should_panic(expected = "test_x.ambr:1: sections of one stage twice or out of order")]
    fn two_sections_of_one_stage_are_rejected() {
        parse("query: a\nresult:\n  1\nexecution error:\n  no");
    }

    #[test]
    #[should_panic(expected = "test_x.ambr:1: sections of one stage twice or out of order")]
    fn sections_out_of_order_are_rejected() {
        parse("query: a\nresult:\n  1\ntype: int");
    }

    #[test]
    #[should_panic(expected = "test_x.ambr:3: expected a header or two spaces of indent")]
    fn a_line_with_the_wrong_indent_is_rejected() {
        parse("query: a\nast:\n a");
    }
}
