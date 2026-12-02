use crate::packages::DiscoveredPackage;
use crossterm::cursor::{Hide, MoveToColumn, MoveUp, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::style::{Color, ResetColor, SetForegroundColor};
use crossterm::terminal::{Clear, ClearType, disable_raw_mode, enable_raw_mode, size};
use std::io::{self, IsTerminal, Stderr, Write};
use std::time::Duration;

pub const MULTI_PACKAGE_HEADER: &str = "We found multiple Egotop packages in this repository.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectorItem {
    pub name: String,
    pub version: String,
    pub authors: String,
    pub description: String,
    pub rel_path: String,
    pub selected: bool,
}

impl From<&DiscoveredPackage> for SelectorItem {
    fn from(pkg: &DiscoveredPackage) -> Self {
        Self {
            name: pkg.manifest.package.name.clone(),
            version: pkg.manifest.package.version.clone(),
            authors: pkg.manifest.package.authors_display(),
            description: pkg.manifest.package.description.clone(),
            rel_path: pkg.rel_path.clone(),
            selected: false,
        }
    }
}

/// Pure, terminal-independent state machine for the interactive multi-package selector.
#[derive(Debug, Clone)]
pub struct PackageSelectorState {
    pub items: Vec<SelectorItem>,
    pub cursor: usize,
    pub scroll_offset: usize,
    pub status_message: Option<String>,
}

impl PackageSelectorState {
    pub fn from_packages(packages: &[DiscoveredPackage]) -> Self {
        Self {
            items: packages.iter().map(SelectorItem::from).collect(),
            cursor: 0,
            scroll_offset: 0,
            status_message: None,
        }
    }

    pub fn move_up(&mut self) {
        self.status_message = None;
        if self.items.is_empty() {
            return;
        }
        if self.cursor == 0 {
            self.cursor = self.items.len() - 1;
        } else {
            self.cursor -= 1;
        }
    }

    pub fn move_down(&mut self) {
        self.status_message = None;
        if self.items.is_empty() {
            return;
        }
        self.cursor = (self.cursor + 1) % self.items.len();
    }

    pub fn toggle_current(&mut self) {
        self.toggle_index(self.cursor);
    }

    pub fn toggle_index(&mut self, index: usize) {
        self.status_message = None;
        if let Some(item) = self.items.get_mut(index) {
            item.selected = !item.selected;
        }
    }

    pub fn select_all(&mut self) {
        self.status_message = None;
        for item in &mut self.items {
            item.selected = true;
        }
    }

    pub fn deselect_all(&mut self) {
        self.status_message = None;
        for item in &mut self.items {
            item.selected = false;
        }
    }

    pub fn selected_count(&self) -> usize {
        self.items.iter().filter(|i| i.selected).count()
    }

    pub fn selected_indices(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| item.selected.then_some(idx))
            .collect()
    }

    pub fn ensure_cursor_visible(&mut self, visible_rows: usize) {
        let cap = visible_rows.max(1);
        if self.cursor < self.scroll_offset {
            self.scroll_offset = self.cursor;
        } else if self.cursor >= self.scroll_offset + cap {
            self.scroll_offset = self.cursor + 1 - cap;
        }
    }

    pub fn format_summary_line(&self, index: usize, width: usize) -> String {
        let item = &self.items[index];
        let checkbox = if item.selected { "[x]" } else { "[ ]" };
        let pointer = if index == self.cursor { ">" } else { " " };
        let path_part = if item.rel_path == "." {
            String::new()
        } else {
            format!(" ({})", item.rel_path)
        };
        let raw = format!(
            "{pointer} {checkbox} {:>2}. {} {} by {}{}",
            index + 1,
            item.name,
            item.version,
            item.authors,
            path_part
        );
        truncate_display(&raw, width.max(24))
    }

    pub fn format_description_line(&self, index: usize, width: usize) -> String {
        let item = &self.items[index];
        let raw = format!("         {}", item.description);
        truncate_display(&raw, width.max(24))
    }
}

fn truncate_display(s: &str, max_chars: usize) -> String {
    let char_count = s.chars().count();
    if char_count <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return ".".repeat(max_chars);
    }
    let mut out: String = s.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

struct RawModeGuard;

impl RawModeGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stderr = io::stderr();
        let _ = execute!(stderr, Hide);
        Ok(Self)
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let mut stderr = io::stderr();
        let _ = execute!(stderr, Show, ResetColor);
        let _ = disable_raw_mode();
    }
}

