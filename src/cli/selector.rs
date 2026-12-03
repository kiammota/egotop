use crate::packages::DiscoveredPackage;
use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
    MouseButton, MouseEventKind,
};
use crossterm::execute;
use crossterm::style::{Color, ResetColor, SetForegroundColor};
use crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode,
    enable_raw_mode, size,
};
use std::io::{self, IsTerminal, Stderr, Write};
use std::time::Duration;

pub const MULTI_PACKAGE_HEADER: &str = "We found multiple Egotop packages in this repository.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPackageStatus {
    pub installed_version: String,
    pub installed_hash: String,
    pub is_modified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectorItem {
    pub name: String,
    pub version: String,
    pub authors: String,
    pub description: String,
    pub rel_path: String,
    pub selected: bool,
    pub installed: Option<InstalledPackageStatus>,
    pub reinstall_confirmed: bool,
}

impl SelectorItem {
    pub fn from_discovered(
        pkg: &DiscoveredPackage,
        installed: Option<InstalledPackageStatus>,
    ) -> Self {
        Self {
            name: pkg.manifest.package.name.clone(),
            version: pkg.manifest.package.version.clone(),
            authors: pkg.manifest.package.authors_display(),
            description: pkg.manifest.package.description.clone(),
            rel_path: pkg.rel_path.clone(),
            selected: false,
            installed,
            reinstall_confirmed: false,
        }
    }

    pub fn is_installed(&self) -> bool {
        self.installed.is_some()
    }
}

