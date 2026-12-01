//! Presentation only: terminal state and navigation never change a check's result.
use crate::baseline::Comparison;
use crate::repository::{Finding, Report};
use rustix::termios::{OptionalActions, Termios, tcgetattr, tcgetwinsize, tcsetattr};
use std::fs::{File, OpenOptions};
use std::io::{self, IsTerminal, Read, Write};

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Status {
    Pass,
    WithinBaseline,
    Fail,
    Error,
    NotChecked,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::WithinBaseline => "PASS (within baseline)",
            Self::Fail => "FAIL",
            Self::Error => "ERROR",
            Self::NotChecked => "NOT CHECKED",
        }
    }

    fn style(self) -> &'static str {
        match self {
            Self::Pass => "\x1b[32m",
            Self::WithinBaseline => "\x1b[36m",
            Self::Fail => "\x1b[31m",
            Self::Error | Self::NotChecked => "\x1b[33m",
        }
    }

    fn clean(self) -> bool {
        matches!(self, Self::Pass | Self::WithinBaseline)
    }
}

pub fn supported() -> bool {
    let term = std::env::var_os("TERM");
    io::stdout().is_terminal()
        && io::stderr().is_terminal()
        && term.is_some_and(|term| !term.is_empty() && term != "dumb")
}

fn color(enabled: bool) -> bool {
    enabled && std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
}

pub fn print_statuses(statuses: &[(&str, Status)], terminal: bool) {
    let styled = color(terminal);
    for (id, status) in statuses {
        if styled {
            eprintln!("{}{}\x1b[0m [{id}]", status.style(), status.label());
        } else {
            eprintln!("{} [{id}]", status.label());
        }
    }
}

pub struct Banner;

impl Banner {
    pub fn new(rules: usize) -> Self {
        let _ = write!(
            io::stderr().lock(),
            "\r\x1b[2KRulecheck  |  Checking {rules} rule(s)…"
        );
        Self
    }
}

impl Drop for Banner {
    fn drop(&mut self) {
        let _ = write!(io::stderr().lock(), "\r\x1b[2K");
    }
}

struct Screen {
    tty: File,
    original: Termios,
}

impl Screen {
    fn open() -> io::Result<Self> {
        let tty = OpenOptions::new().read(true).write(true).open("/dev/tty")?;
        let original = tcgetattr(&tty)?;
        let mut raw = original.clone();
        raw.make_raw();
        tcsetattr(&tty, OptionalActions::Now, &raw)?;
        let mut screen = Self { tty, original };
        screen.tty.write_all(b"\x1b[?1049h\x1b[?25l")?;
        Ok(screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.tty.write_all(b"\x1b[0m\x1b[?25h\x1b[?1049l");
        let _ = tcsetattr(&self.tty, OptionalActions::Now, &self.original);
    }
}

pub fn review(
    statuses: &[(&str, Status)],
    findings: &[&Finding],
    report: &Report,
    comparison: Option<&Comparison>,
) {
    // A redirected run or a process without a controlling tty still has the
    // regular output. A presentation failure must not change the exit code.
    let _ = browse(statuses, findings, report, comparison);
}

fn browse(
    statuses: &[(&str, Status)],
    findings: &[&Finding],
    report: &Report,
    comparison: Option<&Comparison>,
) -> io::Result<()> {
    let mut screen = Screen::open()?;
    let mut index = 0_usize;
    let mut problems_only = false;
    let passed = statuses.iter().filter(|(_, status)| status.clean()).count();
    let styled = color(true);
    let mut escape = 0;
    loop {
        let rows: Vec<_> = statuses
            .iter()
            .filter(|(_, status)| !problems_only || !status.clean())
            .collect();
        index = index.min(rows.len().saturating_sub(1));
        let (height, width) = tcgetwinsize(&screen.tty)
            .ok()
            .filter(|size| size.ws_row != 0 && size.ws_col != 0)
            .map_or((24, 80), |size| {
                (usize::from(size.ws_row), usize::from(size.ws_col))
            });
        let list_height = (height / 2).saturating_sub(3).max(1);
        let start = index.saturating_sub(list_height - 1);
        let mut frame = String::from("\x1b[H\x1b[2J");
        let mut lines = 0;
        let mut line = |text: &str, style: &str| {
            if lines >= height {
                return;
            }
            if lines != 0 {
                frame.push_str("\r\n");
            }
            if styled {
                frame.push_str(style);
            }
            // Code paths and diagnostics are data, not terminal commands.
            // Clip by a conservative cell count (non-ASCII may be double width).
            let mut cells = 0;
            for ch in text.chars() {
                let ch = if ch.is_control() { ' ' } else { ch };
                cells += if ch.is_ascii() { 1 } else { 2 };
                if cells >= width {
                    break;
                }
                frame.push(ch);
            }
            if styled && !style.is_empty() {
                frame.push_str("\x1b[0m");
            }
            lines += 1;
        };
        line("RULECHECK  /  Check results", "\x1b[1;36m");
        line(
            &format!(
                "{passed} passed   {} need attention",
                statuses.len() - passed
            ),
            "",
        );
        line("Up/Down or j/k: select   f: filter   q: exit", "\x1b[2m");
        line(
            if problems_only {
                "Problems"
            } else {
                "All rules"
            },
            "\x1b[1m",
        );
        if rows.is_empty() {
            line("No rules in this view.", "");
        }
        for (position, (id, status)) in rows.iter().enumerate().skip(start).take(list_height) {
            let caret = if position == index { ">" } else { " " };
            line(
                &format!("{caret} {:<22} {id}", status.label()),
                status.style(),
            );
        }
        if let Some((id, status)) = rows.get(index) {
            line(&format!("Details  /  {id}"), "\x1b[1m");
            line(status.label(), status.style());
            for finding in findings.iter().filter(|finding| finding.id == *id).take(4) {
                let location = &finding.location;
                let message = finding.message.as_deref().unwrap_or(finding.remediation);
                line(
                    &format!(
                        "{}:{}:{}  {message}",
                        finding.path, location.line, location.column
                    ),
                    "",
                );
            }
            for (_, diagnostic) in report
                .evaluation
                .diagnostics
                .iter()
                .filter(|(rule, _)| rule == id)
                .take(3)
            {
                line(diagnostic, "");
            }
            if let Some(comparison) = comparison {
                for group in comparison
                    .loose
                    .iter()
                    .filter(|group| group.id == *id)
                    .take(3)
                {
                    line(&crate::baseline::loose_message(group), "");
                }
            }
            if report.empty_scopes.contains(id) {
                line(crate::EMPTY_SCOPE, "");
            }
            if report.missing_anchors.contains(id) {
                line(crate::MISSING_ANCHOR, "");
            }
            for (_, scope) in report
                .empty_consistency
                .iter()
                .filter(|(rule, _)| rule == id)
            {
                line(&crate::empty_consistency_scope(scope), "");
            }
        }
        screen.tty.write_all(frame.as_bytes())?;
        loop {
            let mut key = [0];
            screen.tty.read_exact(&mut key)?;
            match (escape, key[0]) {
                (_, 3 | b'q' | b'Q') => return Ok(()),
                (0, 27) => escape = 1,
                (1, b'[' | b'O') => escape = 2,
                (2, b'A') | (0, b'k') => {
                    index = index.saturating_sub(1);
                    escape = 0;
                    break;
                }
                (2, b'B') | (0, b'j') => {
                    index = index.saturating_add(1);
                    escape = 0;
                    break;
                }
                (0, b'f') => {
                    problems_only = !problems_only;
                    index = 0;
                    break;
                }
                _ => escape = 0,
            }
        }
    }
}