/// Prompts the user interactively on a TTY to select 1..=N packages from `packages`.
/// Returns `Ok(selected_indices)` in original order, `Err(...)` if cancelled or non-interactive.
pub fn prompt_select_packages(
    packages: &[DiscoveredPackage],
    color: bool,
    non_interactive: bool,
) -> Result<Vec<usize>, String> {
    if packages.is_empty() {
        return Ok(Vec::new());
    }
    if packages.len() == 1 {
        return Ok(vec![0]);
    }

    let names: Vec<String> = packages
        .iter()
        .map(|p| format!("{} ({})", p.manifest.package.name, p.rel_path))
        .collect();

    if non_interactive || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err(format!(
            "{MULTI_PACKAGE_HEADER} Non-interactive mode cannot choose automatically between: {}. Target a specific package subpath (e.g. /tree/main/<subpath>).",
            names.join(", ")
        ));
    }

    let mut state = PackageSelectorState::from_packages(packages);
    let _guard = RawModeGuard::enter()
        .map_err(|e| format!("Failed entering interactive selector terminal mode: {e}"))?;
    let mut stderr = io::stderr();
    let mut last_lines = 0usize;

    loop {
        let (cols, rows) = size().unwrap_or((100, 30));
        let width = cols as usize;
        let max_items_visible = ((rows as usize).saturating_sub(8) / 2).clamp(3, 12);
        state.ensure_cursor_visible(max_items_visible);

        last_lines = render_selector_frame(
            &mut stderr,
            &state,
            width,
            max_items_visible,
            last_lines,
            color,
        )
        .map_err(|e| format!("Failed rendering package selector: {e}"))?;

        if !event::poll(Duration::from_millis(250)).unwrap_or(false) {
            continue;
        }
        let Ok(Event::Key(key)) = event::read() else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }

        match key.code {
            KeyCode::Up | KeyCode::Char('k') => state.move_up(),
            KeyCode::Down | KeyCode::Char('j') => state.move_down(),
            KeyCode::Char(' ') => state.toggle_current(),
            KeyCode::Char('a') | KeyCode::Char('A') => state.select_all(),
            KeyCode::Char('n') | KeyCode::Char('N') => state.deselect_all(),
            KeyCode::Char(d @ '1'..='9') => {
                let idx = (d as u8 - b'1') as usize;
                if idx < state.items.len() {
                    state.cursor = idx;
                    state.toggle_index(idx);
                }
            }
            KeyCode::Enter => {
                let selected = state.selected_indices();
                if selected.is_empty() {
                    state.status_message = Some(
                        "No packages selected. Press Space to select, 'a' for all, or Esc/q to cancel."
                            .to_string(),
                    );
                } else {
                    clear_selector_frame(&mut stderr, last_lines)?;
                    return Ok(selected);
                }
            }
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
                clear_selector_frame(&mut stderr, last_lines)?;
                return Err("Installation cancelled by user.".to_string());
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                clear_selector_frame(&mut stderr, last_lines)?;
                return Err("Installation cancelled by user.".to_string());
            }
            _ => {}
        }
    }
}

fn clear_selector_frame(stderr: &mut Stderr, lines_drawn: usize) -> Result<(), String> {
    if lines_drawn > 0 {
        execute!(
            stderr,
            MoveUp(lines_drawn as u16),
            MoveToColumn(0),
            Clear(ClearType::FromCursorDown)
        )
        .map_err(|e| format!("Terminal cleanup error: {e}"))?;
        let _ = stderr.flush();
    }
    Ok(())
}

fn render_selector_frame(
    stderr: &mut Stderr,
    state: &PackageSelectorState,
    width: usize,
    max_items_visible: usize,
    previous_lines: usize,
    color: bool,
) -> io::Result<usize> {
    if previous_lines > 0 {
        execute!(
            stderr,
            MoveUp(previous_lines as u16),
            MoveToColumn(0),
            Clear(ClearType::FromCursorDown)
        )?;
    }

    let mut lines_written = 0usize;

    let mut write_line = |s: &str, fg: Option<Color>| -> io::Result<()> {
        if color && let Some(c) = fg {
            execute!(stderr, SetForegroundColor(c))?;
        }
        write!(stderr, "{s}\r\n")?;
        if color && fg.is_some() {
            execute!(stderr, ResetColor)?;
        }
        lines_written += 1;
        Ok(())
    };

    write_line(MULTI_PACKAGE_HEADER, Some(Color::Cyan))?;
    write_line(
        &format!(
            "Packages ({}) — {} selected",
            state.items.len(),
            state.selected_count()
        ),
        Some(Color::DarkGrey),
    )?;
    write_line("", None)?;

    let end = (state.scroll_offset + max_items_visible).min(state.items.len());
    for idx in state.scroll_offset..end {
        let is_cursor = idx == state.cursor;
        let is_selected = state.items[idx].selected;
        let summary_fg = if is_cursor {
            Some(Color::Yellow)
        } else if is_selected {
            Some(Color::Green)
        } else {
            None
        };
        write_line(&state.format_summary_line(idx, width), summary_fg)?;
        write_line(
            &state.format_description_line(idx, width),
            Some(Color::DarkGrey),
        )?;
    }

    if state.items.len() > max_items_visible {
        write_line(
            &format!(
                "  Showing {}-{} of {}",
                state.scroll_offset + 1,
                end,
                state.items.len()
            ),
            Some(Color::DarkGrey),
        )?;
    }

    write_line("", None)?;
    if let Some(msg) = &state.status_message {
        write_line(msg, Some(Color::Red))?;
    }
    write_line(
        "Controls: Up/Down or j/k move  |  Space toggle  |  a select all  |  n deselect all  |  Enter install  |  Esc/q cancel",
        Some(Color::DarkGrey),
    )?;

    stderr.flush()?;
    Ok(lines_written)
}
