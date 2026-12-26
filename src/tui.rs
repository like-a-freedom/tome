use crate::core::deps::probe::Readiness;
use crate::style::display_width;
use anyhow::{Context, Result, bail};
use crossterm::{
    Command,
    cursor::{Hide, MoveTo, Show},
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    style::{Attribute, Color, SetAttribute, SetForegroundColor},
    terminal::{
        Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode,
        enable_raw_mode, size,
    },
};
use std::io::{self, IsTerminal, Write};

const DEFAULT_NAME_WIDTH: usize = 20;
const MAX_NAME_WIDTH: usize = 30;
const NUM_COL_WIDTH: usize = 3;
const MENU_FALLBACK_COLS: u16 = 80;
const DEFAULT_ROWS: u16 = 24;
const CHROME_ROWS: u16 = 10;
const MAX_QUERY_DISPLAY: usize = 40;
const MIN_COLS: u16 = 24;
const DETAIL_CHROME: usize = 6;
const WIDE_COLS: usize = 72;
const ROW_PREFIX: usize = 6;
const READINESS_COL_WIDTH: usize = 12;

pub struct SelectItem {
    pub name: String,
    pub description: String,
    pub selected: bool,
}

#[derive(Clone, Default, Debug)]
pub struct ListItem {
    pub name: String,
    pub description: String,
    pub source: String,
    pub version: String,
    pub status: String,
    pub readiness: Option<Readiness>,
    pub selected: bool,
    /// Tome owns this skill and may remove it; untracked directories are read-only.
    pub removable: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ListMode {
    Browse,
    Manage,
    Select,
    Review,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ListOutcome {
    Accepted,
    Cancelled,
    Back,
    /// Manage mode: the caller should remove the marked items.
    Remove,
    /// The user requested dependency installation for the focused skill.
    InstallDependencies,
}

trait Entry {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn selected(&self) -> bool;
    fn set_selected(&mut self, selected: bool);
    fn source(&self) -> &str {
        ""
    }
    fn version(&self) -> &str {
        ""
    }
    fn status(&self) -> &str {
        ""
    }
    fn readiness(&self) -> Option<Readiness> {
        None
    }
    fn removable(&self) -> bool;
}
impl Entry for SelectItem {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> &str {
        &self.description
    }
    fn selected(&self) -> bool {
        self.selected
    }
    fn set_selected(&mut self, selected: bool) {
        self.selected = selected;
    }
    fn removable(&self) -> bool {
        true
    }
}
impl Entry for ListItem {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> &str {
        &self.description
    }
    fn selected(&self) -> bool {
        self.selected
    }
    fn set_selected(&mut self, selected: bool) {
        self.selected = selected;
    }
    fn source(&self) -> &str {
        &self.source
    }
    fn version(&self) -> &str {
        &self.version
    }
    fn status(&self) -> &str {
        &self.status
    }
    fn readiness(&self) -> Option<Readiness> {
        self.readiness
    }
    fn removable(&self) -> bool {
        self.removable
    }
}

pub fn calc_name_width(items: &[SelectItem]) -> usize {
    items
        .iter()
        .map(|i| display_width(&i.name))
        .max()
        .unwrap_or(DEFAULT_NAME_WIDTH)
        .min(MAX_NAME_WIDTH)
}

#[derive(Default)]
struct FilterState {
    query: String,
    focused: bool,
}

fn apply_filter<T: Entry>(items: &[T], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            let readiness = item.readiness().map(Readiness::as_str).unwrap_or("");
            let fields = [
                item.name(),
                item.description(),
                item.source(),
                item.version(),
                item.status(),
                readiness,
            ]
            .map(str::to_lowercase);
            query
                .split_whitespace()
                .all(|word| fields.iter().any(|field| field.contains(word)))
        })
        .map(|(index, _)| index)
        .collect()
}

struct TuiState {
    filtered: Vec<usize>,
    cursor: usize,
    offset: usize,
    height: usize,
    filter: FilterState,
    selected_only: bool,
    mode: ListMode,
    title: String,
    cols: u16,
    rows: u16,
    details: bool,
    detail_offset: usize,
    back: bool,
    notice: Option<String>,
    remove: bool,
    install_deps: bool,
}
impl TuiState {
    fn new(item_count: usize, height: usize) -> Self {
        Self {
            filtered: (0..item_count).collect(),
            cursor: 0,
            offset: 0,
            height,
            filter: FilterState::default(),
            selected_only: false,
            mode: ListMode::Select,
            title: "Select skills to install".into(),
            cols: MENU_FALLBACK_COLS,
            rows: (height as u16).saturating_add(CHROME_ROWS),
            details: false,
            detail_offset: 0,
            back: false,
            notice: None,
            remove: false,
            install_deps: false,
        }
    }
    fn refilter<T: Entry>(&mut self, items: &[T]) {
        self.filtered = apply_filter(items, &self.filter.query)
            .into_iter()
            .filter(|&i| !self.selected_only || items[i].selected())
            .collect();
        self.filtered.sort_by(|&a, &b| {
            items[a]
                .source()
                .cmp(items[b].source())
                .then_with(|| items[a].name().cmp(items[b].name()))
        });
        self.cursor = 0;
        self.offset = 0;
        self.detail_offset = 0;
    }
    fn goto(&mut self, pos: usize) {
        self.cursor = pos.min(self.filtered.len().saturating_sub(1));
        self.offset = clamp_view_offset(self.cursor, self.offset, self.height, self.filtered.len());
        self.detail_offset = 0;
    }
    fn apply_resume<T: Entry>(&mut self, items: &[T], focus: Option<&str>) {
        if let Some(name) = focus
            && let Some(pos) = self.filtered.iter().position(|&i| items[i].name() == name)
        {
            self.goto(pos);
        }
    }
    /// Capture the session context before leaving the loop.
    fn resume<T: Entry>(&self, items: &[T]) -> ListResume {
        ListResume {
            focus: self
                .filtered
                .get(self.cursor)
                .map(|&i| items[i].name().to_string()),
            notice: self.notice.clone(),
            query: self.filter.query.clone(),
        }
    }
    /// Restore a previous session: filter, then cursor row. The marked-only
    /// view is deliberately not restored: a removal deletes every mark, so it
    /// could only reopen empty.
    fn resume_from<T: Entry>(&mut self, items: &[T], resume: ListResume) {
        self.notice = resume.notice;
        self.filter.query = resume.query;
        self.refilter(items);
        self.apply_resume(items, resume.focus.as_deref());
    }
    fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        self.height = view_height(rows);
        self.goto(self.cursor);
    }
}
fn clamp_view_offset(cursor: usize, offset: usize, height: usize, total: usize) -> usize {
    if total == 0 || height == 0 {
        return 0;
    }
    let mut next = offset.min(total.saturating_sub(height));
    if cursor < next {
        next = cursor;
    }
    if cursor >= next + height {
        next = cursor + 1 - height;
    }
    next.min(total.saturating_sub(height))
}
fn page_step(cursor: usize, total: usize, height: usize, down: bool) -> usize {
    if total == 0 {
        return 0;
    }
    if down {
        cursor.saturating_add(height).min(total - 1)
    } else {
        cursor.saturating_sub(height)
    }
}
pub fn list_capacity(rows: u16) -> usize {
    view_height(rows)
}
fn view_height(term_rows: u16) -> usize {
    term_rows.saturating_sub(CHROME_ROWS) as usize
}

/// Keep the legacy row formatter for callers; the interactive renderer adapts to its viewport.
pub fn format_item(
    i: usize,
    item: &SelectItem,
    name_width: usize,
    desc_width: usize,
    focused: bool,
) -> String {
    let checkbox = if item.selected { "[x]" } else { "[ ]" };
    let num = format!("{:>width$}.", i + 1, width = NUM_COL_WIDTH);
    let name = clip(&item.name, name_width);
    let desc = clip(&item.description, desc_width);
    let marker = if focused { ">" } else { " " };
    let pad = name_width.saturating_sub(display_width(&name));
    format!(
        "{} {} {} {}{} - {}",
        marker,
        num,
        checkbox,
        name,
        " ".repeat(pad),
        desc
    )
}

const HINTS_UNFOCUSED: &str =
    "Arrows/j/k: navigate · PgUp/PgDn · Home/End · /: filter · d: details";
const HINTS_NARROW: &str = "jk/Up/Dn PgUp/Dn /search d/info";
const HINTS_FOCUSED: &str = "Type to search · Alt-Space: space · Esc: list · Space/Enter: select";
const HINTS_MANAGE: &str = "Arrows/jk · Space mark · a/n all · Tab marked · x remove · i deps";
const HINTS_MANAGE_NARROW: &str = "jk Spc a/n x rm i deps /search d/info";
const HINTS_FOCUSED_MANAGE: &str = "Type to search · Alt-Space: space · Esc: list · Space: mark";

fn clean(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}
fn clip(text: &str, width: usize) -> String {
    crate::style::truncate_with_ellipsis(&clean(text), width)
}
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for c in clean(text).chars() {
        let previous_end = line.len();
        line.push(c);
        if display_width(&line) > width && previous_end > 0 {
            line.truncate(previous_end);
            lines.push(std::mem::take(&mut line));
            line.push(c);
        }
    }
    lines.push(line);
    lines
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ink {
    Plain,
    Dim,
    Title,
    Accent,
    Ok,
    Warn,
    Danger,
}

impl Ink {
    /// Emit the crossterm style command for this ink into the render buffer.
    fn apply(self, buf: &mut String) {
        match self {
            Ink::Plain => return,
            Ink::Dim => SetAttribute(Attribute::Dim).write_ansi(buf),
            Ink::Title => SetAttribute(Attribute::Bold).write_ansi(buf),
            Ink::Accent => SetForegroundColor(Color::Cyan).write_ansi(buf),
            Ink::Ok => SetForegroundColor(Color::Green).write_ansi(buf),
            Ink::Warn => SetForegroundColor(Color::Yellow).write_ansi(buf),
            Ink::Danger => SetForegroundColor(Color::Red).write_ansi(buf),
        }
        .expect("String write");
    }
}

#[derive(Clone)]
struct Span {
    text: String,
    ink: Ink,
}

fn span(text: impl Into<String>, ink: Ink) -> Span {
    Span {
        text: text.into(),
        ink,
    }
}

fn spans(text: impl Into<String>) -> Vec<Span> {
    vec![span(text, Ink::Plain)]
}

fn status_ink(status: &str) -> Ink {
    let status = status.to_ascii_lowercase();
    if status.contains("failed") || status.contains("missing") || status.contains("error") {
        Ink::Danger
    } else if status.contains("untracked") {
        Ink::Warn
    } else if status.contains("tracked")
        || status.contains("updated")
        || status.contains("installed")
    {
        Ink::Ok
    } else {
        Ink::Dim
    }
}

fn readiness_ink(readiness: Readiness) -> Ink {
    match readiness {
        Readiness::Ready => Ink::Ok,
        Readiness::Unknown => Ink::Warn,
        Readiness::Missing | Readiness::Incompatible | Readiness::Conflict => Ink::Danger,
        Readiness::None => Ink::Dim,
    }
}

fn needs_install(readiness: Readiness) -> bool {
    matches!(readiness, Readiness::Missing | Readiness::Incompatible)
}

fn rule_line(label: &str, width: usize) -> String {
    let mut line = format!("─ {label} ");
    line.push_str(&"─".repeat(width.saturating_sub(display_width(&line))));
    line
}

