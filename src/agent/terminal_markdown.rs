use std::io::{self, Write};
use std::sync::LazyLock;

use regex::Regex;

const RESET: &str = "\x1b[0m";
const HEADING: &str = "\x1b[1;36m";
const EMPHASIS: &str = "\x1b[1;33m";
const CODE: &str = "\x1b[36m";
const COMMENT: &str = "\x1b[32m";
const LANGUAGE: &str = "\x1b[2;36m";

static INLINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"`[^`]+`|\*\*[^*]+\*\*|__[^_]+__").expect("valid inline Markdown pattern")
});

pub(super) struct TerminalMarkdown {
    enabled: bool,
    pending: String,
    fence: Option<(u8, usize)>,
}

impl TerminalMarkdown {
    pub(super) fn new(interactive: bool) -> Self {
        Self {
            enabled: interactive && std::env::var("TERM").as_deref() != Ok("dumb"),
            pending: String::new(),
            fence: None,
        }
    }

    pub(super) fn push(&mut self, chunk: &str) -> io::Result<()> {
        let mut out = io::stdout().lock();
        if !self.enabled {
            out.write_all(chunk.as_bytes())?;
            return out.flush();
        }

        // Markdown markers can arrive in separate chunks, so group output by line.
        self.pending.push_str(chunk);
        let Some(end) = self.pending.rfind('\n') else {
            return Ok(());
        };
        let rest = self.pending.split_off(end + 1);
        let lines = std::mem::replace(&mut self.pending, rest);
        for line in lines.split_inclusive('\n') {
            if self.write_line(&mut out, line.trim_end_matches(['\r', '\n']))? {
                writeln!(out)?;
            }
        }
        out.flush()
    }

    pub(super) fn finish(&mut self) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let line = std::mem::take(&mut self.pending);
        let mut out = io::stdout().lock();
        self.write_line(&mut out, &line)?;
        out.flush()
    }

    // Return whether the input line has a visible counterpart in the terminal.
    fn write_line(&mut self, out: &mut impl Write, line: &str) -> io::Result<bool> {
        let trimmed = line.trim_start();
        let indented = line.len() - trimmed.len() > 3;
        let marker = trimmed.as_bytes().first().copied();
        if let Some(marker @ (b'`' | b'~')) = marker.filter(|_| !indented) {
            let count = trimmed.bytes().take_while(|&byte| byte == marker).count();
            if let Some((opening, width)) = self.fence {
                if opening == marker && count >= width && trimmed[count..].trim().is_empty() {
                    self.fence = None;
                    return Ok(false);
                }
            } else if count >= 3 {
                self.fence = Some((marker, count));
                if let Some(language) = trimmed[count..].split_whitespace().next() {
                    write!(out, "{LANGUAGE}{language}{RESET}")?;
                    return Ok(true);
                }
                return Ok(false);
            }
        }

        if self.fence.is_some() {
            let color = if trimmed.starts_with('#') || trimmed.starts_with("//") {
                COMMENT
            } else {
                CODE
            };
            write!(out, "{color}{line}{RESET}")?;
            return Ok(true);
        }
        let hashes = trimmed.bytes().take_while(|&byte| byte == b'#').count();
        if !indented && (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let title = trimmed[hashes..].trim();
            write!(out, "{HEADING}")?;
            Self::write_inline(out, title, HEADING)?;
            write!(out, "{RESET}")?;
        } else {
            Self::write_inline(out, line, "")?;
        }
        Ok(true)
    }

    fn write_inline(out: &mut impl Write, line: &str, base_style: &str) -> io::Result<()> {
        let mut cursor = 0;
        for span in INLINE.find_iter(line) {
            let (color, delimiter) = if span.as_str().starts_with('`') {
                (CODE, 1)
            } else {
                (EMPHASIS, 2)
            };
            write!(
                out,
                "{}{color}{}{RESET}{base_style}",
                &line[cursor..span.start()],
                &line[span.start() + delimiter..span.end() - delimiter]
            )?;
            cursor = span.end();
        }
        out.write_all(line[cursor..].as_bytes())
    }
}
