//! A frame on a terminal that is drawn again in place.

use std::io::{self, Write};

use unicode_width::UnicodeWidthChar;

/// `line` in at most `width` columns, its escape sequences kept.
fn cut(line: &str, width: usize) -> String {
    let mut out = String::new();
    let (mut used, mut escape, mut styled) = (0, false, false);
    for c in line.chars() {
        if escape {
            out.push(c);
            escape = !c.is_ascii_alphabetic();
            continue;
        }
        if c == '\x1b' {
            out.push(c);
            (escape, styled) = (true, true);
            continue;
        }
        used += c.width().unwrap_or(0);
        if used > width {
            if styled {
                out.push_str("\x1b[0m");
            }
            break;
        }
        out.push(c);
    }
    out
}

/// The lines of `text` that fit a screen of `height` by `width`, with a line
/// below the cursor's: where there are more, the last says how many.
pub fn fit(text: &str, height: usize, width: usize) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let room = height.saturating_sub(1).max(2);
    let shown = match lines.len() > room {
        true => room - 1,
        false => lines.len(),
    };
    let mut out: Vec<String> = lines[..shown].iter().map(|l| cut(l, width)).collect();
    if shown < lines.len() {
        let more = lines.len() - shown;
        let s = if more == 1 { "" } else { "s" };
        out.push(cut(&format!("… {more} more row{s}"), width));
    }
    out
}

/// The frame last drawn, at the end of what a terminal shows.
pub struct Screen<W: Write> {
    out: W,
    lines: Vec<String>,
}

impl<W: Write> Screen<W> {
    pub fn new(out: W) -> Screen<W> {
        Screen {
            out,
            lines: Vec::new(),
        }
    }

    /// Takes the frame away, leaving the cursor where it started.
    fn erase(&self, into: &mut String) {
        if !self.lines.is_empty() {
            into.push_str(&format!("\x1b[{}A\r\x1b[J", self.lines.len()));
        }
    }

    /// Draws `lines` in place of the last frame, in one write.
    pub fn draw(&mut self, lines: Vec<String>) -> io::Result<()> {
        if lines == self.lines {
            return Ok(());
        }
        let mut text = String::new();
        self.erase(&mut text);
        for line in &lines {
            text.push_str(line);
            text.push('\n');
        }
        self.lines = lines;
        self.out.write_all(text.as_bytes())?;
        self.out.flush()
    }

    /// Takes the frame away, for something to be written that stays.
    pub fn clear(&mut self) -> io::Result<()> {
        let mut text = String::new();
        self.erase(&mut text);
        self.lines.clear();
        self.out.write_all(text.as_bytes())?;
        self.out.flush()
    }

    /// Writes `text` as it is, below the last frame.
    pub fn write(&mut self, text: &str) -> io::Result<()> {
        self.lines.clear();
        self.out.write_all(text.as_bytes())?;
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_table_is_cut_to_the_screen() {
        let text = "name  n\n────  ─\na     1\nb     2\nc     3\nd     4\n";
        let lines = fit(text, 6, 80);
        assert_eq!(
            lines,
            ["name  n", "────  ─", "a     1", "b     2", "… 2 more rows"]
        );
        assert_eq!(fit(text, 7, 80).len(), 6);
        assert_eq!(fit("a long line", 10, 6), ["a long"]);
        assert_eq!(
            fit("\x1b[1mbold heading\x1b[0m", 10, 4),
            ["\x1b[1mbold\x1b[0m"]
        );
    }

    #[test]
    fn a_frame_replaces_the_last() {
        let mut out = Vec::new();
        let mut screen = Screen::new(&mut out);
        screen.draw(vec!["a".into(), "b".into()]).unwrap();
        screen.draw(vec!["a".into(), "b".into()]).unwrap();
        screen.draw(vec!["c".into()]).unwrap();
        screen.clear().unwrap();
        screen.write("end\n").unwrap();
        let written = String::from_utf8(out).unwrap();
        assert_eq!(written, "a\nb\n\x1b[2A\r\x1b[Jc\n\x1b[1A\r\x1b[Jend\n");
    }
}