fn detail_lines<T: Entry>(item: &T, width: usize) -> Vec<Vec<Span>> {
    let mut lines = vec![
        vec![
            span("  ", Ink::Dim),
            span(item.name().to_string(), Ink::Title),
        ],
        Vec::new(),
        vec![
            span("  Source    ", Ink::Dim),
            span(item.source().to_string(), Ink::Plain),
        ],
        vec![
            span("  Version   ", Ink::Dim),
            span(item.version().to_string(), Ink::Plain),
        ],
        vec![
            span("  Status    ", Ink::Dim),
            span(item.status().to_string(), status_ink(item.status())),
        ],
        vec![
            span("  Readiness ", Ink::Dim),
            match item.readiness() {
                Some(readiness) => span(readiness.as_str(), readiness_ink(readiness)),
                None => span("—", Ink::Dim),
            },
        ],
        Vec::new(),
        vec![span("  Description", Ink::Dim)],
    ];
    for line in wrap(item.description(), width.saturating_sub(2)) {
        lines.push(vec![span("  ", Ink::Dim), span(line, Ink::Plain)]);
    }
    lines
}

fn write_spans(buf: &mut String, spans: &[Span], width: usize, focused: bool) {
    let mut remaining = width;
    for part in spans {
        if remaining == 0 {
            break;
        }
        let text = clip(&part.text, remaining);
        if text.is_empty() {
            continue;
        }
        if focused {
            SetAttribute(Attribute::Reverse)
                .write_ansi(buf)
                .expect("String write");
        } else {
            part.ink.apply(buf);
        }
        buf.push_str(&text);
        if focused || part.ink != Ink::Plain {
            SetAttribute(Attribute::Reset)
                .write_ansi(buf)
                .expect("String write");
        }
        remaining = remaining.saturating_sub(display_width(&text));
    }
}

fn build_render_buffer<T: Entry>(items: &[T], state: &TuiState, _desc_width: usize) -> String {
    let width = usize::from(state.cols.saturating_sub(1));
    let mut buf = String::new();
    Clear(ClearType::All)
        .write_ansi(&mut buf)
        .expect("String write");
    MoveTo(0, 0).write_ansi(&mut buf).expect("String write");
    if state.rows <= CHROME_ROWS || state.cols < MIN_COLS {
        buf.push_str(&clip("Resize terminal; Ctrl-C to cancel", width));
        return buf;
    }
    let selected = items.iter().filter(|i| i.selected()).count();
    let visible_selected = state
        .filtered
        .iter()
        .filter(|&&i| items[i].selected())
        .count();
    let mut lines: Vec<Vec<Span>> = Vec::new();

    // Title: name, marked/selected progress, hidden marks.
    let noun = if state.mode == ListMode::Manage {
        "marked"
    } else {
        "selected"
    };
    let hidden = selected - visible_selected;
    let mut counts = Vec::new();
    if matches!(state.mode, ListMode::Select | ListMode::Manage) && selected > 0 {
        counts.push(span(
            format!("{selected}/{} {noun}", items.len()),
            Ink::Accent,
        ));
        if hidden > 0 {
            counts.push(span("  ·  ", Ink::Dim));
            counts.push(span(format!("{hidden} hidden"), Ink::Warn));
        }
    }
    let title = if width < WIDE_COLS && !counts.is_empty() {
        // Narrow terminals: leading counts stay visible even when the title clips.
        let mut line = counts;
        line.push(span("  ·  ", Ink::Dim));
        line.push(span(state.title.clone(), Ink::Dim));
        line
    } else {
        let mut line = vec![
            span(state.title.clone(), Ink::Title),
            span("  ·  ", Ink::Dim),
        ];
        if counts.is_empty() {
            line.push(span(format!("{} skills", items.len()), Ink::Dim));
        } else {
            line.extend(counts);
        }
        line
    };
    lines.push(title);

    // Filter line with a visible caret while the query is focused.
    let query = clip(
        &state.filter.query,
        MAX_QUERY_DISPLAY.min(width.saturating_sub(ROW_PREFIX)),
    );
    let mut filter = vec![span("Filter  ", Ink::Dim)];
    if query.is_empty() {
        filter.push(span("(type to filter)", Ink::Dim));
    } else {
        filter.push(span(query, Ink::Plain));
    }
    if state.filter.focused {
        filter.push(span("█", Ink::Accent));
    }
    filter.push(span(
        format!("  [{}/{} shown]", state.filtered.len(), items.len()),
        Ink::Dim,
    ));
    lines.push(filter);

    let hints = if state.filter.focused {
        if state.mode == ListMode::Manage {
            HINTS_FOCUSED_MANAGE
        } else {
            HINTS_FOCUSED
        }
    } else if width < WIDE_COLS {
        if state.mode == ListMode::Manage {
            HINTS_MANAGE_NARROW
        } else {
            HINTS_NARROW
        }
    } else if state.mode == ListMode::Manage {
        HINTS_MANAGE
    } else {
        HINTS_UNFOCUSED
    };
    lines.push(vec![span(hints, Ink::Dim)]);

    lines.push(vec![span(
        match state.mode {
            ListMode::Manage => "Space mark · x remove · i install deps · d details · q close",
            ListMode::Browse => "d details · / search · q close",
            ListMode::Select if width < WIDE_COLS => "Space toggle · a/n all/none · Tab selected",
            ListMode::Select => "Space toggle · a/n all/none · Tab selected · Enter continue",
            ListMode::Review if width < WIDE_COLS => "y remove ALL · Enter/q cancel · b back",
            ListMode::Review => "y remove ALL · Enter/q cancel · b back",
        },
        Ink::Dim,
    )]);

    // A rule keeps the dense header away from the rows.
    lines.push(vec![span("─".repeat(width), Ink::Dim)]);

    if state.details {
        let available = usize::from(state.rows).saturating_sub(DETAIL_CHROME);
        let content = state
            .filtered
            .get(state.cursor)
            .map(|&i| detail_lines(&items[i], width))
            .unwrap_or_else(|| vec![spans("No focused skill")]);
        let offset = state
            .detail_offset
            .min(content.len().saturating_sub(available));
        lines.extend(content.iter().skip(offset).take(available).cloned());
        while lines.len() < usize::from(state.rows).saturating_sub(1) {
            lines.push(Vec::new());
        }
        lines.push(spans(if width < WIDE_COLS {
            format!("Details {}/{} · Esc: back", offset + 1, content.len())
        } else {
            format!(
                "Details {}/{} · arrows/PgUp/PgDn/Home/End · Esc: back",
                offset + 1,
                content.len()
            )
        }));
    } else {
        for position in state.offset..state.offset + state.height {
            if let Some(&i) = state.filtered.get(position) {
                let item = &items[i];
                let focused = position == state.cursor;
                let marker = if focused { "> " } else { "  " };
                let check = if state.mode == ListMode::Select
                    || (state.mode == ListMode::Manage && selected > 0)
                {
                    if item.selected() { "[x] " } else { "[ ] " }
                } else {
                    ""
                };
                let name_width = if width >= WIDE_COLS {
                    MAX_NAME_WIDTH.min(width / 2)
                } else {
                    width.saturating_sub(ROW_PREFIX)
                };
                let name = clip(item.name(), name_width);
                let mut row = vec![
                    span(marker, if focused { Ink::Accent } else { Ink::Dim }),
                    span(
                        check,
                        if item.selected() {
                            Ink::Accent
                        } else {
                            Ink::Dim
                        },
                    ),
                    span(name.clone(), Ink::Plain),
                ];
                if width >= WIDE_COLS {
                    row.push(span(
                        " ".repeat(name_width.saturating_sub(display_width(&name))),
                        Ink::Plain,
                    ));
                    row.push(span("  ", Ink::Plain));
                    let readiness = item.readiness();
                    if let Some(readiness) = readiness {
                        let text = readiness.as_str();
                        row.push(span(text, readiness_ink(readiness)));
                        row.push(span(
                            " ".repeat(READINESS_COL_WIDTH.saturating_sub(display_width(text))),
                            Ink::Plain,
                        ));
                    }
                    row.push(span(item.status().to_string(), status_ink(item.status())));
                    row.push(span("  ·  ", Ink::Dim));
                    row.push(span(
                        if item.source().is_empty() {
                            item.description().to_string()
                        } else {
                            item.source().to_string()
                        },
                        Ink::Dim,
                    ));
                }
                lines.push(row);
            } else if position == state.offset && state.filtered.is_empty() {
                let message = if state.selected_only && state.filter.query.is_empty() {
                    "No skills selected. Tab: all skills".to_string()
                } else if state.selected_only {
                    format!(
                        "No marked skills match \"{}\"; Tab: all skills",
                        state.filter.query
                    )
                } else {
                    format!(
                        "No matches for \"{}\"; / then Ctrl-U: clear",
                        state.filter.query
                    )
                };
                lines.push(vec![span(message, Ink::Warn)]);
            } else {
                lines.push(Vec::new());
            }
        }

        let end = (state.offset + state.height).min(state.filtered.len());
        let mut range = format!(
            "{}-{} of {}",
            if end == 0 { 0 } else { state.offset + 1 },
            end,
            state.filtered.len()
        );
        if state.offset > 0 {
            range.push_str(&format!(" · {} more above", state.offset));
        }
        if end < state.filtered.len() {
            range.push_str(&format!(" · {} more below", state.filtered.len() - end));
        }
        lines.push(vec![span(rule_line(&range, width), Ink::Dim)]);

        if let Some(&i) = state.filtered.get(state.cursor) {
            let item = &items[i];
            lines.push(vec![
                span(format!("  {}", item.name()), Ink::Title),
                span("  d details", Ink::Dim),
            ]);
            lines.push(vec![
                span("  ", Ink::Dim),
                span(item.source().to_string(), Ink::Dim),
                span("  ·  ", Ink::Dim),
                span(format!("v{}", item.version()), Ink::Dim),
                span("  ·  ", Ink::Dim),
                span(item.status().to_string(), status_ink(item.status())),
            ]);
            lines.push(vec![
                span("  ", Ink::Dim),
                span(
                    clip(item.description(), width.saturating_sub(2)),
                    Ink::Plain,
                ),
            ]);
        } else {
            lines.extend([Vec::new(), Vec::new(), Vec::new()]);
        }

        lines.push(match state.mode {
            ListMode::Select if selected == 0 => vec![
                span("Select at least one skill", Ink::Warn),
                span("  ·  q to cancel", Ink::Dim),
            ],
            ListMode::Select => vec![
                span("Enter", Ink::Accent),
                span(
                    format!(
                        "  {} {} skill(s)",
                        if state.title == "Select skills to install" {
                            "install"
                        } else {
                            "continue with"
                        },
                        selected
                    ),
                    Ink::Plain,
                ),
                span("  ·  q cancel", Ink::Dim),
            ],
            ListMode::Manage => {
                if let Some(notice) = &state.notice {
                    vec![span(notice.clone(), Ink::Ok)]
                } else if selected > 0 {
                    vec![
                        span("x:", Ink::Accent),
                        span(format!(" remove {} marked", selected), Ink::Plain),
                        span("  ·  n clear", Ink::Dim),
                    ]
                } else {
                    vec![span(
                        "Space mark · x remove focused · i install deps · q close",
                        Ink::Dim,
                    )]
                }
            }
            ListMode::Browse => vec![span("d details · / search · q close", Ink::Dim)],
            ListMode::Review => vec![
                span("y", Ink::Accent),
                span(format!(" remove {} reviewed", items.len()), Ink::Plain),
                span("  ·  Enter cancel · b back", Ink::Dim),
            ],
        });
    }

    for (i, line) in lines.iter().take(usize::from(state.rows)).enumerate() {
        if i > 0 {
            buf.push_str("\r\n");
        }
        let focused_row = !state.details
            && i == 5 + state.cursor.saturating_sub(state.offset)
            && state.filtered.get(state.cursor).is_some();
        write_spans(&mut buf, line, width, focused_row);
    }
    buf
}