impl From<&DiscoveredPackage> for SelectorItem {
    fn from(pkg: &DiscoveredPackage) -> Self {
        Self::from_discovered(pkg, None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmChoice {
    ReinstallOrRepair,
    Abort,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmPrompt {
    /// Triggered when clicking/toggling an `(already installed)` item.
    ReinstallItem {
        index: usize,
        choice: ConfirmChoice,
        immediate_if_single: bool,
    },
    /// Triggered via Repair action or confirming Enter with unconfirmed installed items.
    RepairOrAbort {
        indices: Vec<usize>,
        choice: ConfirmChoice,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionOutcome {
    /// Pairs of `(discovered_index, force_reinstall)`.
    pub selections: Vec<(usize, bool)>,
}

/// Pure, terminal-independent state machine for the interactive multi-package selector.
#[derive(Debug, Clone)]
pub struct PackageSelectorState {
    pub items: Vec<SelectorItem>,
    pub cursor: usize,
    pub scroll_offset: usize,
    pub status_message: Option<String>,
    pub confirm: Option<ConfirmPrompt>,
}

impl PackageSelectorState {
    pub fn from_packages(packages: &[DiscoveredPackage]) -> Self {
        let empty = vec![None; packages.len()];
        Self::from_packages_with_installed(packages, &empty)
    }

    pub fn from_packages_with_installed(
        packages: &[DiscoveredPackage],
        installed: &[Option<InstalledPackageStatus>],
    ) -> Self {
        let items = packages
            .iter()
            .enumerate()
            .map(|(i, p)| SelectorItem::from_discovered(p, installed.get(i).cloned().flatten()))
            .collect();
        Self {
            items,
            cursor: 0,
            scroll_offset: 0,
            status_message: None,
            confirm: None,
        }
    }

    pub fn has_installed(&self) -> bool {
        self.items.iter().any(SelectorItem::is_installed)
    }

    pub fn installed_count(&self) -> usize {
        self.items.iter().filter(|i| i.is_installed()).count()
    }

    pub fn installed_indices(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| item.is_installed().then_some(idx))
            .collect()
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

    /// Toggles selection directly (for non-installed items or unchecking confirmed items).
    /// Returns `true` if toggling an unchecked already-installed item opened a confirmation prompt.
    pub fn activate_index(&mut self, index: usize, from_click_or_space: bool) -> bool {
        self.status_message = None;
        let Some(item) = self.items.get_mut(index) else {
            return false;
        };
        if item.selected {
            item.selected = false;
            item.reinstall_confirmed = false;
            return false;
        }
        if item.is_installed() {
            let other_selected = self
                .items
                .iter()
                .enumerate()
                .any(|(i, it)| i != index && it.selected);
            self.confirm = Some(ConfirmPrompt::ReinstallItem {
                index,
                choice: ConfirmChoice::ReinstallOrRepair,
                immediate_if_single: !other_selected || !from_click_or_space,
            });
            return true;
        }
        item.selected = true;
        false
    }

    pub fn toggle_current(&mut self) {
        self.toggle_index(self.cursor);
    }

    pub fn toggle_index(&mut self, index: usize) {
        let _ = self.activate_index(index, true);
    }

    pub fn open_repair_prompt(&mut self) -> bool {
        self.status_message = None;
        let target_indices = if self
            .items
            .get(self.cursor)
            .is_some_and(SelectorItem::is_installed)
        {
            let all = self.installed_indices();
            if all.len() <= 1 {
                all
            } else {
                // Default to repairing all checked installed ones if any, else the focused item.
                let checked: Vec<usize> = all
                    .iter()
                    .copied()
                    .filter(|&i| self.items[i].selected)
                    .collect();
                if checked.is_empty() {
                    vec![self.cursor]
                } else {
                    checked
                }
            }
        } else {
            self.installed_indices()
        };

        if target_indices.is_empty() {
            self.status_message = Some("No already-installed packages to repair.".to_string());
            return false;
        }

        self.confirm = Some(ConfirmPrompt::RepairOrAbort {
            indices: target_indices,
            choice: ConfirmChoice::ReinstallOrRepair,
        });
        true
    }

    pub fn confirm_toggle_choice(&mut self) {
        if let Some(prompt) = &mut self.confirm {
            let next = match prompt {
                ConfirmPrompt::ReinstallItem { choice, .. }
                | ConfirmPrompt::RepairOrAbort { choice, .. } => match *choice {
                    ConfirmChoice::ReinstallOrRepair => ConfirmChoice::Abort,
                    ConfirmChoice::Abort => ConfirmChoice::ReinstallOrRepair,
                },
            };
            match prompt {
                ConfirmPrompt::ReinstallItem { choice, .. }
                | ConfirmPrompt::RepairOrAbort { choice, .. } => *choice = next,
            }
        }
    }

    pub fn confirm_set_choice(&mut self, new_choice: ConfirmChoice) {
        if let Some(prompt) = &mut self.confirm {
            match prompt {
                ConfirmPrompt::ReinstallItem { choice, .. }
                | ConfirmPrompt::RepairOrAbort { choice, .. } => *choice = new_choice,
            }
        }
    }

    /// Resolves the active modal prompt. Returns `Some(SelectionOutcome)` if execution
    /// should proceed right away (e.g., immediate single reinstall or batch repair/confirm).
    pub fn apply_confirm_choice(&mut self) -> Option<SelectionOutcome> {
        let prompt = self.confirm.take()?;
        match prompt {
            ConfirmPrompt::ReinstallItem {
                index,
                choice,
                immediate_if_single,
            } => match choice {
                ConfirmChoice::ReinstallOrRepair => {
                    if let Some(item) = self.items.get_mut(index) {
                        item.selected = true;
                        item.reinstall_confirmed = true;
                    }
                    if immediate_if_single {
                        return Some(self.build_outcome());
                    }
                    let name = self
                        .items
                        .get(index)
                        .map(|i| i.name.as_str())
                        .unwrap_or("package");
                    self.status_message = Some(format!(
                        "Marked '{name}' for reinstall. Press Enter to proceed."
                    ));
                    None
                }
                ConfirmChoice::Abort => {
                    if let Some(item) = self.items.get_mut(index) {
                        item.selected = false;
                        item.reinstall_confirmed = false;
                    }
                    self.status_message =
                        Some("Reinstall cancelled; existing installation kept.".to_string());
                    None
                }
            },
            ConfirmPrompt::RepairOrAbort { indices, choice } => match choice {
                ConfirmChoice::ReinstallOrRepair => {
                    for &idx in &indices {
                        if let Some(item) = self.items.get_mut(idx) {
                            item.selected = true;
                            item.reinstall_confirmed = true;
                        }
                    }
                    Some(self.build_outcome())
                }
                ConfirmChoice::Abort => {
                    self.status_message =
                        Some("Repair / reinstall aborted; existing packages untouched.".to_string());
                    None
                }
            },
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
            item.reinstall_confirmed = false;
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

    pub fn unconfirmed_installed_selected(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                (item.selected && item.is_installed() && !item.reinstall_confirmed).then_some(idx)
            })
            .collect()
    }

    pub fn build_outcome(&self) -> SelectionOutcome {
        let selections = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                item.selected
                    .then_some((idx, item.is_installed() && item.reinstall_confirmed))
            })
            .collect();
        SelectionOutcome { selections }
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
        let status_tag = match &item.installed {
            Some(_) if item.selected && item.reinstall_confirmed => {
                " (already installed -> reinstall)"
            }
            Some(st) if st.is_modified => " (already installed, modified)",
            Some(_) => " (already installed)",
            None => "",
        };
        let safe_w = width.max(24);
        let raw = format!(
            "{pointer} {checkbox} {:>2}. {} {} by {}{}{}",
            index + 1,
            item.name,
            item.version,
            item.authors,
            path_part,
            status_tag
        );
        if raw.chars().count() <= safe_w || status_tag.is_empty() {
            return truncate_display(&raw, safe_w);
        }
        // Keep the `(already installed...)` badge visible when narrow by trimming author/path prefix.
        let prefix = format!(
            "{pointer} {checkbox} {:>2}. {} {}{}",
            index + 1,
            item.name,
            item.version,
            path_part
        );
        let tag_len = status_tag.chars().count();
        if safe_w > tag_len + 8 {
            let trimmed_prefix = truncate_display(&prefix, safe_w - tag_len);
            format!("{trimmed_prefix}{status_tag}")
        } else {
            truncate_display(&raw, safe_w)
        }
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
        let _ = execute!(stderr, EnterAlternateScreen, Hide, EnableMouseCapture);
        Ok(Self)
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let mut stderr = io::stderr();
        let _ = execute!(
            stderr,
            DisableMouseCapture,
            LeaveAlternateScreen,
            Show,
            ResetColor
        );
        let _ = disable_raw_mode();
    }
}

#[derive(Debug, Clone, Default)]
struct RenderHitboxes {
    /// `(screen_y, item_index)` for both summary and description lines of an item.
    item_rows: Vec<(u16, usize)>,
    /// Modal button row hitboxes: `(y, x_start, x_end, ConfirmChoice)`.
    confirm_buttons: Vec<(u16, u16, u16, ConfirmChoice)>,
    /// Optional toolbar repair button hitbox `(y, x_start, x_end)`.
    repair_btn: Option<(u16, u16, u16)>,
    /// Optional toolbar abort button hitbox `(y, x_start, x_end)`.
    abort_btn: Option<(u16, u16, u16)>,
}

/// Prompts the user interactively on a TTY to select 1..=N packages from `packages`.
/// Returns `Ok(selected_indices)` in original order, `Err(...)` if cancelled or non-interactive.
pub fn prompt_select_packages(
    packages: &[DiscoveredPackage],
    color: bool,
    non_interactive: bool,
) -> Result<Vec<usize>, String> {
    let empty = vec![None; packages.len()];
    let outcome =
        prompt_select_packages_with_installed(packages, &empty, color, non_interactive)?;
    Ok(outcome.selections.into_iter().map(|(i, _)| i).collect())
}

pub fn prompt_select_packages_with_installed(
    packages: &[DiscoveredPackage],
    installed: &[Option<InstalledPackageStatus>],
    color: bool,
    non_interactive: bool,
) -> Result<SelectionOutcome, String> {
    if packages.is_empty() {
        return Ok(SelectionOutcome {
            selections: Vec::new(),
        });
    }
    if packages.len() == 1 {
        let already = installed.first().and_then(|s| s.as_ref()).is_some();
        return Ok(SelectionOutcome {
            selections: vec![(0, already)],
        });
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

    let mut state = PackageSelectorState::from_packages_with_installed(packages, installed);
    let _guard = RawModeGuard::enter()
        .map_err(|e| format!("Failed entering interactive selector terminal mode: {e}"))?;
    let mut stderr = io::stderr();
    let mut needs_render = true;
    let mut last_rendered_size: Option<(u16, u16)> = None;
    let mut hitboxes = RenderHitboxes::default();

    loop {
        let (cols, rows) = size().unwrap_or((100, 30));
        let width = (cols as usize).saturating_sub(1).max(20);
        let footer_reserve = if state.confirm.is_some() { 11 } else { 7 };
        let max_items_visible = ((rows as usize).saturating_sub(footer_reserve) / 2).clamp(2, 12);
        state.ensure_cursor_visible(max_items_visible);

        if needs_render || last_rendered_size != Some((cols, rows)) {
            hitboxes = render_selector_frame(
                &mut stderr,
                &state,
                width,
                rows as usize,
                max_items_visible,
                color,
            )
            .map_err(|e| format!("Failed rendering package selector: {e}"))?;
            last_rendered_size = Some((cols, rows));
            needs_render = false;
        }

        if !event::poll(Duration::from_millis(250)).unwrap_or(false) {
            continue;
        }
        let Ok(ev) = event::read() else {
            continue;
        };

        match ev {
            Event::Resize(new_cols, new_rows) => {
                if last_rendered_size != Some((new_cols, new_rows)) {
                    needs_render = true;
                }
            }
            Event::Mouse(mouse) => {
                if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                    needs_render = true;
                    if state.confirm.is_some() {
                        for &(by, x0, x1, choice) in &hitboxes.confirm_buttons {
                            if mouse.row == by && mouse.column >= x0 && mouse.column <= x1 {
                                state.confirm_set_choice(choice);
                                if let Some(outcome) = state.apply_confirm_choice() {
                                    return Ok(outcome);
                                }
                                break;
                            }
                        }
                        continue;
                    }

                    if let Some((ry, rx0, rx1)) = hitboxes.repair_btn
                        && mouse.row == ry
                        && mouse.column >= rx0
                        && mouse.column <= rx1
                    {
                        state.open_repair_prompt();
                        continue;
                    }
                    if let Some((ay, ax0, ax1)) = hitboxes.abort_btn
                        && mouse.row == ay
                        && mouse.column >= ax0
                        && mouse.column <= ax1
                    {
                        return Err("Installation cancelled by user.".to_string());
                    }

                    for &(iy, idx) in &hitboxes.item_rows {
                        if mouse.row == iy {
                            state.cursor = idx;
                            state.activate_index(idx, true);
                            break;
                        }
                    }
                }
            }
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                needs_render = true;

                if key.code == KeyCode::Char('c')
                    && key.modifiers.contains(KeyModifiers::CONTROL)
                {
                    return Err("Installation cancelled by user.".to_string());
                }

                if state.confirm.is_some() {
                    match key.code {
                        KeyCode::Left
                        | KeyCode::Right
                        | KeyCode::Up
                        | KeyCode::Down
                        | KeyCode::Tab => {
                            state.confirm_toggle_choice();
                        }
                        KeyCode::Char('y')
                        | KeyCode::Char('Y')
                        | KeyCode::Char('r')
                        | KeyCode::Char('R')
                        | KeyCode::Char('1') => {
                            state.confirm_set_choice(ConfirmChoice::ReinstallOrRepair);
                            if let Some(outcome) = state.apply_confirm_choice() {
                                return Ok(outcome);
                            }
                        }
                        KeyCode::Char('n')
                        | KeyCode::Char('N')
                        | KeyCode::Char('a')
                        | KeyCode::Char('A')
                        | KeyCode::Char('2')
                        | KeyCode::Esc => {
                            state.confirm_set_choice(ConfirmChoice::Abort);
                            let _ = state.apply_confirm_choice();
                        }
                        KeyCode::Char('q') | KeyCode::Char('Q') => {
                            return Err("Installation cancelled by user.".to_string());
                        }
                        KeyCode::Enter => {
                            if let Some(outcome) = state.apply_confirm_choice() {
                                return Ok(outcome);
                            }
                        }
                        _ => {}
                    }
                    continue;
                }

                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => state.move_up(),
                    KeyCode::Down | KeyCode::Char('j') => state.move_down(),
                    KeyCode::Char(' ') => state.toggle_current(),
                    KeyCode::Char('a') | KeyCode::Char('A') => state.select_all(),
                    KeyCode::Char('n') | KeyCode::Char('N') => state.deselect_all(),
                    KeyCode::Char('r') | KeyCode::Char('R') => {
                        state.open_repair_prompt();
                    }
                    KeyCode::Char(d @ '1'..='9') => {
                        let idx = (d as u8 - b'1') as usize;
                        if idx < state.items.len() {
                            state.cursor = idx;
                            state.activate_index(idx, true);
                        }
                    }
                    KeyCode::Enter => {
                        let selected = state.selected_indices();
                        if selected.is_empty() {
                            if state
                                .items
                                .get(state.cursor)
                                .is_some_and(SelectorItem::is_installed)
                            {
                                state.activate_index(state.cursor, false);
                            } else {
                                state.status_message = Some(
                                    "No packages selected. Press Space to select, 'a' for all, or Esc/q to cancel."
                                        .to_string(),
                                );
                            }
                        } else {
                            let need_confirm = state.unconfirmed_installed_selected();
                            if !need_confirm.is_empty() {
                                state.confirm = Some(ConfirmPrompt::RepairOrAbort {
                                    indices: need_confirm,
                                    choice: ConfirmChoice::ReinstallOrRepair,
                                });
                            } else {
                                return Ok(state.build_outcome());
                            }
                        }
                    }
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
                        return Err("Installation cancelled by user.".to_string());
                    }
                    _ => {
                        needs_render = false;
                    }
                }
            }
            _ => {}
        }
    }
}

fn render_selector_frame(
    stderr: &mut Stderr,
    state: &PackageSelectorState,
    width: usize,
    max_rows: usize,
    max_items_visible: usize,
    color: bool,
) -> io::Result<RenderHitboxes> {
    execute!(stderr, MoveTo(0, 0), Clear(ClearType::All))?;

    let mut hitboxes = RenderHitboxes::default();
    let mut row_y = 0usize;

    let mut write_line = |s: &str, fg: Option<Color>| -> io::Result<Option<u16>> {
        if row_y >= max_rows.max(1) {
            return Ok(None);
        }
        let clipped = truncate_display(s, width);
        if color && let Some(c) = fg {
            execute!(stderr, SetForegroundColor(c))?;
        }
        write!(stderr, "{clipped}")?;
        if color && fg.is_some() {
            execute!(stderr, ResetColor)?;
        }
        if row_y + 1 < max_rows.max(1) {
            write!(stderr, "\r\n")?;
        }
        let y = row_y as u16;
        row_y += 1;
        Ok(Some(y))
    };

    write_line(MULTI_PACKAGE_HEADER, Some(Color::Cyan))?;
    let installed_n = state.installed_count();
    let subtitle = if installed_n > 0 {
        format!(
            "Packages ({}) — {} selected · {} already installed",
            state.items.len(),
            state.selected_count(),
            installed_n
        )
    } else {
        format!(
            "Packages ({}) — {} selected",
            state.items.len(),
            state.selected_count()
        )
    };
    write_line(&subtitle, Some(Color::DarkGrey))?;
    write_line("", None)?;

    let end = (state.scroll_offset + max_items_visible).min(state.items.len());
    for idx in state.scroll_offset..end {
        let item = &state.items[idx];
        let is_cursor = idx == state.cursor;
        let is_selected = item.selected;
        let summary_fg = if is_cursor {
            Some(Color::Yellow)
        } else if is_selected {
            Some(Color::Green)
        } else if item.is_installed() {
            Some(Color::Cyan)
        } else {
            None
        };
        if let Some(y) = write_line(&state.format_summary_line(idx, width), summary_fg)? {
            hitboxes.item_rows.push((y, idx));
        }
        if let Some(y) = write_line(
            &state.format_description_line(idx, width),
            Some(Color::DarkGrey),
        )? {
            hitboxes.item_rows.push((y, idx));
        }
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

    if let Some(prompt) = &state.confirm {
        match prompt {
            ConfirmPrompt::ReinstallItem { index, choice, .. } => {
                let item = &state.items[*index];
                let mod_note = if item
                    .installed
                    .as_ref()
                    .is_some_and(|st| st.is_modified)
                {
                    " (local edits detected — will be overwritten)"
                } else {
                    ""
                };
                write_line(
                    &format!(
                        "  Package '{}@{}' is already installed{mod_note}.",
                        item.name, item.version
                    ),
                    Some(Color::Yellow),
                )?;
                write_line(
                    "  Do you want to reinstall the same package?",
                    Some(Color::White),
                )?;

                let b1 = "[Reinstall / Repair]";
                let b2 = "[Abort]";
                let row_str = if *choice == ConfirmChoice::ReinstallOrRepair {
                    format!("  > {b1}    {b2}")
                } else {
                    format!("    {b1}  > {b2}")
                };
                if let Some(y) = write_line(&row_str, Some(Color::Cyan))? {
                    let x1_start = row_str.find(b1).unwrap_or(2) as u16;
                    let x1_end = x1_start + b1.len() as u16 - 1;
                    let x2_start = row_str.find(b2).unwrap_or(28) as u16;
                    let x2_end = x2_start + b2.len() as u16 - 1;
                    hitboxes.confirm_buttons.push((
                        y,
                        x1_start,
                        x1_end,
                        ConfirmChoice::ReinstallOrRepair,
                    ));
                    hitboxes
                        .confirm_buttons
                        .push((y, x2_start, x2_end, ConfirmChoice::Abort));
                }
                write_line(
                    "  Keys: Left/Right switch | y/r/Enter Reinstall | n/Esc Abort | q quit",
                    Some(Color::DarkGrey),
                )?;
            }
            ConfirmPrompt::RepairOrAbort { indices, choice } => {
                let names: Vec<String> = indices
                    .iter()
                    .filter_map(|&i| state.items.get(i))
                    .map(|it| format!("{}@{}", it.name, it.version))
                    .collect();
                write_line(
                    &format!(
                        "  Already installed: {} — Repair / reinstall cleanly?",
                        names.join(", ")
                    ),
                    Some(Color::Yellow),
                )?;
                let b1 = "[Repair / Reinstall]";
                let b2 = "[Abort]";
                let row_str = if *choice == ConfirmChoice::ReinstallOrRepair {
                    format!("  > {b1}    {b2}")
                } else {
                    format!("    {b1}  > {b2}")
                };
                if let Some(y) = write_line(&row_str, Some(Color::Cyan))? {
                    let x1_start = row_str.find(b1).unwrap_or(2) as u16;
                    let x1_end = x1_start + b1.len() as u16 - 1;
                    let x2_start = row_str.find(b2).unwrap_or(28) as u16;
                    let x2_end = x2_start + b2.len() as u16 - 1;
                    hitboxes.confirm_buttons.push((
                        y,
                        x1_start,
                        x1_end,
                        ConfirmChoice::ReinstallOrRepair,
                    ));
                    hitboxes
                        .confirm_buttons
                        .push((y, x2_start, x2_end, ConfirmChoice::Abort));
                }
                write_line(
                    "  Keys: Left/Right switch | y/r/Enter Repair | n/Esc Cancel | q Abort install",
                    Some(Color::DarkGrey),
                )?;
            }
        }
    } else {
        if let Some(msg) = &state.status_message {
            write_line(msg, Some(Color::Red))?;
        }
        if state.has_installed() {
            let repair_lbl = "[Repair installed (r)]";
            let abort_lbl = "[Abort (Esc/q)]";
            let bar = format!("  {repair_lbl}   {abort_lbl}");
            if let Some(y) = write_line(&bar, Some(Color::Cyan))? {
                let rx0 = bar.find(repair_lbl).unwrap_or(2) as u16;
                let ax0 = bar.find(abort_lbl).unwrap_or(28) as u16;
                hitboxes.repair_btn = Some((y, rx0, rx0 + repair_lbl.len() as u16 - 1));
                hitboxes.abort_btn = Some((y, ax0, ax0 + abort_lbl.len() as u16 - 1));
            }
            write_line(
                "Controls: Up/Down/Click select | Space/Click toggle | r Repair | a All | Enter install | Esc/q Abort",
                Some(Color::DarkGrey),
            )?;
        } else {
            write_line(
                "Controls: Up/Down or j/k move  |  Space toggle  |  a select all  |  n deselect all  |  Enter install  |  Esc/q cancel",
                Some(Color::DarkGrey),
            )?;
        }
    }

    stderr.flush()?;
    Ok(hitboxes)
}