fn apply_navigation(code: KeyCode, state: &mut TuiState) -> bool {
    match code {
        KeyCode::Up => state.goto(state.cursor.saturating_sub(1)),
        KeyCode::Down => state.goto(state.cursor.saturating_add(1)),
        KeyCode::PageUp => state.goto(page_step(
            state.cursor,
            state.filtered.len(),
            state.height,
            false,
        )),
        KeyCode::PageDown => state.goto(page_step(
            state.cursor,
            state.filtered.len(),
            state.height,
            true,
        )),
        KeyCode::Home => state.goto(0),
        KeyCode::End => state.goto(usize::MAX),
        _ => return false,
    };
    true
}
fn handle_key<T: Entry>(
    event: KeyEvent,
    items: &mut [T],
    state: &mut TuiState,
) -> Option<Result<()>> {
    if event.kind == KeyEventKind::Release {
        return None;
    }
    state.notice = None;
    if event.kind == KeyEventKind::Repeat {
        let navigation = matches!(
            event.code,
            KeyCode::Up
                | KeyCode::Down
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::Char('j' | 'k')
        );
        let editing = state.filter.focused
            && matches!(event.code, KeyCode::Backspace | KeyCode::Char(_))
            && event.code != KeyCode::Char(' ');
        if !navigation && !editing {
            return None;
        }
    }
    if event.code == KeyCode::Char('c') && event.modifiers.contains(KeyModifiers::CONTROL) {
        return Some(Err(anyhow::anyhow!("Selection cancelled")));
    }
    if state.cols < MIN_COLS || state.rows <= CHROME_ROWS {
        return match event.code {
            KeyCode::Esc | KeyCode::Char('q') => Some(Err(anyhow::anyhow!("Selection cancelled"))),
            _ => None,
        };
    }
    if state.details {
        match event.code {
            KeyCode::Esc | KeyCode::Char('q' | 'd') => state.details = false,
            KeyCode::Down | KeyCode::Char('j') => {
                state.detail_offset = state.detail_offset.saturating_add(1)
            }
            KeyCode::Up | KeyCode::Char('k') => {
                state.detail_offset = state.detail_offset.saturating_sub(1)
            }
            KeyCode::PageDown => {
                state.detail_offset = state.detail_offset.saturating_add(state.height)
            }
            KeyCode::PageUp => {
                state.detail_offset = state.detail_offset.saturating_sub(state.height)
            }
            KeyCode::Home => state.detail_offset = 0,
            KeyCode::End => state.detail_offset = usize::MAX,
            _ => (),
        }
        if let Some(&i) = state.filtered.get(state.cursor) {
            let count = detail_lines(&items[i], usize::from(state.cols.saturating_sub(1))).len();
            state.detail_offset = state
                .detail_offset
                .min(count.saturating_sub(usize::from(state.rows).saturating_sub(DETAIL_CHROME)));
        }
        return None;
    }
    if state.filter.focused {
        return handle_filter_key(event, items, state);
    }
    if event
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return None;
    }
    if apply_navigation(event.code, state) {
        return None;
    }
    match event.code {
        KeyCode::Char('q') | KeyCode::Esc => Some(Err(anyhow::anyhow!("Selection cancelled"))),
        KeyCode::Char('/') => {
            state.filter.focused = true;
            None
        }
        KeyCode::Char('d') => {
            state.details = true;
            state.detail_offset = 0;
            None
        }
        KeyCode::Char('k') => {
            state.goto(state.cursor.saturating_sub(1));
            None
        }
        KeyCode::Char('j') => {
            state.goto(state.cursor.saturating_add(1));
            None
        }
        KeyCode::Tab if matches!(state.mode, ListMode::Select | ListMode::Manage) => {
            state.selected_only = !state.selected_only;
            state.refilter(items);
            None
        }
        KeyCode::Char(' ') if matches!(state.mode, ListMode::Select | ListMode::Manage) => {
            if let Some(&i) = state.filtered.get(state.cursor) {
                if state.mode == ListMode::Manage && !items[i].removable() {
                    state.notice = Some(format!(
                        "{}: untracked, not removable by tome",
                        items[i].name()
                    ));
                } else {
                    items[i].set_selected(!items[i].selected());
                }
            }
            if state.selected_only {
                state.refilter(items);
            }
            None
        }
        KeyCode::Char('a' | 'A' | 'n' | 'N')
            if matches!(state.mode, ListMode::Select | ListMode::Manage) =>
        {
            let select = matches!(event.code, KeyCode::Char('a' | 'A'));
            for &i in &state.filtered {
                if select && state.mode == ListMode::Manage && !items[i].removable() {
                    continue;
                }
                items[i].set_selected(select);
            }
            if state.selected_only {
                state.refilter(items);
            }
            None
        }
        KeyCode::Char('x') | KeyCode::Delete if state.mode == ListMode::Manage => {
            if items.iter().any(Entry::selected) {
                state.remove = true;
                return Some(Ok(()));
            }
            if let Some(&i) = state.filtered.get(state.cursor) {
                if items[i].removable() {
                    items[i].set_selected(true);
                    state.remove = true;
                    return Some(Ok(()));
                }
                state.notice = Some(format!(
                    "{}: untracked, not removable by tome",
                    items[i].name()
                ));
            }
            None
        }
        KeyCode::Char('i') if state.mode == ListMode::Manage => {
            let &i = state.filtered.get(state.cursor)?;
            let Some(readiness) = items[i].readiness() else {
                state.notice = Some(format!(
                    "{}: dependency checks unavailable",
                    items[i].name()
                ));
                return None;
            };
            if needs_install(readiness) {
                state.install_deps = true;
                return Some(Ok(()));
            }
            let message = match readiness {
                Readiness::Ready => "no missing dependencies",
                Readiness::Unknown => "dependency version cannot be verified",
                Readiness::Conflict => "resolve the dependency conflict first",
                Readiness::None => "no dependencies detected",
                Readiness::Missing | Readiness::Incompatible => {
                    unreachable!("installable readiness handled above")
                }
            };
            state.notice = Some(format!("{}: {message}", items[i].name()));
            None
        }
        KeyCode::Char('b') if state.mode == ListMode::Review => {
            state.back = true;
            Some(Ok(()))
        }
        KeyCode::Char('y') if state.mode == ListMode::Review => Some(Ok(())),
        KeyCode::Enter if state.mode == ListMode::Review => {
            Some(Err(anyhow::anyhow!("Removal cancelled")))
        }
        KeyCode::Enter
            if matches!(state.mode, ListMode::Browse | ListMode::Manage)
                || items.iter().any(Entry::selected) =>
        {
            Some(Ok(()))
        }
        _ => None,
    }
}
fn handle_filter_key<T: Entry>(
    event: KeyEvent,
    items: &mut [T],
    state: &mut TuiState,
) -> Option<Result<()>> {
    if event.code == KeyCode::Char(' ') && event.modifiers == KeyModifiers::ALT {
        state.filter.query.push(' ');
        state.refilter(items);
        return None;
    }
    if !event
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        if event.code == KeyCode::Tab && matches!(state.mode, ListMode::Select | ListMode::Manage) {
            state.filter.focused = false;
            return handle_key(event, items, state);
        }
        if event.code == KeyCode::Enter {
            state.filter.focused = false;
            if state.mode == ListMode::Manage {
                return None;
            }
            if state.mode == ListMode::Select
                && !items.iter().any(Entry::selected)
                && let Some(&i) = state.filtered.get(state.cursor)
            {
                items[i].set_selected(true);
            }
            return handle_key(event, items, state);
        }
        if event.code == KeyCode::Char(' ')
            && !event.modifiers.contains(KeyModifiers::SHIFT)
            && matches!(state.mode, ListMode::Select | ListMode::Manage)
        {
            state.filter.focused = false;
            let result = handle_key(event, items, state);
            state.filter.focused = true;
            return result;
        }
    }
    if apply_navigation(event.code, state) {
        return None;
    }
    match event.code {
        KeyCode::Esc => state.filter.focused = false,
        KeyCode::Backspace => {
            state.filter.query.pop();
            state.refilter(items);
        }
        KeyCode::Char('u') if event.modifiers.contains(KeyModifiers::CONTROL) => {
            state.filter.query.clear();
            state.refilter(items);
        }
        KeyCode::Char(c)
            if !event
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            state.filter.query.push(c);
            state.refilter(items);
        }
        _ => (),
    };
    None
}

pub fn interactive_available() -> bool {
    io::stdin().is_terminal()
        && io::stderr().is_terminal()
        && std::env::var("TERM").is_ok_and(|t| t != "dumb")
}
pub fn automatic_available() -> bool {
    interactive_available() && io::stdout().is_terminal()
}
pub fn require_interactive() -> Result<()> {
    if !interactive_available() {
        bail!(
            "Interactive selection requires a terminal on stdin/stderr and TERM other than dumb; provide an explicit skill name instead"
        );
    }
    Ok(())
}
struct TerminalSession;
impl TerminalSession {
    fn enter() -> Result<Self> {
        enable_raw_mode().context("Failed to enable terminal raw mode")?;
        let guard = Self;
        crossterm::execute!(io::stderr(), EnterAlternateScreen, Hide)
            .context("Failed to enter skill browser")?;
        Ok(guard)
    }
}
impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = crossterm::execute!(
            io::stderr(),
            SetAttribute(Attribute::Reset),
            Show,
            LeaveAlternateScreen
        );
        let _ = disable_raw_mode();
    }
}
/// Cursor row and footer notice to restore when re-entering a session.
#[derive(Clone, Default)]
pub struct ListResume {
    pub focus: Option<String>,
    pub notice: Option<String>,
    pub query: String,
}

/// Map the key handler's result and final state to the caller-visible outcome.
fn exit_outcome(result: Result<()>, state: &TuiState) -> ListOutcome {
    if result.is_err() {
        ListOutcome::Cancelled
    } else if state.remove {
        ListOutcome::Remove
    } else if state.install_deps {
        ListOutcome::InstallDependencies
    } else if state.back {
        ListOutcome::Back
    } else {
        ListOutcome::Accepted
    }
}

fn run_loop<T: Entry>(
    title: &str,
    items: &mut [T],
    mode: ListMode,
    resume: ListResume,
) -> Result<(ListOutcome, ListResume)> {
    require_interactive()?;
    let _session = TerminalSession::enter()?;
    let (cols, rows) = size().unwrap_or((MENU_FALLBACK_COLS, DEFAULT_ROWS));
    let mut state = TuiState::new(items.len(), view_height(rows));
    state.resize(cols, rows);
    state.title = title.into();
    state.mode = mode;
    state.filtered.sort_by(|&a, &b| {
        items[a]
            .source()
            .cmp(items[b].source())
            .then_with(|| items[a].name().cmp(items[b].name()))
    });
    state.resume_from(items, resume.clone());
    let mut stderr = io::stderr();
    loop {
        write!(stderr, "{}", build_render_buffer(items, &state, 0))
            .context("Failed to draw skill browser")?;
        stderr.flush().context("Failed to flush skill browser")?;
        match event::read().context("Failed to read terminal event")? {
            Event::Resize(cols, rows) => state.resize(cols, rows),
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if let Some(result) = handle_key(key, items, &mut state) {
                    return Ok((exit_outcome(result, &state), state.resume(items)));
                }
            }
            _ => (),
        }
    }
}
pub fn run_list(title: &str, items: &mut [ListItem], mode: ListMode) -> Result<ListOutcome> {
    run_list_resuming(title, items, mode, ListResume::default()).map(|(outcome, _)| outcome)
}
/// Like [`run_list`], but restores filter/cursor/notice and returns the
/// session context on exit.
pub fn run_list_resuming(
    title: &str,
    items: &mut [ListItem],
    mode: ListMode,
    resume: ListResume,
) -> Result<(ListOutcome, ListResume)> {
    run_loop(title, items, mode, resume)
}
pub fn multi_select(items: &mut [SelectItem]) -> Result<()> {
    if items.is_empty() {
        bail!("No items to select");
    }
    if run_loop(
        "Select skills to install",
        items,
        ListMode::Select,
        ListResume::default(),
    )?
    .0 != ListOutcome::Accepted
    {
        bail!("Selection cancelled");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // === calc_name_width ===

    #[test]
    fn test_calc_name_width_empty() {
        let items: Vec<SelectItem> = vec![];
        assert_eq!(calc_name_width(&items), 20);
    }

    #[test]
    fn test_calc_name_width_single() {
        let items = vec![SelectItem {
            name: "my-skill".into(),
            description: "".into(),
            selected: false,
        }];
        assert_eq!(calc_name_width(&items), 8);
    }

    #[test]
    fn test_calc_name_width_max_30() {
        let items = vec![SelectItem {
            name: "a".repeat(40),
            description: "".into(),
            selected: false,
        }];
        assert_eq!(calc_name_width(&items), 30);
    }

    #[test]
    fn test_calc_name_width_multibyte() {
        let items = vec![
            SelectItem {
                name: "skill-a".into(),
                description: "".into(),
                selected: false,
            },
            SelectItem {
                name: "скилл-б".into(),
                description: "".into(),
                selected: false,
            },
        ];
        assert_eq!(calc_name_width(&items), 7);
    }

    // === format_item ===

    #[test]
    fn test_format_item_selected() {
        let item = SelectItem {
            name: "test".into(),
            description: "A test skill".into(),
            selected: true,
        };
        let result = format_item(0, &item, 10, 47, false);
        assert!(result.contains("[x]"));
        assert!(result.contains("test"));
    }

    #[test]
    fn test_format_item_unselected() {
        let item = SelectItem {
            name: "test".into(),
            description: "A test skill".into(),
            selected: false,
        };
        let result = format_item(0, &item, 10, 47, false);
        assert!(result.contains("[ ]"));
    }

    #[test]
    fn test_format_item_focused_marker() {
        let item = SelectItem {
            name: "test".into(),
            description: "desc".into(),
            selected: false,
        };
        let focused = format_item(0, &item, 10, 47, true);
        let unfocused = format_item(0, &item, 10, 47, false);
        assert!(focused.starts_with(">"));
        assert!(unfocused.starts_with(" "));
    }

    #[test]
    fn test_format_item_numbering() {
        let item = SelectItem {
            name: "test".into(),
            description: "desc".into(),
            selected: false,
        };
        assert!(format_item(0, &item, 10, 47, false).contains(" 1."));
        assert!(format_item(9, &item, 10, 47, false).contains("10."));
        assert!(format_item(33, &item, 10, 47, false).contains("34."));
    }

    #[test]
    fn test_format_item_truncation() {
        let item = SelectItem {
            name: "very-long-name-that-should-be-truncated".into(),
            description: "This is a very long description that should definitely be truncated"
                .into(),
            selected: false,
        };
        let result = format_item(0, &item, 10, 47, false);
        assert!(result.contains("very-lo..."));
    }

    #[test]
    fn test_format_item_multibyte_no_panic() {
        let item = SelectItem {
            name: "setup-pre-commit".into(),
            description: "Set up Husky pre-commit hooks with lint-staged (Prettier), type checking, and tests".into(),
            selected: true,
        };
        let result = format_item(0, &item, 20, 47, false);
        assert!(result.contains("[x]"));
    }

    #[test]
    fn test_format_item_cyrillic_name() {
        let item = SelectItem {
            name: "настройка".into(),
            description: "Тестовое описание".into(),
            selected: false,
        };
        let result = format_item(0, &item, 20, 47, false);
        assert!(result.contains("настройка"));
    }

    // === alignment verification ===

    #[test]
    fn test_format_item_alignment() {
        let items = [
            SelectItem { name: "setup-pre-commit".into(), description: "Set up Husky pre-commit hooks with lint-staged (Prettier), type checking, and tests".into(), selected: true },
            SelectItem { name: "improve-codebase-architecture".into(), description: "Scan a codebase for deepening opportunities, produce an architectural refactor plan, and produce tiny forward-commits".into(), selected: true },
            SelectItem { name: "scaffold-exercises".into(), description: "Create exercise directory structures with section files, instructions, and test bases".into(), selected: true },
            SelectItem { name: "git-guardrails-claude-code".into(), description: "Set up Claude Code hooks to block dangerous git operations such as force pushes".into(), selected: true },
        ];

        let name_width = calc_name_width(&items);
        let desc_width = (80usize)
            .saturating_sub(14)
            .saturating_sub(name_width)
            .clamp(15, 60);

        let lines: Vec<String> = items
            .iter()
            .enumerate()
            .map(|(i, item)| format_item(i, item, name_width, desc_width, i == 0))
            .collect();

        let widths: Vec<usize> = lines.iter().map(|l| display_width(l)).collect();
        let expected = 14 + name_width + desc_width;
        for (i, w) in widths.iter().enumerate() {
            assert_eq!(
                *w, expected,
                "Line {} ({}) has display width {} != {}",
                i, lines[i], w, expected
            );
        }

        let sep_pos: Vec<usize> = lines
            .iter()
            .map(|l| {
                let pre = l.split(" - ").next().unwrap();
                display_width(pre)
            })
            .collect();
        for pair in sep_pos.windows(2) {
            assert_eq!(
                pair[0], pair[1],
                "Misaligned separator: '{}' vs '{}'",
                lines[0], lines[1]
            );
        }
    }

    // === build_render_buffer ===

    fn render_at(items: &[SelectItem], cursor: usize) -> String {
        let mut state = TuiState::new(items.len(), items.len().max(1));
        state.cursor = cursor;
        build_render_buffer(items, &state, 40)
    }

    #[test]
    fn test_buffer_starts_with_clear_screen() {
        let items = vec![SelectItem {
            name: "a".into(),
            description: "d".into(),
            selected: true,
        }];
        let buf = render_at(&items, 0);
        assert!(
            buf.starts_with("\x1B[2J\x1B[1;1H"),
            "Buffer must start with clear-screen + cursor-home escape"
        );
    }

    #[test]
    fn test_buffer_all_lines_end_with_crlf() {
        let items = vec![
            SelectItem {
                name: "a".into(),
                description: "desc a".into(),
                selected: true,
            },
            SelectItem {
                name: "b".into(),
                description: "desc b".into(),
                selected: false,
            },
        ];
        let buf = render_at(&items, 0);

        let lf_count = buf.matches('\n').count();
        let crlf_count = buf.matches("\r\n").count();
        assert_eq!(
            lf_count, crlf_count,
            "Every \\n must be part of \\r\\n (no bare LF in raw mode)"
        );
        assert!(crlf_count > 0, "Buffer must contain at least one CRLF");
    }

    #[test]
    fn test_buffer_has_header() {
        let items = vec![SelectItem {
            name: "skill".into(),
            description: "desc".into(),
            selected: true,
        }];
        let buf = render_at(&items, 0);
        assert!(buf.contains("Select skills to install"));
        assert!(buf.contains("1/1 selected"));
        assert!(buf.contains("Arrows/j/k: navigate"));
    }

    #[test]
    fn test_buffer_header_shows_correct_counts() {
        let items = vec![
            SelectItem {
                name: "a".into(),
                description: "".into(),
                selected: true,
            },
            SelectItem {
                name: "b".into(),
                description: "".into(),
                selected: false,
            },
            SelectItem {
                name: "c".into(),
                description: "".into(),
                selected: true,
            },
        ];
        let buf = render_at(&items, 0);
        assert!(buf.contains("Select skills to install"));
        assert!(buf.contains("2/3 selected"));
    }

    #[test]
    fn test_buffer_contains_all_items() {
        let items = vec![
            SelectItem {
                name: "alpha".into(),
                description: "first".into(),
                selected: true,
            },
            SelectItem {
                name: "beta".into(),
                description: "second".into(),
                selected: true,
            },
            SelectItem {
                name: "gamma".into(),
                description: "third".into(),
                selected: false,
            },
        ];
        let buf = render_at(&items, 0);

        for item in &items {
            assert!(
                buf.contains(&item.name),
                "Buffer must contain item name '{}'",
                item.name
            );
            assert!(
                buf.contains(&item.description),
                "Buffer must contain item description '{}'",
                item.description
            );
        }
    }

    #[test]
    fn test_buffer_focused_item_has_bold_codes() {
        let items = vec![
            SelectItem {
                name: "skill-alpha".into(),
                description: "first skill".into(),
                selected: true,
            },
            SelectItem {
                name: "skill-beta".into(),
                description: "second skill".into(),
                selected: true,
            },
            SelectItem {
                name: "skill-gamma".into(),
                description: "third skill".into(),
                selected: true,
            },
        ];
        // Cursor on item 1 (middle)
        let buf = render_at(&items, 1);

        let focused_line = buf
            .lines()
            .find(|line| line.contains("\x1B[7m"))
            .expect("focused row uses reverse video");
        let plain = plain_frame(focused_line);
        assert!(
            plain.contains(&items[1].name),
            "focused row must contain the item name"
        );
        assert!(
            plain.starts_with('>'),
            "focused row starts with '>': {plain}"
        );
    }

    #[test]
    fn test_buffer_only_one_focused_reverse_row() {
        let items: Vec<SelectItem> = (0..10)
            .map(|i| SelectItem {
                name: format!("skill-{}", i),
                description: format!("desc {}", i),
                selected: true,
            })
            .collect();
        let buf = render_at(&items, 5);

        assert_eq!(
            buf.lines().filter(|line| line.contains("\x1B[7m")).count(),
            1,
            "exactly one focused row"
        );
        assert!(buf.contains("\x1B[1m"), "the title is bold");
    }

    #[test]
    fn test_buffer_footer_with_selection() {
        let items = vec![
            SelectItem {
                name: "a".into(),
                description: "d".into(),
                selected: true,
            },
            SelectItem {
                name: "b".into(),
                description: "d".into(),
                selected: true,
            },
        ];
        let buf = render_at(&items, 0);
        assert!(buf.contains("install 2 skill(s)"));
        assert!(!buf.contains("Select at least one skill"));
    }

    #[test]
    fn test_buffer_footer_without_selection() {
        let items = vec![SelectItem {
            name: "a".into(),
            description: "d".into(),
            selected: false,
        }];
        let buf = render_at(&items, 0);
        assert!(buf.contains("Select at least one skill"));
        assert!(!buf.contains("install 1 skill(s)"));
    }

    #[test]
    fn test_buffer_item_line_has_crlf_after_bold_reset() {
        let items = vec![
            SelectItem {
                name: "a".into(),
                description: "d".into(),
                selected: true,
            },
            SelectItem {
                name: "b".into(),
                description: "d".into(),
                selected: true,
            },
        ];
        // Focus first item
        let buf = render_at(&items, 0);

        // The focused row is reset before its line break in raw mode.
        let focused_line = buf
            .lines()
            .find(|line| line.contains("\x1B[7m"))
            .expect("focused row");
        assert!(
            focused_line.ends_with("\x1B[0m"),
            "focused row resets before CRLF"
        );
    }

    // === cursor navigation logic ===

    #[test]
    fn test_cursor_up_boundary() {
        let mut cursor = 0usize;
        cursor = cursor.saturating_sub(1);
        assert_eq!(cursor, 0);
    }

    #[test]
    fn test_cursor_down_boundary() {
        let len = 5usize;
        let mut cursor = 4usize;
        if cursor < len - 1 {
            cursor += 1;
        }
        assert_eq!(cursor, 4);
    }

    #[test]
    fn test_cursor_up_middle() {
        let mut cursor = 3usize;
        cursor = cursor.saturating_sub(1);
        assert_eq!(cursor, 2);
    }

    #[test]
    fn test_cursor_down_middle() {
        let len = 10usize;
        let mut cursor = 3usize;
        if cursor < len - 1 {
            cursor += 1;
        }
        assert_eq!(cursor, 4);
    }

    // === selection logic ===

    #[test]
    fn test_toggle_selection() {
        let mut items = [
            SelectItem {
                name: "a".into(),
                description: "".into(),
                selected: false,
            },
            SelectItem {
                name: "b".into(),
                description: "".into(),
                selected: true,
            },
        ];
        items[0].selected = !items[0].selected;
        items[1].selected = !items[1].selected;
        assert!(items[0].selected);
        assert!(!items[1].selected);
    }

    #[test]
    fn test_select_all_toggle() {
        let mut items = [
            SelectItem {
                name: "a".into(),
                description: "".into(),
                selected: false,
            },
            SelectItem {
                name: "b".into(),
                description: "".into(),
                selected: false,
            },
        ];
        let all_selected = items.iter().all(|i| i.selected);
        for item in items.iter_mut() {
            item.selected = !all_selected;
        }
        assert!(items.iter().all(|i| i.selected));

        let all_selected = items.iter().all(|i| i.selected);
        for item in items.iter_mut() {
            item.selected = !all_selected;
        }
        assert!(items.iter().all(|i| !i.selected));
    }

    #[test]
    fn test_select_none() {
        let mut items = [
            SelectItem {
                name: "a".into(),
                description: "".into(),
                selected: true,
            },
            SelectItem {
                name: "b".into(),
                description: "".into(),
                selected: true,
            },
        ];
        for item in items.iter_mut() {
            item.selected = false;
        }
        assert!(items.iter().all(|i| !i.selected));
    }

    #[test]
    fn test_any_selected_check() {
        let items = [
            SelectItem {
                name: "a".into(),
                description: "".into(),
                selected: false,
            },
            SelectItem {
                name: "b".into(),
                description: "".into(),
                selected: true,
            },
        ];
        assert!(items.iter().any(|i| i.selected));

        let items2 = [SelectItem {
            name: "a".into(),
            description: "".into(),
            selected: false,
        }];
        assert!(!items2.iter().any(|i| i.selected));
    }

    // === handle_key ===

    fn two_items() -> [SelectItem; 2] {
        [
            SelectItem {
                name: "a".into(),
                description: "".into(),
                selected: false,
            },
            SelectItem {
                name: "b".into(),
                description: "".into(),
                selected: true,
            },
        ]
    }

    #[test]
    fn test_handle_key_cancel() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        assert!(handle_key(key(KeyCode::Char('q')), &mut items, &mut state).is_some());
        assert!(handle_key(key(KeyCode::Esc), &mut items, &mut state).is_some());
    }

    #[test]
    fn test_handle_key_up_boundary() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        handle_key(key(KeyCode::Up), &mut items, &mut state);
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn test_handle_key_up_middle() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        state.cursor = 1;
        handle_key(key(KeyCode::Char('k')), &mut items, &mut state);
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn test_handle_key_down_boundary() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        state.cursor = 1;
        handle_key(key(KeyCode::Down), &mut items, &mut state);
        assert_eq!(state.cursor, 1);
    }

    #[test]
    fn test_handle_key_down_middle() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        handle_key(key(KeyCode::Char('j')), &mut items, &mut state);
        assert_eq!(state.cursor, 1);
    }

    #[test]
    fn test_handle_key_space_toggles() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        handle_key(key(KeyCode::Char(' ')), &mut items, &mut state);
        assert!(items[0].selected);
    }

    #[test]
    fn test_handle_key_a_selects_all_and_n_clears() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        handle_key(key(KeyCode::Char('a')), &mut items, &mut state);
        assert!(items.iter().all(|i| i.selected));
        handle_key(key(KeyCode::Char('A')), &mut items, &mut state);
        assert!(items.iter().all(|i| i.selected));
        handle_key(key(KeyCode::Char('n')), &mut items, &mut state);
        assert!(items.iter().all(|i| !i.selected));
    }

    #[test]
    fn test_handle_key_n_clears_all() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        handle_key(key(KeyCode::Char('n')), &mut items, &mut state);
        assert!(items.iter().all(|i| !i.selected));
    }

    #[test]
    fn test_handle_key_enter_confirms_when_selected() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        let result = handle_key(key(KeyCode::Enter), &mut items, &mut state);
        assert!(matches!(result, Some(Ok(()))));
    }

    #[test]
    fn test_handle_key_enter_noop_when_none_selected() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        handle_key(key(KeyCode::Char('n')), &mut items, &mut state);
        assert!(handle_key(key(KeyCode::Enter), &mut items, &mut state).is_none());
    }

    #[test]
    fn test_handle_key_unknown_noop() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        assert!(handle_key(key(KeyCode::Char('x')), &mut items, &mut state).is_none());
    }

    // === filter-mode keys ===

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::empty())
    }

    fn key_ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn three_items() -> [SelectItem; 3] {
        [
            make_item("azure-visualizer", "Azure graphs"),
            make_item("qdrant-search", "Qdrant relevance"),
            make_item("alpha", "first"),
        ]
    }

    #[test]
    fn test_slash_focuses_filter() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        let result = handle_key(key(KeyCode::Char('/')), &mut items, &mut state);
        assert!(result.is_none());
        assert!(state.filter.focused);
    }

    #[test]
    fn test_typing_q_in_filter_types_it_does_not_cancel() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.focused = true;
        let result = handle_key(key(KeyCode::Char('q')), &mut items, &mut state);
        assert!(result.is_none());
        assert_eq!(state.filter.query, "q");
        assert_eq!(state.filtered, vec![1]);
    }

    #[test]
    fn test_typing_a_in_filter_types_it_does_not_toggle() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.focused = true;
        handle_key(key(KeyCode::Char('a')), &mut items, &mut state);
        assert_eq!(state.filter.query, "a");
        assert!(items.iter().all(|i| !i.selected));
    }

    #[test]
    fn test_alt_space_in_filter_types_space() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.focused = true;
        for c in "nt se".chars() {
            let event = if c == ' ' {
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT)
            } else {
                key(KeyCode::Char(c))
            };
            handle_key(event, &mut items, &mut state);
        }
        assert_eq!(state.filter.query, "nt se");
    }

    #[test]
    fn test_backspace_edits_query_and_recomputes() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.focused = true;
        state.filter.query = "qdr".to_string();
        state.refilter(&items);
        handle_key(key(KeyCode::Backspace), &mut items, &mut state);
        assert_eq!(state.filter.query, "qd");
        assert_eq!(state.filtered, vec![1]);
    }

    #[test]
    fn test_ctrl_u_clears_query() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.focused = true;
        state.filter.query = "qdr".to_string();
        state.refilter(&items);
        handle_key(key_ctrl('u'), &mut items, &mut state);
        assert!(state.filter.query.is_empty());
        assert_eq!(state.filtered, vec![2, 0, 1]);
    }

    #[test]
    fn test_esc_in_filter_unfocuses_and_keeps_query() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.focused = true;
        state.filter.query = "q".to_string();
        let result = handle_key(key(KeyCode::Esc), &mut items, &mut state);
        assert!(result.is_none());
        assert!(!state.filter.focused);
        assert_eq!(state.filter.query, "q");
    }

    #[test]
    fn test_esc_unfocused_cancels() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        let result = handle_key(key(KeyCode::Esc), &mut items, &mut state);
        assert!(result.is_some());
        assert!(result.unwrap().is_err());
    }

    #[test]
    fn test_a_toggles_only_filtered() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.query = "azure".to_string();
        state.refilter(&items);
        handle_key(key(KeyCode::Char('a')), &mut items, &mut state);
        assert!(items[0].selected);
        assert!(!items[1].selected);
        assert!(!items[2].selected);
    }

    #[test]
    fn test_n_clears_only_filtered() {
        let mut items = three_items();
        items[0].selected = true;
        items[2].selected = true;
        let mut state = TuiState::new(items.len(), 10);
        state.filter.query = "azure".to_string();
        state.refilter(&items);
        handle_key(key(KeyCode::Char('n')), &mut items, &mut state);
        assert!(!items[0].selected);
        assert!(items[2].selected);
    }

    #[test]
    fn test_arrows_move_in_filter_mode() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.focused = true;
        handle_key(key(KeyCode::Down), &mut items, &mut state);
        assert_eq!(state.cursor, 1);
        handle_key(key(KeyCode::Up), &mut items, &mut state);
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn test_keys_noop_on_empty_filter() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.focused = true;
        state.filter.query = "zzz".to_string();
        state.refilter(&items);
        assert!(state.filtered.is_empty());
        assert!(handle_key(key(KeyCode::Down), &mut items, &mut state).is_none());
        assert!(handle_key(key(KeyCode::Char(' ')), &mut items, &mut state).is_none());
        assert!(handle_key(key(KeyCode::Enter), &mut items, &mut state).is_none());
        assert_eq!(state.cursor, 0);
        assert!(items.iter().all(|i| !i.selected));
    }

    // === viewport render ===

    #[test]
    fn test_buffer_shows_viewport_window_with_indicators() {
        let items: Vec<SelectItem> = (0..10)
            .map(|i| make_item(&format!("skill-{i:02}"), "desc"))
            .collect();
        let mut state = TuiState::new(items.len(), 4);
        state.cursor = 5;
        state.offset = 3;
        let buf = build_render_buffer(&items, &state, 20);
        assert!(buf.contains("skill-03"));
        assert!(buf.contains("skill-06"));
        assert!(!buf.contains("skill-00"));
        assert!(!buf.contains("skill-09"));
        assert!(buf.contains("more above"));
        assert!(buf.contains("more below"));
    }

    #[test]
    fn test_buffer_no_indicators_when_all_visible() {
        let items = vec![make_item("a", "x"), make_item("b", "y")];
        let state = TuiState::new(items.len(), 10);
        let buf = build_render_buffer(&items, &state, 20);
        assert!(!buf.contains("more above"));
        assert!(!buf.contains("more below"));
    }

    #[test]
    fn test_buffer_shows_filter_line_with_counts() {
        let items = vec![make_item("azure-x", "d"), make_item("other", "d")];
        let mut state = TuiState::new(items.len(), 10);
        state.filter.query = "azure".to_string();
        state.filter.focused = true;
        state.refilter(&items);
        let buf = build_render_buffer(&items, &state, 20);
        assert!(buf.contains("Filter"));
        assert!(buf.contains("azure"));
        assert!(buf.contains("[1/2 shown]"));
    }

    #[test]
    fn test_buffer_focused_hints_differ_from_unfocused() {
        let items = vec![make_item("a", "x")];
        let plain = TuiState::new(items.len(), 10);
        let mut focused_state = TuiState::new(items.len(), 10);
        focused_state.filter.focused = true;
        let a = build_render_buffer(&items, &plain, 20);
        let b = build_render_buffer(&items, &focused_state, 20);
        assert!(a.contains("/: filter"));
        assert!(b.contains("Alt-Space: space"));
        assert!(!b.contains("/: filter"));
    }

    #[test]
    fn test_buffer_empty_filter_shows_no_matches() {
        let items = vec![make_item("a", "x")];
        let mut state = TuiState::new(items.len(), 10);
        state.filter.query = "zzz".to_string();
        state.filter.focused = true;
        state.refilter(&items);
        let buf = build_render_buffer(&items, &state, 20);
        assert!(buf.contains("No matches for \"zzz\""));
    }

    #[test]
    fn test_hints_fit_80_columns() {
        // Guards the CHROME_ROWS budget: a hint wider than the fallback
        // terminal width would wrap to a second row and clip the viewport.
        assert!(display_width(HINTS_UNFOCUSED) <= MENU_FALLBACK_COLS as usize);
        assert!(display_width(HINTS_FOCUSED) <= MENU_FALLBACK_COLS as usize);
    }

    #[test]
    fn test_space_toggles_highlighted_filtered_item() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.query = "qdrant".to_string();
        state.refilter(&items);
        assert_eq!(state.filtered, vec![1]);
        handle_key(key(KeyCode::Char(' ')), &mut items, &mut state);
        assert!(items[1].selected);
        assert!(!items[0].selected);
        assert!(!items[2].selected);
    }

    #[test]
    fn test_format_item_numbering_alignment_for_three_digits() {
        let item = make_item("skill", "d");
        let single = format_item(0, &item, 10, 20, false);
        let triple = format_item(99, &item, 10, 20, false);
        assert_eq!(display_width(&single), display_width(&triple));
    }

    // === substring filter ===

    fn make_item(name: &str, desc: &str) -> SelectItem {
        SelectItem {
            name: name.to_string(),
            description: desc.to_string(),
            selected: false,
        }
    }

    #[test]
    fn test_apply_filter_empty_query_returns_all() {
        let items = vec![make_item("alpha", "first"), make_item("beta", "second")];
        assert_eq!(apply_filter(&items, ""), vec![0, 1]);
    }

    #[test]
    fn test_apply_filter_matches_name_case_insensitive() {
        let items = vec![
            make_item("azure-visualizer", "x"),
            make_item("qdrant-search", "y"),
        ];
        assert_eq!(apply_filter(&items, "AZURE"), vec![0]);
        assert_eq!(apply_filter(&items, "qdrant"), vec![1]);
    }

    #[test]
    fn test_apply_filter_matches_description() {
        let items = vec![
            make_item("a", "Prompt optimization guide"),
            make_item("b", "other"),
        ];
        assert_eq!(apply_filter(&items, "prompt opt"), vec![0]);
    }

    #[test]
    fn test_apply_filter_no_match_returns_empty() {
        let items = vec![make_item("alpha", "first")];
        assert!(apply_filter(&items, "zzz").is_empty());
    }

    #[test]
    fn test_apply_filter_does_not_touch_selection() {
        let mut items = vec![make_item("alpha", "first"), make_item("beta", "second")];
        items[0].selected = true;
        let _ = apply_filter(&items, "beta");
        assert!(items[0].selected);
        assert!(!items[1].selected);
    }

    // === viewport geometry ===

    #[test]
    fn test_clamp_view_offset_keeps_cursor_visible_down() {
        // 100 items, height 10, cursor moved to 10 while offset 0 → offset becomes 1.
        assert_eq!(clamp_view_offset(10, 0, 10, 100), 1);
    }

    #[test]
    fn test_clamp_view_offset_keeps_cursor_visible_up() {
        assert_eq!(clamp_view_offset(3, 5, 10, 100), 3);
    }

    #[test]
    fn test_clamp_view_offset_never_negative_scroll() {
        assert_eq!(clamp_view_offset(0, 0, 10, 100), 0);
    }

    #[test]
    fn test_clamp_view_offset_clamps_at_end() {
        // Last item visible without overscrolling: 100 - 10 = 90.
        assert_eq!(clamp_view_offset(99, 0, 10, 100), 90);
    }

    #[test]
    fn test_clamp_view_offset_short_list() {
        assert_eq!(clamp_view_offset(2, 0, 10, 3), 0);
    }

    #[test]
    fn test_clamp_view_offset_empty() {
        assert_eq!(clamp_view_offset(0, 0, 10, 0), 0);
    }

    #[test]
    fn test_page_step_down_and_up() {
        assert_eq!(page_step(5, 100, 10, true), 15);
        assert_eq!(page_step(15, 100, 10, false), 5);
    }

    #[test]
    fn test_page_step_clamps_at_bounds() {
        assert_eq!(page_step(95, 100, 10, true), 99);
        assert_eq!(page_step(5, 100, 10, false), 0);
        assert_eq!(page_step(0, 0, 10, true), 0);
    }

    #[test]
    fn test_view_height_subtracts_chrome() {
        assert_eq!(view_height(24), 24 - CHROME_ROWS as usize);
        assert_eq!(view_height(5), 0);
    }

    #[test]
    fn test_state_new_covers_all_unfocused() {
        let state = TuiState::new(3, 10);
        assert_eq!(state.filtered, vec![0, 1, 2]);
        assert_eq!(state.cursor, 0);
        assert_eq!(state.offset, 0);
        assert_eq!(state.height, 10);
        assert!(!state.filter.focused);
        assert!(state.filter.query.is_empty());
    }

    #[test]
    fn test_goto_moves_and_follows_with_viewport() {
        let mut state = TuiState::new(100, 10);
        state.goto(50);
        assert_eq!(state.cursor, 50);
        assert_eq!(state.offset, 41);
        state.goto(0);
        assert_eq!(state.cursor, 0);
        assert_eq!(state.offset, 0);
    }

    #[test]
    fn test_goto_clamps_past_end() {
        let mut state = TuiState::new(3, 10);
        state.goto(usize::MAX);
        assert_eq!(state.cursor, 2);
        assert_eq!(state.offset, 0);
    }

    #[test]
    fn test_goto_empty_is_safe() {
        let mut state = TuiState::new(0, 10);
        state.goto(5);
        assert_eq!(state.cursor, 0);
        assert_eq!(state.offset, 0);
    }

    #[test]
    fn test_refilter_recomputes_and_resets() {
        let items = vec![make_item("azure-x", "d"), make_item("other", "d")];
        let mut state = TuiState::new(2, 10);
        state.cursor = 1;
        state.filter.query = "azure".to_string();
        state.refilter(&items);
        assert_eq!(state.filtered, vec![0]);
        assert_eq!(state.cursor, 0);
        assert_eq!(state.offset, 0);
    }
    #[test]
    fn search_tab_opens_selected_view_without_changing_query() {
        let mut items = three_items();
        items[1].selected = true;
        let mut state = TuiState::new(items.len(), 10);
        for c in "/qdrant".chars() {
            handle_key(key(KeyCode::Char(c)), &mut items, &mut state);
        }
        handle_key(key(KeyCode::Tab), &mut items, &mut state);
        assert!(state.selected_only);
        assert!(!state.filter.focused);
        assert_eq!(state.filter.query, "qdrant");
        assert_eq!(state.filtered, vec![1]);
        handle_key(key(KeyCode::Tab), &mut items, &mut state);
        assert!(!state.selected_only);
        assert!(items[1].selected);
    }

    #[test]
    fn held_space_does_not_toggle_selection_back_off() {
        for searching in [false, true] {
            let mut items = three_items();
            let mut state = TuiState::new(items.len(), 10);
            state.filter.focused = searching;
            handle_key(key(KeyCode::Char(' ')), &mut items, &mut state);
            let mut repeat = key(KeyCode::Char(' '));
            repeat.kind = KeyEventKind::Repeat;
            handle_key(repeat, &mut items, &mut state);
            assert!(items[0].selected);
        }
    }

    #[test]
    fn repeated_navigation_and_search_text_still_work() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        let mut down = key(KeyCode::Down);
        down.kind = KeyEventKind::Repeat;
        handle_key(down, &mut items, &mut state);
        assert_eq!(state.cursor, 1);
        handle_key(key(KeyCode::Char('/')), &mut items, &mut state);
        let mut text = key(KeyCode::Char('a'));
        text.kind = KeyEventKind::Repeat;
        handle_key(text, &mut items, &mut state);
        assert_eq!(state.filter.query, "a");
        assert!(items.iter().all(|item| !item.selected));
    }

    #[test]
    fn key_release_never_edits_search_or_toggles_selection() {
        for searching in [false, true] {
            let mut items = three_items();
            let mut state = TuiState::new(items.len(), 10);
            state.filter.focused = searching;
            for code in [KeyCode::Char(' '), KeyCode::Char('a'), KeyCode::Enter] {
                let mut event = key(code);
                event.kind = KeyEventKind::Release;
                assert!(handle_key(event, &mut items, &mut state).is_none());
            }
            assert!(state.filter.query.is_empty());
            assert!(items.iter().all(|item| !item.selected));
        }
    }

    #[test]
    fn shared_list_picker_search_supports_selection_and_selected_view() {
        let mut items = vec![
            ListItem {
                name: "alpha".into(),
                ..ListItem::default()
            },
            ListItem {
                name: "beta".into(),
                ..ListItem::default()
            },
        ];
        let mut state = TuiState::new(items.len(), 10);
        for c in "/beta".chars() {
            handle_key(key(KeyCode::Char(c)), &mut items, &mut state);
        }
        handle_key(key(KeyCode::Char(' ')), &mut items, &mut state);
        handle_key(key(KeyCode::Tab), &mut items, &mut state);
        assert_eq!(state.filtered, vec![1]);
        assert!(state.selected_only);
        assert!(items[1].selected);
        assert!(!items[0].selected);
        assert!(matches!(
            handle_key(key(KeyCode::Enter), &mut items, &mut state),
            Some(Ok(()))
        ));
    }

    #[test]
    fn held_enter_does_not_accept_next_picker() {
        let mut items = three_items();
        items[0].selected = true;
        let mut state = TuiState::new(items.len(), 10);
        let mut repeat = key(KeyCode::Enter);
        repeat.kind = KeyEventKind::Repeat;
        assert!(handle_key(repeat, &mut items, &mut state).is_none());
    }

    #[test]
    fn filter_space_selects_match_and_enter_accepts() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        for c in "/qdrant".chars() {
            handle_key(key(KeyCode::Char(c)), &mut items, &mut state);
        }
        handle_key(key(KeyCode::Char(' ')), &mut items, &mut state);
        assert!(items[1].selected);
        assert!(!items[0].selected);
        assert!(!items[2].selected);
        assert_eq!(state.filter.query, "qdrant");
        assert!(matches!(
            handle_key(key(KeyCode::Enter), &mut items, &mut state),
            Some(Ok(()))
        ));
    }

    #[test]
    fn filter_enter_accepts_focused_match_when_nothing_selected() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        for c in "/qdrant".chars() {
            handle_key(key(KeyCode::Char(c)), &mut items, &mut state);
        }
        assert!(matches!(
            handle_key(key(KeyCode::Enter), &mut items, &mut state),
            Some(Ok(()))
        ));
        assert!(items[1].selected);
        assert!(!items[0].selected);
        assert!(!items[2].selected);
    }

    #[test]
    fn filter_enter_preserves_hidden_selection_without_selecting_match() {
        let mut items = three_items();
        items[0].selected = true;
        let mut state = TuiState::new(items.len(), 10);
        for c in "/qdrant".chars() {
            handle_key(key(KeyCode::Char(c)), &mut items, &mut state);
        }
        assert!(matches!(
            handle_key(key(KeyCode::Enter), &mut items, &mut state),
            Some(Ok(()))
        ));
        assert!(items[0].selected);
        assert!(!items[1].selected);
    }

    #[test]
    fn filter_enter_with_no_matches_does_not_select_or_accept() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        for c in "/no-match".chars() {
            handle_key(key(KeyCode::Char(c)), &mut items, &mut state);
        }
        assert!(handle_key(key(KeyCode::Enter), &mut items, &mut state).is_none());
        assert!(items.iter().all(|item| !item.selected));
    }

    #[test]
    fn filter_enter_in_review_never_confirms_removal() {
        let mut items = three_items();
        let mut state = TuiState::new(items.len(), 10);
        state.mode = ListMode::Review;
        handle_key(key(KeyCode::Char('/')), &mut items, &mut state);
        assert!(matches!(
            handle_key(key(KeyCode::Enter), &mut items, &mut state),
            Some(Err(_))
        ));
        assert!(items.iter().all(|item| !item.selected));
    }

    #[test]
    fn scalable_ctrl_c_cancels_search() {
        let mut items = two_items();
        let mut state = TuiState::new(items.len(), 10);
        state.filter.focused = true;
        assert!(matches!(
            handle_key(key_ctrl('c'), &mut items, &mut state),
            Some(Err(_))
        ));
    }

    #[test]
    fn scalable_filter_words_match_across_fields() {
        let items = vec![make_item("rust-audit", "Security checks")];
        assert_eq!(apply_filter(&items, "CHECKS rust"), vec![0]);
    }

    #[test]
    fn scalable_short_terminal_does_not_overflow() {
        assert_eq!(view_height(3), 0);
    }

    #[test]
    fn scalable_tab_reviews_selection_without_losing_hidden_choices() {
        let mut items: Vec<_> = (0..1000)
            .map(|i| make_item(&format!("skill-{i:04}"), "description"))
            .collect();
        items[990].selected = true;
        items[2].selected = true;
        let mut state = TuiState::new(items.len(), 10);
        handle_key(key(KeyCode::Tab), &mut items, &mut state);
        assert_eq!(state.filtered, vec![2, 990]);
        state.filter.query = "0990".into();
        state.refilter(&items);
        assert_eq!(state.filtered, vec![990]);
        let buf = build_render_buffer(&items, &state, 40);
        assert!(buf.contains("1 hidden"));
        handle_key(key(KeyCode::Char('n')), &mut items, &mut state);
        assert!(items[2].selected);
        assert!(!items[990].selected);
        assert!(state.filtered.is_empty());
    }

    fn plain_frame(frame: &str) -> String {
        let mut plain = String::new();
        let mut chars = frame.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                if chars.next() == Some('[') {
                    for a in chars.by_ref() {
                        if a.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            } else {
                plain.push(c);
            }
        }
        plain
    }

    #[test]
    fn scalable_renderer_fits_height_and_sanitizes_metadata() {
        let items: Vec<_> = (0..1000)
            .map(|i| make_item(&format!("skill-{i}"), "bad\nline\r\t\x1b[31mtext"))
            .collect();
        let state = TuiState::new(items.len(), view_height(24));
        let frame = build_render_buffer(&items, &state, 40);
        assert!(!frame.contains("bad\nline"));
        let plain = plain_frame(&frame);
        assert!(
            plain.lines().count() <= 24,
            "{} rows",
            plain.lines().count()
        );
        assert!(plain.lines().all(|line| display_width(line) < 80));
    }

    #[test]
    fn scalable_details_reveal_long_description_tail() {
        let mut items = vec![make_item(
            "skill",
            &format!("{} tail-visible", "long description ".repeat(100)),
        )];
        let mut state = TuiState::new(items.len(), 10);
        handle_key(key(KeyCode::Char('d')), &mut items, &mut state);
        handle_key(key(KeyCode::End), &mut items, &mut state);
        let frame = build_render_buffer(&items, &state, 40);
        assert!(frame.contains("tail-visible"));
    }

    #[test]
    fn scalable_metadata_search_preserves_source_order() {
        let items = vec![
            ListItem {
                name: "alpha".into(),
                source: "z/repo".into(),
                description: "security".into(),
                ..ListItem::default()
            },
            ListItem {
                name: "beta".into(),
                source: "a/repo".into(),
                description: "security".into(),
                ..ListItem::default()
            },
        ];
        let mut state = TuiState::new(2, 10);
        state.filter.query = "security repo".into();
        state.refilter(&items);
        assert_eq!(state.filtered, vec![1, 0]);
        state.filter.query = "z/repo alpha".into();
        state.refilter(&items);
        assert_eq!(state.filtered, vec![0]);
    }

    #[test]
    fn scalable_browse_and_review_never_toggle_items() {
        for mode in [ListMode::Browse, ListMode::Review] {
            let mut items = two_items();
            let mut state = TuiState::new(2, 10);
            state.mode = mode;
            for code in [KeyCode::Char(' '), KeyCode::Char('a'), KeyCode::Tab] {
                handle_key(key(code), &mut items, &mut state);
            }
            assert_eq!(
                items.iter().map(|i| i.selected).collect::<Vec<_>>(),
                vec![false, true]
            );
            if mode == ListMode::Review {
                assert!(matches!(
                    handle_key(key(KeyCode::Enter), &mut items, &mut state),
                    Some(Err(_))
                ));
                state.filter.focused = true;
                assert!(handle_key(key(KeyCode::Char('y')), &mut items, &mut state).is_none());
                state.filter.focused = false;
                assert!(matches!(
                    handle_key(key(KeyCode::Char('y')), &mut items, &mut state),
                    Some(Ok(()))
                ));
            }
        }
    }

    #[test]
    fn scalable_frames_fit_resized_terminals() {
        let mut items: Vec<_> = (0..1000)
            .map(|i| ListItem {
                name: format!("скилл-{i}-{}", "界".repeat(30)),
                source: "owner/very-long-repo".into(),
                version: "1.0.0".into(),
                status: "tracked".into(),
                description: "long description ".repeat(50),
                ..ListItem::default()
            })
            .collect();
        let mut state = TuiState::new(1000, 10);
        for (cols, rows) in [(120, 40), (80, 24), (40, 12), (8, 3)] {
            state.resize(cols, rows);
            state.goto(999);
            for details in [false, true] {
                state.details = details;
                let frame = plain_frame(&build_render_buffer(&items, &state, 0));
                assert!(frame.lines().count() <= rows as usize);
                assert!(frame.lines().all(|l| display_width(l) < cols as usize));
            }
            if cols == 8 {
                assert!(handle_key(key(KeyCode::Char('y')), &mut items, &mut state).is_none());
                assert!(matches!(
                    handle_key(key_ctrl('c'), &mut items, &mut state),
                    Some(Err(_))
                ));
            }
        }
    }
    #[test]
    fn scalable_review_requires_unmodified_y() {
        let mut items = two_items();
        let mut state = TuiState::new(2, 10);
        state.mode = ListMode::Review;
        assert!(handle_key(key_ctrl('y'), &mut items, &mut state).is_none());
        assert!(
            handle_key(
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::ALT),
                &mut items,
                &mut state
            )
            .is_none()
        );
    }

    #[test]
    fn scalable_narrow_summary_keeps_hidden_selection_count() {
        let items: Vec<_> = (0..1000)
            .map(|i| ListItem {
                name: format!("skill-{i:04}"),
                selected: i < 2,
                ..ListItem::default()
            })
            .collect();
        let mut state = TuiState::new(1000, 2);
        state.resize(40, 12);
        state.filter.query = "skill-0000".into();
        state.refilter(&items);
        let frame = plain_frame(&build_render_buffer(&items, &state, 0));
        let title = frame.lines().next().unwrap();
        assert!(title.contains("2/1000 selected"), "{title}");
        assert!(title.contains("1 hidden"), "{title}");
    }
    #[test]
    fn scalable_read_only_headers_show_reviewed_count() {
        let items = two_items();
        let mut state = TuiState::new(2, 10);
        for mode in [ListMode::Browse, ListMode::Review] {
            state.mode = mode;
            let frame = plain_frame(&build_render_buffer(&items, &state, 0));
            assert!(frame.lines().next().unwrap().contains("2 skills"));
            assert!(!frame.lines().nth(1).unwrap().contains("selected"));
        }
    }
    #[test]
    fn scalable_select_matches_is_idempotent_and_scoped() {
        let mut items = two_items();
        items[0].selected = true;
        let mut state = TuiState::new(2, 10);
        state.filter.query = items[0].name.clone();
        state.refilter(&items);
        handle_key(key(KeyCode::Char('a')), &mut items, &mut state);
        assert!(items.iter().all(|i| i.selected));
        handle_key(key(KeyCode::Char('n')), &mut items, &mut state);
        assert!(!items[0].selected);
        assert!(items[1].selected);
    }

    #[test]
    fn scalable_wide_rows_keep_status_before_long_metadata() {
        let items = vec![ListItem {
            name: "skill".into(),
            source: "very-long-repository/".repeat(20),
            status: "failed".into(),
            ..ListItem::default()
        }];
        let state = TuiState::new(1, 14);
        let frame = plain_frame(&build_render_buffer(&items, &state, 0));
        assert!(frame.lines().nth(5).unwrap().contains("failed"));
    }
    #[test]
    fn scalable_narrow_details_keep_back_action_visible() {
        let items = two_items();
        let mut state = TuiState::new(2, 2);
        state.resize(40, 12);
        state.details = true;
        let frame = plain_frame(&build_render_buffer(&items, &state, 0));
        assert!(frame.lines().last().unwrap().contains("Esc: back"));
    }
    // === Manage mode (inventory mark & delete) ===

    fn manage_item(name: &str, removable: bool) -> ListItem {
        ListItem {
            name: name.into(),
            removable,
            ..ListItem::default()
        }
    }

    fn manage_state(count: usize) -> TuiState {
        let mut state = TuiState::new(count, 10);
        state.mode = ListMode::Manage;
        state
    }

    #[test]
    fn manage_space_toggles_mark() {
        let mut items = vec![manage_item("a", true), manage_item("b", true)];
        let mut state = manage_state(items.len());
        handle_key(key(KeyCode::Char(' ')), &mut items, &mut state);
        assert!(items[0].selected);
        handle_key(key(KeyCode::Char(' ')), &mut items, &mut state);
        assert!(!items[0].selected);
        assert!(!items[1].selected);
    }

    #[test]
    fn manage_space_on_untracked_sets_notice_without_mark() {
        let mut items = vec![manage_item("manual", false)];
        let mut state = manage_state(items.len());
        handle_key(key(KeyCode::Char(' ')), &mut items, &mut state);
        assert!(!items[0].selected);
        assert!(state.notice.as_deref().unwrap_or("").contains("untracked"));
    }

    #[test]
    fn manage_a_marks_only_removable_matches_and_n_clears() {
        let mut items = vec![
            manage_item("azure-a", true),
            manage_item("azure-manual", false),
            manage_item("other", true),
        ];
        let mut state = manage_state(items.len());
        state.filter.query = "azure".into();
        state.refilter(&items);
        handle_key(key(KeyCode::Char('a')), &mut items, &mut state);
        assert!(items[0].selected);
        assert!(!items[1].selected);
        assert!(!items[2].selected);
        handle_key(key(KeyCode::Char('n')), &mut items, &mut state);
        assert!(items.iter().all(|i| !i.selected));
    }

    #[test]
    fn manage_tab_shows_only_marked() {
        let mut items = vec![manage_item("a", true), manage_item("b", true)];
        items[1].selected = true;
        let mut state = manage_state(items.len());
        handle_key(key(KeyCode::Tab), &mut items, &mut state);
        assert!(state.selected_only);
        assert_eq!(state.filtered, vec![1]);
    }

    #[test]
    fn manage_x_requests_removal_of_marked_including_hidden() {
        let mut items = vec![manage_item("a", true), manage_item("b", true)];
        items[1].selected = true;
        let mut state = manage_state(items.len());
        state.filter.query = "a".into();
        state.refilter(&items);
        let result = handle_key(key(KeyCode::Char('x')), &mut items, &mut state);
        assert!(matches!(result, Some(Ok(()))));
        assert!(state.remove);
        assert!(items[1].selected);
    }

    #[test]
    fn manage_x_without_marks_auto_marks_focused() {
        let mut items = vec![manage_item("a", true), manage_item("b", true)];
        let mut state = manage_state(items.len());
        state.cursor = 1;
        let result = handle_key(key(KeyCode::Delete), &mut items, &mut state);
        assert!(matches!(result, Some(Ok(()))));
        assert!(state.remove);
        assert!(!items[0].selected);
        assert!(items[1].selected);
    }

    #[test]
    fn manage_x_on_untracked_focused_notices_without_removal() {
        let mut items = vec![manage_item("manual", false)];
        let mut state = manage_state(items.len());
        assert!(handle_key(key(KeyCode::Char('x')), &mut items, &mut state).is_none());
        assert!(!state.remove);
        assert!(!items[0].selected);
        assert!(state.notice.as_deref().unwrap_or("").contains("untracked"));
    }

    #[test]
    fn manage_enter_closes_without_removal() {
        let mut items = vec![manage_item("a", true)];
        let mut state = manage_state(items.len());
        assert!(matches!(
            handle_key(key(KeyCode::Enter), &mut items, &mut state),
            Some(Ok(()))
        ));
        assert!(!state.remove);
    }

    #[test]
    fn manage_render_shows_checkboxes_and_marked_count_only_when_marked() {
        let mut items = vec![manage_item("a", true), manage_item("b", true)];
        let mut state = manage_state(items.len());
        let unmarked = plain_frame(&build_render_buffer(&items, &state, 0));
        assert!(!unmarked.contains("[ ]"));
        assert!(!unmarked.contains("/2 marked"), "{unmarked}");
        items[0].selected = true;
        let marked = plain_frame(&build_render_buffer(&items, &state, 0));
        assert!(marked.contains("[x] a"), "{marked}");
        assert!(marked.contains("[ ] b"), "{marked}");
        assert!(marked.contains("1/2 marked"), "{marked}");
        state.mode = ListMode::Browse;
        let browse = plain_frame(&build_render_buffer(&items, &state, 0));
        assert!(!browse.contains("[x]"));
    }

    #[test]
    fn manage_footer_shows_notice_then_marked_prompt() {
        let mut items = vec![manage_item("a", true)];
        let mut state = manage_state(items.len());
        state.notice = Some("Removed 2 skill(s)".into());
        let frame = plain_frame(&build_render_buffer(&items, &state, 0));
        assert!(frame.contains("Removed 2 skill(s)"));
        state.notice = None;
        items[0].selected = true;
        let frame = plain_frame(&build_render_buffer(&items, &state, 0));
        assert!(frame.contains("x: remove 1 marked"), "{frame}");
    }

    #[test]
    fn resume_restores_filter_query_without_impossible_marked_view() {
        let mut items = vec![manage_item("grafana-one", true), manage_item("other", true)];
        items[0].selected = true;
        let mut state = manage_state(items.len());
        state.filter.query = "grafana".into();
        state.selected_only = true;
        state.refilter(&items);
        assert_eq!(state.filtered, vec![0]);
        let resume = state.resume(&items);
        assert_eq!(resume.query, "grafana");

        let mut next = manage_state(items.len());
        next.resume_from(&items, resume);
        assert_eq!(next.filter.query, "grafana");
        assert!(!next.selected_only, "a removal leaves no marks to view");
        assert_eq!(next.filtered, vec![0]);
    }

    #[test]
    fn marked_view_with_filter_explains_empty_result() {
        let items = vec![manage_item("alpha", true), manage_item("beta", true)];
        let mut state = manage_state(items.len());
        state.selected_only = true;
        state.filter.query = "a".into();
        state.refilter(&items);
        let frame = plain_frame(&build_render_buffer(&items, &state, 0));
        assert!(frame.contains("No marked skills match \"a\""), "{frame}");
    }

    #[test]
    fn renderer_uses_hierarchy_styles() {
        let mut items = vec![manage_item("alpha", true), manage_item("beta", true)];
        let mut state = manage_state(items.len());
        items[0].selected = true;
        let buf = render_at_list(&items, &state);
        assert!(buf.contains("\x1B[1m"), "title is bold");
        assert!(buf.contains("\x1B[2m"), "secondary text is dim");
        // Ink colors are named crossterm colors (the project palette is the
        // basic ANSI set), so compare against the exact sequence crossterm
        // emits for the accent instead of hardcoding an encoding.
        let mut accent = String::new();
        SetForegroundColor(Color::Cyan)
            .write_ansi(&mut accent)
            .expect("String write");
        assert!(buf.contains(&accent), "accent color comes from crossterm");
        assert!(buf.contains("\x1B[7m"), "the focused row is reversed");
        assert!(buf.contains("  ·  "), "sections use a dot separator");
        assert!(buf.contains('─'), "a rule separates header and rows");
        state.mode = ListMode::Browse;
        let browse = render_at_list(&items, &state);
        assert!(!browse.contains("[x]"), "reports stay read-only");
    }

    fn render_at_list(items: &[ListItem], state: &TuiState) -> String {
        build_render_buffer(items, state, 0)
    }

    #[test]
    fn exit_outcome_maps_remove_back_and_cancel() {
        let items = [manage_item("a", true)];
        let mut state = manage_state(items.len());
        state.remove = true;
        assert_eq!(exit_outcome(Ok(()), &state), ListOutcome::Remove);
        state.remove = false;
        state.back = true;
        assert_eq!(exit_outcome(Ok(()), &state), ListOutcome::Back);
        assert_eq!(
            exit_outcome(Err(anyhow::anyhow!("cancelled")), &state),
            ListOutcome::Cancelled
        );
        state.back = false;
        assert_eq!(exit_outcome(Ok(()), &state), ListOutcome::Accepted);
    }

    #[test]
    fn manage_notice_clears_on_next_key() {
        let mut items = vec![manage_item("a", true)];
        let mut state = manage_state(items.len());
        state.notice = Some("Removed 1 skill(s)".into());
        handle_key(key(KeyCode::Down), &mut items, &mut state);
        assert!(state.notice.is_none());
    }

    #[test]
    fn resume_focus_moves_cursor_to_named_row() {
        let items = vec![
            manage_item("a", true),
            manage_item("b", true),
            manage_item("c", true),
        ];
        let mut state = manage_state(items.len());
        state.apply_resume(&items, Some("c"));
        assert_eq!(state.cursor, 2);
        state.apply_resume(&items, Some("missing"));
        assert_eq!(state.cursor, 2);
        state.apply_resume(&items, None);
        assert_eq!(state.cursor, 2);
    }

    #[test]
    fn manage_hints_fit_their_render_width() {
        assert!(
            display_width(HINTS_MANAGE) <= WIDE_COLS,
            "wide hint is only used from WIDE_COLS upwards"
        );
        assert!(display_width(HINTS_FOCUSED_MANAGE) <= MENU_FALLBACK_COLS as usize);
    }

    #[test]
    fn manage_filter_enter_unfocuses_without_closing_or_marking() {
        let mut items = vec![manage_item("a", true), manage_item("b", true)];
        let mut state = manage_state(items.len());
        for c in "/b".chars() {
            handle_key(key(KeyCode::Char(c)), &mut items, &mut state);
        }
        assert!(state.filter.focused);
        assert!(handle_key(key(KeyCode::Enter), &mut items, &mut state).is_none());
        assert!(!state.filter.focused);
        assert!(items.iter().all(|i| !i.selected));
        assert!(!state.remove);
    }

    #[test]
    fn manage_filter_space_marks_match_and_keeps_focus() {
        let mut items = vec![manage_item("a", true), manage_item("b", true)];
        let mut state = manage_state(items.len());
        for c in "/b".chars() {
            handle_key(key(KeyCode::Char(c)), &mut items, &mut state);
        }
        handle_key(key(KeyCode::Char(' ')), &mut items, &mut state);
        assert!(items[1].selected);
        assert!(!items[0].selected);
        assert!(state.filter.focused);
        assert_eq!(state.filter.query, "b");
    }

    #[test]
    fn manage_filter_tab_opens_marked_view() {
        let mut items = vec![manage_item("a", true), manage_item("b", true)];
        items[1].selected = true;
        let mut state = manage_state(items.len());
        for c in "/b".chars() {
            handle_key(key(KeyCode::Char(c)), &mut items, &mut state);
        }
        handle_key(key(KeyCode::Tab), &mut items, &mut state);
        assert!(state.selected_only);
        assert!(!state.filter.focused);
        assert_eq!(state.filtered, vec![1]);
    }

    #[test]
    fn review_bmp_emoji_frames_fit_independent_cell_budget() {
        let items = vec![ListItem {
            name: "skill".into(),
            description: "✅".repeat(45),
            ..ListItem::default()
        }];
        let mut state = TuiState::new(1, 2);
        state.resize(40, 12);
        for details in [false, true] {
            state.details = details;
            let frame = plain_frame(&build_render_buffer(&items, &state, 0));
            for line in frame.lines() {
                // Independent fixture oracle: ASCII is one cell; this emoji is two.
                let cells: usize = line.chars().map(|c| if c == '✅' { 2 } else { 1 }).sum();
                assert!(cells < 40, "{cells} cells: {line}");
            }
        }
    }

    // === dependency readiness ===

    fn dependency_item(name: &str, readiness: Readiness) -> ListItem {
        ListItem {
            name: name.into(),
            source: "owner/repo".into(),
            status: "tracked".into(),
            readiness: Some(readiness),
            removable: true,
            ..ListItem::default()
        }
    }

    #[test]
    fn wide_row_shows_dependency_readiness() {
        let items = vec![dependency_item("giftsofprometheus", Readiness::Missing)];
        let state = TuiState::new(1, 14);
        let frame = plain_frame(&build_render_buffer(&items, &state, 0));
        let row = frame.lines().nth(5).unwrap();
        assert!(row.contains("missing"), "{row}");
        assert!(row.contains("tracked"), "{row}");
    }

    #[test]
    fn details_show_dependency_readiness() {
        let items = vec![dependency_item("skill", Readiness::Incompatible)];
        let mut state = manage_state(items.len());
        state.details = true;
        let frame = plain_frame(&build_render_buffer(&items, &state, 0));
        assert!(frame.contains("Readiness"), "{frame}");
        assert!(frame.contains("incompatible"), "{frame}");
    }

    #[test]
    fn filter_matches_dependency_readiness() {
        let items = vec![
            dependency_item("one", Readiness::Ready),
            dependency_item("two", Readiness::Missing),
        ];
        let mut state = TuiState::new(items.len(), 10);
        state.filter.query = "missing".into();
        state.refilter(&items);
        assert_eq!(state.filtered, vec![1]);
    }

    #[test]
    fn install_key_requests_install_for_focused_unmet_skill() {
        let mut items = vec![
            dependency_item("other", Readiness::Missing),
            dependency_item("giftsofprometheus", Readiness::Missing),
        ];
        let mut state = manage_state(items.len());
        state.cursor = 1;
        let result = handle_key(key(KeyCode::Char('i')), &mut items, &mut state);
        assert!(matches!(result, Some(Ok(()))));
        assert_eq!(
            exit_outcome(Ok(()), &state),
            ListOutcome::InstallDependencies
        );
        let session = state.resume(&items);
        assert_eq!(session.focus.as_deref(), Some("giftsofprometheus"));
    }

    #[test]
    fn install_key_is_manage_only() {
        let mut items = vec![dependency_item("ready-skill", Readiness::Missing)];
        let mut state = TuiState::new(items.len(), 10);
        state.mode = ListMode::Browse;
        assert!(handle_key(key(KeyCode::Char('i')), &mut items, &mut state).is_none());
        assert_eq!(exit_outcome(Ok(()), &state), ListOutcome::Accepted);
    }

    #[test]
    fn install_key_notices_when_focused_skill_is_ready() {
        let mut items = vec![dependency_item("ready-skill", Readiness::Ready)];
        let mut state = manage_state(items.len());
        let result = handle_key(key(KeyCode::Char('i')), &mut items, &mut state);
        assert!(result.is_none());
        assert_eq!(exit_outcome(Ok(()), &state), ListOutcome::Accepted);
        assert!(
            state
                .notice
                .as_deref()
                .unwrap_or("")
                .contains("no missing dependencies"),
            "{:?}",
            state.notice
        );
    }

    #[test]
    fn install_key_does_not_offer_unknown_or_conflict_repairs() {
        for (readiness, expected) in [
            (Readiness::Unknown, "cannot be verified"),
            (Readiness::Conflict, "conflict"),
        ] {
            let mut items = vec![dependency_item("skill", readiness)];
            let mut state = manage_state(items.len());
            assert!(handle_key(key(KeyCode::Char('i')), &mut items, &mut state).is_none());
            assert_eq!(exit_outcome(Ok(()), &state), ListOutcome::Accepted);
            assert!(
                state.notice.as_deref().unwrap_or("").contains(expected),
                "{:?}",
                state.notice
            );
        }
    }

    #[test]
    fn install_key_explains_unavailable_checks_without_readiness() {
        let mut items = vec![ListItem {
            name: "skill".into(),
            removable: true,
            ..ListItem::default()
        }];
        let mut state = manage_state(items.len());
        assert!(handle_key(key(KeyCode::Char('i')), &mut items, &mut state).is_none());
        assert!(
            state
                .notice
                .as_deref()
                .unwrap_or("")
                .contains("checks unavailable")
        );
    }
}
