use crate::config::{BorderStyle, Config, UiConfig, ViewMode};
use crate::ui::container::{
    ContainerConfig, ContainerSize, ContainerStyle, EffectPolicy, LayoutRegion, MosaicDirection,
    MosaicNode,
};
use ratatui::layout::Rect;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct PlacedContainer {
    pub name: String,
    pub description: String,
    pub outer_rect: Rect,
    pub inner_rect: Rect,
    pub config: ContainerConfig,
}

#[derive(Debug, Clone, Default)]
pub struct ComputedLayout {
    pub area: Rect,
    pub containers: Vec<PlacedContainer>,
}

impl ComputedLayout {
    pub fn find_container(&self, name: &str) -> Option<&PlacedContainer> {
        self.containers.iter().find(|c| c.name == name)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ExclusionMask {
    pub rects: Vec<Rect>,
}

impl ExclusionMask {
    pub fn from_layout(layout: &ComputedLayout) -> Self {
        Self::from_layout_with_styles(layout, &BTreeMap::new())
    }

    /// Protects every container surface, including transparent panels, from post-layout
    /// overlays and transition effects. Background transparency is handled separately.
    pub fn all_containers(layout: &ComputedLayout) -> Self {
        Self {
            rects: layout
                .containers
                .iter()
                .map(|container| container.outer_rect)
                .collect(),
        }
    }

    pub fn from_layout_with_styles(
        layout: &ComputedLayout,
        styles: &BTreeMap<String, ContainerStyle>,
    ) -> Self {
        let mut rects = Vec::with_capacity(layout.containers.len());
        for c in &layout.containers {
            let policy = styles
                .get(&c.name)
                .map(|s| s.effects)
                .unwrap_or(c.config.effects);
            let transparent = match styles.get(&c.name).map(|style| &style.background) {
                Some(crate::ui::container::BackgroundFill::Transparent) => true,
                Some(crate::ui::container::BackgroundFill::Solid(_)) => false,
                Some(crate::ui::container::BackgroundFill::Inherit) | None => c.config.transparent,
            };
            // Transparent containers intentionally reveal the background canvas
            // across their whole rectangle; opaque containers remain isolated.
            if policy != EffectPolicy::Allow && !transparent {
                rects.push(c.outer_rect);
            }
        }
        Self { rects }
    }

    pub fn contains(&self, x: u16, y: u16) -> bool {
        self.rects
            .iter()
            .any(|r| x >= r.x && x < r.right() && y >= r.y && y < r.bottom())
    }
}

pub fn compute_dashboard_layout(screen: Rect, cfg: &Config, view_mode: ViewMode) -> ComputedLayout {
    let mut ui = match view_mode {
        ViewMode::Dashboard => cfg.ui.clone(),
        ViewMode::Compact => {
            let mut compact = cfg.ui.clone();
            compact.padding = compact.padding.min(1);
            compact.gap = 0;
            for c in &mut compact.containers {
                c.padding = 0;
            }
            compact
        }
        ViewMode::Minimal => {
            let mut minimal = UiConfig {
                padding: cfg.ui.padding.min(1),
                gap: cfg.ui.gap,
                min_container_width: cfg.ui.min_container_width,
                containers: Vec::new(),
                active_containers: None,
                mosaic: None,
                cell_aspect: cfg.ui.cell_aspect,
            };
            if let Some(c) = cfg.ui.containers.iter().find(|c| c.visible) {
                minimal.containers.push(c.clone());
            }
            minimal
        }
    };

    // On short terminals, keep the activity graphs readable by reclaiming
    // spare welcome/footer height and inter-row gaps before the grid is sized.
    if screen.height < 38 {
        ui.padding = 0;
        ui.gap = 0;
        for c in &mut ui.containers {
            // Only relax the implicit minimum for compact terminals. An explicit per-container
            // minimum remains a hard constraint and is handled by mosaic fallback.
            if c.min_height.is_none() {
                c.min_height = Some(3);
            }
        }
    }

    for c in &mut ui.containers {
        let ov_style = cfg
            .container_styles
            .get(&c.name)
            .and_then(|s| s.border_style);
        if let Some(st) = ov_style {
            if st == BorderStyle::None {
                c.border.enabled = false;
                c.border.style = Some(BorderStyle::None);
            } else {
                c.border.enabled = true;
                c.border.style = Some(st);
            }
        } else if cfg.theme.border_type == BorderStyle::None {
            c.border.enabled = false;
        }
        // Activity's information block, chart heading, and two history graphs form one
        // indivisible widget. Keep its full content readable by reserving the minimum in
        // the generic layout pass, including the frame and title when present.
        if c.kind == crate::ui::container::ComponentKind::Activity
            && c.graph_style
                .unwrap_or(crate::config::GraphStyle::Sparkline)
                == crate::config::GraphStyle::Sparkline
        {
            // Reserve the same widget geometry regardless of whether its border is drawn.
            // Border visibility is a paint-only choice and must not change mosaic allocation.
            let decoration = 2;
            let padding = c.padding.saturating_mul(2);
            c.min_height = Some(
                c.min_height
                    .unwrap_or(0)
                    .max(6u16.saturating_add(decoration).saturating_add(padding)),
            );
        }
    }

    // Reserve the absolute bottom row permanently for the Vim-style command line
    // so opening, typing, or closing `:` never shifts or resizes dashboard containers.
    let dashboard_area = if screen.height >= 2 {
        Rect::new(screen.x, screen.y, screen.width, screen.height - 1)
    } else {
        screen
    };

    compute_layout(dashboard_area, &ui)
}

/// Computes deterministic, balanced, non-overlapping `Rect` geometry for a flat queue of
/// independent containers across interface regions (`top`, `left`, `main`, `right`, `bottom`).
pub fn compute_layout(viewport: Rect, ui: &UiConfig) -> ComputedLayout {
    let mut out = ComputedLayout {
        area: viewport,
        containers: Vec::new(),
    };
    if viewport.width == 0 || viewport.height == 0 {
        return out;
    }

    let pad_x = ui.padding.min(viewport.width / 2);
    let pad_y = ui.padding.min(viewport.height / 2);
    let work = Rect::new(
        viewport.x.saturating_add(pad_x),
        viewport.y.saturating_add(pad_y),
        viewport.width.saturating_sub(pad_x.saturating_mul(2)),
        viewport.height.saturating_sub(pad_y.saturating_mul(2)),
    )
    .intersection(viewport);

    if work.width == 0 || work.height == 0 {
        return out;
    }

    let mut ordered: Vec<(usize, &ContainerConfig)> = ui
        .containers
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.visible
                && ui
                    .active_containers
                    .as_ref()
                    .is_none_or(|active| active.iter().any(|id| id == &c.name))
        })
        .collect();
    ordered.sort_by_key(|(idx, c)| (c.order, *idx));

    if ordered.is_empty() {
        return out;
    }

    let mut top_items = Vec::new();
    let mut left_items = Vec::new();
    let mut main_items = Vec::new();
    let mut right_items = Vec::new();
    let mut bottom_items = Vec::new();

    for (_, c) in ordered {
        match c.region {
            LayoutRegion::Top => top_items.push(c),
            LayoutRegion::Left => left_items.push(c),
            LayoutRegion::Main => main_items.push(c),
            LayoutRegion::Right => right_items.push(c),
            LayoutRegion::Bottom => bottom_items.push(c),
        }
    }

    let min_col_w = ui.min_container_width.max(6);
    let top_rows = group_into_rows(&top_items, work.width, ui.gap, min_col_w);
    let bottom_rows = group_into_rows(&bottom_items, work.width, ui.gap, min_col_w);
    let has_middle = !left_items.is_empty() || !main_items.is_empty() || !right_items.is_empty();

    // Allocate vertical bands: Top rows, optional Middle band, Bottom rows.
    let mut band_specs: Vec<AxisSpec> = Vec::new();
    for row in &top_rows {
        band_specs.push(row_vertical_spec(row));
    }
    let middle_band_idx = if has_middle {
        let idx = band_specs.len();
        band_specs.push(AxisSpec {
            size: ContainerSize::Fill(1),
            min: None,
            max: None,
        });
        Some(idx)
    } else {
        None
    };
    for row in &bottom_rows {
        band_specs.push(row_vertical_spec(row));
    }

    let band_rects = allocate_vertical_bands(work, ui.gap, &band_specs);

    let mut band_cursor = 0usize;
    for row in &top_rows {
        if let Some(&row_rect) = band_rects.get(band_cursor) {
            place_row(row, row_rect, ui.gap, viewport, &mut out);
        }
        band_cursor += 1;
    }

    if let Some(mid_idx) = middle_band_idx {
        if let Some(&mid_rect) = band_rects.get(mid_idx)
            && mid_rect.width > 0
            && mid_rect.height > 0
        {
            place_middle_band(
                mid_rect,
                &left_items,
                &main_items,
                &right_items,
                ui.gap,
                min_col_w,
                viewport,
                &mut out,
                ui.mosaic.as_ref(),
                ui.cell_aspect,
            );
        }
        band_cursor += 1;
    }

    for row in &bottom_rows {
        if let Some(&row_rect) = band_rects.get(band_cursor) {
            place_row(row, row_rect, ui.gap, viewport, &mut out);
        }
        band_cursor += 1;
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn place_middle_band(
    mid_rect: Rect,
    left_items: &[&ContainerConfig],
    main_items: &[&ContainerConfig],
    right_items: &[&ContainerConfig],
    gap: u16,
    min_col_w: u16,
    viewport: Rect,
    out: &mut ComputedLayout,
    mosaic: Option<&MosaicNode>,
    cell_aspect: f32,
) {
    let mut regions: Vec<(u8, AxisSpec)> = Vec::new();
    if !left_items.is_empty() {
        regions.push((0, sidebar_width_spec(left_items)));
    }
    if !main_items.is_empty() {
        regions.push((
            1,
            AxisSpec {
                size: ContainerSize::Fill(1),
                min: None,
                max: None,
            },
        ));
    }
    if !right_items.is_empty() {
        regions.push((2, sidebar_width_spec(right_items)));
    }

    if regions.is_empty() {
        return;
    }

    let specs: Vec<AxisSpec> = regions.iter().map(|(_, s)| *s).collect();
    let col_rects = allocate_horizontal_bands(mid_rect, gap, &specs);

    for ((tag, _), rect) in regions.into_iter().zip(col_rects) {
        if rect.width == 0 || rect.height == 0 {
            continue;
        }
        match tag {
            0 => place_vertical_column(left_items, rect, gap, viewport, out),
            1 => {
                if let Some(tree) = mosaic {
                    let available: std::collections::HashMap<&str, &ContainerConfig> =
                        main_items.iter().map(|c| (c.name.as_str(), *c)).collect();
                    if let Some(tree) = prune_mosaic(tree, &available) {
                        place_mosaic_node(
                            &tree,
                            rect,
                            gap,
                            cell_aspect.clamp(0.2, 1.0),
                            &available,
                            min_col_w,
                            viewport,
                            out,
                        );
                    }
                } else {
                    let rows = group_into_rows(main_items, rect.width, gap, min_col_w);
                    let row_specs: Vec<AxisSpec> =
                        rows.iter().map(|r| row_vertical_spec(r)).collect();
                    let row_rects = allocate_vertical_bands(rect, gap, &row_specs);
                    for (row, rrect) in rows.iter().zip(row_rects) {
                        place_row(row, rrect, gap, viewport, out);
                    }
                }
            }
            _ => place_vertical_column(right_items, rect, gap, viewport, out),
        }
    }
}

fn prune_mosaic(
    tree: &MosaicNode,
    available: &std::collections::HashMap<&str, &ContainerConfig>,
) -> Option<MosaicNode> {
    match tree {
        MosaicNode::Leaf { id } => available.contains_key(id.as_str()).then(|| tree.clone()),
        MosaicNode::Split {
            direction,
            ratio,
            first,
            second,
        } => match (
            prune_mosaic(first, available),
            prune_mosaic(second, available),
        ) {
            (Some(first), Some(second)) => Some(MosaicNode::Split {
                direction: *direction,
                ratio: *ratio,
                first: Box::new(first),
                second: Box::new(second),
            }),
            (Some(only), None) | (None, Some(only)) => Some(only),
            (None, None) => None,
        },
    }
}

const MOSAIC_SEARCH_BUDGET: usize = 1024;
const MOSAIC_FALLBACK_SEARCH_BUDGET: usize = 1024;
const MOSAIC_FALLBACK_SUBTREE_BUDGET: usize = 64;
const MAX_MOSAIC_SPLIT_CANDIDATES: usize = 8;

#[derive(Debug, Clone, Copy)]
struct MosaicSearchBudget {
    remaining: usize,
}

impl MosaicSearchBudget {
    fn new(limit: usize) -> Self {
        Self { remaining: limit }
    }

    fn consume(&mut self) -> bool {
        if self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        true
    }
}

#[allow(clippy::too_many_arguments)]
fn place_mosaic_node(
    tree: &MosaicNode,
    rect: Rect,
    gap: u16,
    cell_aspect: f32,
    available: &std::collections::HashMap<&str, &ContainerConfig>,
    min_container_width: u16,
    viewport: Rect,
    out: &mut ComputedLayout,
) {
    let mut search_budget = MosaicSearchBudget::new(MOSAIC_SEARCH_BUDGET);
    let placements = try_mosaic_layout(
        tree,
        rect,
        gap,
        cell_aspect,
        available,
        min_container_width,
        &mut search_budget,
    )
    .unwrap_or_else(|| {
        // A failed full-tree search must not make the first frame stall. Fallback gets
        // its own small, shared budget and keeps the largest branches that still fit.
        let mut fallback_budget = MosaicSearchBudget::new(MOSAIC_FALLBACK_SEARCH_BUDGET);
        fallback_mosaic_layout(
            tree,
            rect,
            gap,
            cell_aspect,
            available,
            min_container_width,
            &mut fallback_budget,
        )
    });

    for (id, panel_rect) in placements {
        if let Some(container) = available.get(id.as_str()) {
            let clipped = panel_rect.intersection(viewport);
            if clipped.width > 0 && clipped.height > 0 {
                push_placed_container(container, clipped, out);
            }
        }
    }
}

fn try_mosaic_layout(
    tree: &MosaicNode,
    rect: Rect,
    gap: u16,
    cell_aspect: f32,
    available: &std::collections::HashMap<&str, &ContainerConfig>,
    min_container_width: u16,
    budget: &mut MosaicSearchBudget,
) -> Option<Vec<(String, Rect)>> {
    if rect.width == 0 || rect.height == 0 || !budget.consume() {
        return None;
    }

    match tree {
        MosaicNode::Leaf { id } => {
            let container = available.get(id.as_str())?;
            let min_width = container.min_width.unwrap_or(min_container_width).max(1);
            let min_height = container.min_height.unwrap_or(4).max(1);
            (rect.width >= min_width && rect.height >= min_height).then(|| vec![(id.clone(), rect)])
        }
        MosaicNode::Split {
            direction,
            ratio,
            first,
            second,
        } => {
            let preferred = match direction {
                MosaicDirection::Horizontal => MosaicDirection::Horizontal,
                MosaicDirection::Vertical => MosaicDirection::Vertical,
                MosaicDirection::Auto => {
                    if rect.width as f32 * cell_aspect.max(0.2) >= rect.height as f32 {
                        MosaicDirection::Horizontal
                    } else {
                        MosaicDirection::Vertical
                    }
                }
            };
            let alternate = match preferred {
                MosaicDirection::Horizontal => MosaicDirection::Vertical,
                MosaicDirection::Vertical | MosaicDirection::Auto => MosaicDirection::Horizontal,
            };

            for axis in [preferred, alternate] {
                let total = if axis == MosaicDirection::Horizontal {
                    rect.width
                } else {
                    rect.height
                };
                if total <= gap.saturating_add(1) {
                    continue;
                }

                let usable = total - gap;
                let min_first = minimum_mosaic_extent(first, axis, available, min_container_width);
                let min_second =
                    minimum_mosaic_extent(second, axis, available, min_container_width);
                if min_first.saturating_add(min_second) > usable {
                    continue;
                }

                let target = ((usable as f32) * ratio.clamp(0.05, 0.95)).round() as u16;
                let candidates = mosaic_split_candidates(usable, target, min_first, min_second);

                for first_size in candidates {
                    let second_size = usable - first_size;
                    let (first_rect, second_rect) = if axis == MosaicDirection::Horizontal {
                        (
                            Rect::new(rect.x, rect.y, first_size, rect.height),
                            Rect::new(
                                rect.x.saturating_add(first_size).saturating_add(gap),
                                rect.y,
                                second_size,
                                rect.height,
                            ),
                        )
                    } else {
                        (
                            Rect::new(rect.x, rect.y, rect.width, first_size),
                            Rect::new(
                                rect.x,
                                rect.y.saturating_add(first_size).saturating_add(gap),
                                rect.width,
                                second_size,
                            ),
                        )
                    };

                    // Search the first branch before spending work on the second. The old
                    // tuple expression evaluated both recursively even when the first failed.
                    let Some(mut first_layout) = try_mosaic_layout(
                        first,
                        first_rect,
                        gap,
                        cell_aspect,
                        available,
                        min_container_width,
                        budget,
                    ) else {
                        if budget.remaining == 0 {
                            return None;
                        }
                        continue;
                    };
                    let Some(second_layout) = try_mosaic_layout(
                        second,
                        second_rect,
                        gap,
                        cell_aspect,
                        available,
                        min_container_width,
                        budget,
                    ) else {
                        if budget.remaining == 0 {
                            return None;
                        }
                        continue;
                    };

                    first_layout.extend(second_layout);
                    return Some(first_layout);
                }
            }
            None
        }
    }
}

/// Lower bound for the width or height a mosaic subtree can occupy. It is used only
/// to prune impossible split positions; the recursive layout remains the final check.
fn minimum_mosaic_extent(
    tree: &MosaicNode,
    axis: MosaicDirection,
    available: &std::collections::HashMap<&str, &ContainerConfig>,
    min_container_width: u16,
) -> u16 {
    match tree {
        MosaicNode::Leaf { id } => {
            let Some(container) = available.get(id.as_str()) else {
                return u16::MAX;
            };
            match axis {
                MosaicDirection::Horizontal => {
                    container.min_width.unwrap_or(min_container_width).max(1)
                }
                MosaicDirection::Vertical => container.min_height.unwrap_or(4).max(1),
                MosaicDirection::Auto => 1,
            }
        }
        MosaicNode::Split { first, second, .. } => {
            let first = minimum_mosaic_extent(first, axis, available, min_container_width);
            let second = minimum_mosaic_extent(second, axis, available, min_container_width);
            // The solver may rotate a subtree, so the maximum leaf minimum is a
            // safe lower bound on either axis. The recursive placement checks the
            // actual geometry, including gaps and split proportions.
            first.max(second)
        }
    }
}

fn mosaic_split_candidates(usable: u16, target: u16, min_first: u16, min_second: u16) -> Vec<u16> {
    if usable < 2 || min_first.saturating_add(min_second) > usable {
        return Vec::new();
    }

    let lower = min_first.max(1).min(usable - 1);
    let upper = usable.saturating_sub(min_second).min(usable - 1);
    if lower > upper {
        return Vec::new();
    }

    let clamped_target = target.clamp(lower, upper);
    let span = upper - lower;
    let midpoint = lower + span / 2;
    // Promote before multiplication: `span` is u16 and can be close to u16::MAX.
    let span_wide = u32::from(span);
    let one_quarter = lower + (span_wide / 4) as u16;
    let three_quarters = lower + ((span_wide * 3) / 4) as u16;
    let one_third = lower + (span_wide / 3) as u16;
    let two_thirds = lower + ((span_wide * 2) / 3) as u16;

    let mut candidates = vec![
        clamped_target,
        lower,
        upper,
        midpoint,
        one_quarter,
        three_quarters,
        one_third,
        two_thirds,
    ];
    candidates.sort_by_key(|size| size.abs_diff(target));
    candidates.dedup();
    candidates.truncate(MAX_MOSAIC_SPLIT_CANDIDATES);
    candidates
}

fn fallback_mosaic_layout(
    tree: &MosaicNode,
    rect: Rect,
    gap: u16,
    cell_aspect: f32,
    available: &std::collections::HashMap<&str, &ContainerConfig>,
    min_container_width: u16,
    budget: &mut MosaicSearchBudget,
) -> Vec<(String, Rect)> {
    // Give each subtree a small independent attempt to fit as a whole, while
    // charging the actual work against one global fallback budget.
    let allowance = budget.remaining.min(MOSAIC_FALLBACK_SUBTREE_BUDGET);
    let mut local_budget = MosaicSearchBudget::new(allowance);
    let layout = try_mosaic_layout(
        tree,
        rect,
        gap,
        cell_aspect,
        available,
        min_container_width,
        &mut local_budget,
    );
    let spent = allowance.saturating_sub(local_budget.remaining);
    budget.remaining = budget.remaining.saturating_sub(spent);
    if let Some(layout) = layout {
        return layout;
    }

    match tree {
        MosaicNode::Leaf { id } => {
            let Some(container) = available.get(id.as_str()) else {
                return Vec::new();
            };
            let min_width = container.min_width.unwrap_or(min_container_width).max(1);
            let min_height = container.min_height.unwrap_or(4).max(1);
            if rect.width >= min_width && rect.height >= min_height {
                vec![(id.clone(), rect)]
            } else {
                Vec::new()
            }
        }
        MosaicNode::Split { first, second, .. } => {
            if budget.remaining == 0 {
                return Vec::new();
            }
            let first_layout = fallback_mosaic_layout(
                first,
                rect,
                gap,
                cell_aspect,
                available,
                min_container_width,
                budget,
            );
            let second_layout = fallback_mosaic_layout(
                second,
                rect,
                gap,
                cell_aspect,
                available,
                min_container_width,
                budget,
            );
            if first_layout.len() >= second_layout.len() {
                first_layout
            } else {
                second_layout
            }
        }
    }
}

fn place_vertical_column(
    items: &[&ContainerConfig],
    area: Rect,
    gap: u16,
    viewport: Rect,
    out: &mut ComputedLayout,
) {
    if items.is_empty() || area.width == 0 || area.height == 0 {
        return;
    }
    let specs: Vec<AxisSpec> = items
        .iter()
        .map(|c| AxisSpec {
            size: normalize_fill_or_auto(c.height),
            min: c.min_height,
            max: c.max_height,
        })
        .collect();
    let rects = allocate_vertical_bands(area, gap, &specs);
    for (c, rect) in items.iter().zip(rects) {
        let width = resolve_cross_size(c.width, rect.width, c.min_width, c.max_width);
        let outer = Rect::new(rect.x, rect.y, width, rect.height)
            .intersection(area)
            .intersection(viewport);
        push_placed_container(c, outer, out);
    }
}

fn sidebar_width_spec(items: &[&ContainerConfig]) -> AxisSpec {
    for c in items {
        if !matches!(c.width, ContainerSize::Auto | ContainerSize::Fill(_)) {
            return AxisSpec {
                size: c.width,
                min: c.min_width,
                max: c.max_width,
            };
        }
    }
    let min = items
        .iter()
        .filter_map(|item| item.min_width)
        .max()
        .or(Some(16));
    let max = items.iter().find_map(|item| item.max_width).or(Some(40));
    AxisSpec {
        size: ContainerSize::Percent(24),
        min,
        max,
    }
}

/// Groups a linear queue of containers into rows from left to right.
/// Respects explicit `row` grouping, explicit percentage widths that fill 100%,
/// and responsive width wrapping when `Auto` items would become narrower than `min_col_w`.
fn group_into_rows<'a>(
    items: &[&'a ContainerConfig],
    avail_width: u16,
    gap: u16,
    min_col_w: u16,
) -> Vec<Vec<&'a ContainerConfig>> {
    if items.is_empty() {
        return Vec::new();
    }

    // Step 1: Split into segments whenever `c.row` explicitly changes.
    let mut segments: Vec<Vec<&'a ContainerConfig>> = Vec::new();
    let mut cur_seg: Vec<&'a ContainerConfig> = Vec::new();
    let mut prev_row: Option<u16> = items[0].row;

    for &item in items {
        if !cur_seg.is_empty() && (item.row.is_some() || prev_row.is_some()) && item.row != prev_row
        {
            segments.push(std::mem::take(&mut cur_seg));
        }
        prev_row = item.row;
        cur_seg.push(item);
    }
    if !cur_seg.is_empty() {
        segments.push(cur_seg);
    }

    // Step 2: Wrap each segment cleanly left-to-right based on percentage saturation or min width.
    let mut rows: Vec<Vec<&'a ContainerConfig>> = Vec::new();
    for seg in segments {
        let all_auto = seg.iter().all(|c| matches!(c.width, ContainerSize::Auto));

        if all_auto {
            // Balanced wrapping for pure Auto queues: compute how many fit per row, then balance evenly.
            let item_min = seg
                .iter()
                .map(|c| c.min_width.unwrap_or(min_col_w).max(4))
                .max()
                .unwrap_or(min_col_w);
            let max_per_row = compute_max_items_per_row(avail_width, gap, item_min);
            let total = seg.len();
            if total <= max_per_row {
                rows.push(seg);
            } else {
                let row_count = total.div_ceil(max_per_row);
                let base = total / row_count;
                let extra = total % row_count;
                let mut offset = 0;
                for r in 0..row_count {
                    let take = base + usize::from(r < extra);
                    rows.push(seg[offset..offset + take].to_vec());
                    offset += take;
                }
            }
            continue;
        }

        let mut cur_row: Vec<&'a ContainerConfig> = Vec::new();
        let mut used_pct: u16 = 0;
        let mut row_closed = false;

        for item in seg {
            let wants_full_row = matches!(item.width, ContainerSize::Percent(100));
            let next_pct = match item.width {
                ContainerSize::Percent(p) => Some(p.min(100)),
                _ => None,
            };

            let would_overflow_pct = if let Some(p) = next_pct {
                !cur_row.is_empty() && used_pct.saturating_add(p) > 100
            } else {
                false
            };

            let would_crowd_width = if !cur_row.is_empty() && item.row.is_none() {
                let next_count = cur_row.len() + 1;
                let total_gap = gap.saturating_mul((next_count - 1) as u16);
                let needed_min: u16 = cur_row
                    .iter()
                    .chain(std::iter::once(&item))
                    .map(|c| c.min_width.unwrap_or(min_col_w).max(4))
                    .sum();
                avail_width > 0
                    && needed_min.saturating_add(total_gap) > avail_width
                    && next_pct.is_none()
            } else {
                false
            };

            if !cur_row.is_empty()
                && (row_closed || wants_full_row || would_overflow_pct || would_crowd_width)
            {
                rows.push(std::mem::take(&mut cur_row));
                used_pct = 0;
                row_closed = false;
            }

            match item.width {
                ContainerSize::Percent(p) => {
                    used_pct = used_pct.saturating_add(p.min(100));
                    if used_pct >= 100 {
                        row_closed = true;
                    }
                }
                ContainerSize::Fill(_) if used_pct > 0 => {
                    // Fill following fixed/percent columns completes the row.
                    row_closed = true;
                }
                _ => {}
            }
            cur_row.push(item);
        }
        if !cur_row.is_empty() {
            rows.push(cur_row);
        }
    }

    rows
}

fn compute_max_items_per_row(avail_width: u16, gap: u16, min_item_w: u16) -> usize {
    if avail_width == 0 || min_item_w == 0 {
        return 1;
    }
    let mut k = 1usize;
    loop {
        let next = k + 1;
        let needed = (min_item_w as u32)
            .saturating_mul(next as u32)
            .saturating_add((gap as u32).saturating_mul((next - 1) as u32));
        if needed > avail_width as u32 {
            return k;
        }
        k = next;
    }
}

fn row_vertical_spec(row: &[&ContainerConfig]) -> AxisSpec {
    let mut fixed_max: Option<u16> = None;
    let mut pct_max: Option<u16> = None;
    let mut fill_weight: u16 = 0;
    let mut min_h: Option<u16> = None;
    let mut max_h: Option<u16> = None;

    for c in row {
        if let Some(mn) = c.min_height {
            min_h = Some(min_h.map_or(mn, |cur| cur.max(mn)));
        }
        if let Some(mx) = c.max_height {
            max_h = Some(max_h.map_or(mx, |cur| cur.min(mx)));
        }
        match c.height {
            ContainerSize::Fixed(n) => {
                fixed_max = Some(fixed_max.map_or(n, |cur| cur.max(n)));
            }
            ContainerSize::Percent(p) => {
                pct_max = Some(pct_max.map_or(p, |cur| cur.max(p)));
            }
            ContainerSize::Fill(w) => {
                fill_weight = fill_weight.max(w.max(1));
            }
            ContainerSize::Auto => {
                fill_weight = fill_weight.max(1);
            }
        }
    }

    let size = if let Some(f) = fixed_max {
        ContainerSize::Fixed(f)
    } else if let Some(p) = pct_max {
        ContainerSize::Percent(p)
    } else {
        ContainerSize::Fill(fill_weight.max(1))
    };

    AxisSpec {
        size,
        min: min_h,
        max: max_h,
    }
}

fn place_row(
    row: &[&ContainerConfig],
    row_rect: Rect,
    gap: u16,
    viewport: Rect,
    out: &mut ComputedLayout,
) {
    if row.is_empty() || row_rect.width == 0 || row_rect.height == 0 {
        return;
    }
    let specs: Vec<AxisSpec> = row
        .iter()
        .map(|c| AxisSpec {
            size: normalize_fill_or_auto(c.width),
            min: c.min_width,
            max: c.max_width,
        })
        .collect();

    let cell_rects = allocate_horizontal_bands(row_rect, gap, &specs);
    for (c, cell_rect) in row.iter().zip(cell_rects) {
        let h = resolve_cross_size(c.height, cell_rect.height, c.min_height, c.max_height);
        let outer = Rect::new(cell_rect.x, cell_rect.y, cell_rect.width, h)
            .intersection(row_rect)
            .intersection(viewport);
        push_placed_container(c, outer, out);
    }
}

fn push_placed_container(c: &ContainerConfig, outer: Rect, out: &mut ComputedLayout) {
    if outer.width == 0 || outer.height == 0 {
        return;
    }
    let has_border = c.border.enabled && c.border.style != Some(BorderStyle::None);
    let has_title = c
        .border
        .title
        .as_deref()
        .or(c.content.title.as_deref())
        .is_some_and(|t| !t.is_empty());
    let padding = if c.kind == crate::ui::container::ComponentKind::Canvas {
        0
    } else {
        c.padding
    };
    let inner = compute_inner_rect_with_title(outer, has_border, has_title, padding);
    out.containers.push(PlacedContainer {
        name: c.name.clone(),
        description: c.description.clone(),
        outer_rect: outer,
        inner_rect: inner,
        config: c.clone(),
    });
}

#[derive(Debug, Clone, Copy)]
struct AxisSpec {
    size: ContainerSize,
    min: Option<u16>,
    max: Option<u16>,
}

fn normalize_fill_or_auto(s: ContainerSize) -> ContainerSize {
    match s {
        ContainerSize::Auto => ContainerSize::Fill(1),
        other => other,
    }
}

fn allocate_vertical_bands(area: Rect, gap: u16, specs: &[AxisSpec]) -> Vec<Rect> {
    let (eff_gap, lengths) = allocate_axis(area.height, gap, specs);
    let mut rects = Vec::with_capacity(lengths.len());
    let mut cursor = area.y;
    for (idx, len) in lengths.into_iter().enumerate() {
        let rect = Rect::new(area.x, cursor, area.width, len).intersection(area);
        rects.push(rect);
        cursor = cursor.saturating_add(len);
        if idx + 1 < specs.len() {
            cursor = cursor.saturating_add(eff_gap);
        }
    }
    rects
}

fn allocate_horizontal_bands(area: Rect, gap: u16, specs: &[AxisSpec]) -> Vec<Rect> {
    let (eff_gap, lengths) = allocate_axis(area.width, gap, specs);
    let mut rects = Vec::with_capacity(lengths.len());
    let mut cursor = area.x;
    for (idx, len) in lengths.into_iter().enumerate() {
        let rect = Rect::new(cursor, area.y, len, area.height).intersection(area);
        rects.push(rect);
        cursor = cursor.saturating_add(len);
        if idx + 1 < specs.len() {
            cursor = cursor.saturating_add(eff_gap);
        }
    }
    rects
}

fn allocate_axis(total_avail: u16, gap: u16, specs: &[AxisSpec]) -> (u16, Vec<u16>) {
    if specs.is_empty() || total_avail == 0 {
        return (0, vec![0; specs.len()]);
    }
    let gap_count = specs.len().saturating_sub(1) as u16;
    let total_gap = gap
        .saturating_mul(gap_count)
        .min(total_avail.saturating_sub(specs.len().min(total_avail as usize) as u16));
    let eff_gap = if gap_count > 0 {
        total_gap / gap_count
    } else {
        0
    };
    let usable = total_avail.saturating_sub(eff_gap.saturating_mul(gap_count));

    let mut sizes = vec![0u16; specs.len()];
    let mut remaining = usable;
    let mut fill_indices = Vec::new();
    let mut total_fill_weight: u32 = 0;

    // Pass 1: compute desired Fixed and Percent lengths
    let mut desired_fixed_sum: u32 = 0;
    let mut desired = vec![0u16; specs.len()];
    let percent_total: u32 = specs
        .iter()
        .map(|s| match s.size {
            ContainerSize::Percent(p) => p.min(100) as u32,
            _ => 0,
        })
        .sum();
    let last_percent = specs
        .iter()
        .rposition(|s| matches!(s.size, ContainerSize::Percent(_)));
    for (idx, spec) in specs.iter().enumerate() {
        match spec.size {
            ContainerSize::Fixed(n) => {
                let d = clamp_bounds(n, spec.min, spec.max);
                desired[idx] = d;
                desired_fixed_sum += d as u32;
            }
            ContainerSize::Percent(pct) => {
                let raw = if percent_total >= 100 && Some(idx) == last_percent {
                    usable.saturating_sub(desired_fixed_sum.min(u16::MAX as u32) as u16)
                } else {
                    ((usable as u32 * pct.min(100) as u32) / 100) as u16
                };
                let d = clamp_bounds(raw, spec.min, spec.max);
                desired[idx] = d;
                desired_fixed_sum += d as u32;
            }
            ContainerSize::Fill(_) | ContainerSize::Auto => {
                let weight = match spec.size {
                    ContainerSize::Fill(v) => v.max(1) as u32,
                    _ => 1,
                };
                total_fill_weight += weight;
                fill_indices.push((idx, weight));
            }
        }
    }

    // If Fixed+Percent items exceed usable space, scale them proportionally so later bands aren't starved to 0.
    if desired_fixed_sum > usable as u32 && desired_fixed_sum > 0 {
        for (idx, spec) in specs.iter().enumerate() {
            if matches!(
                spec.size,
                ContainerSize::Fixed(_) | ContainerSize::Percent(_)
            ) {
                let scaled = ((desired[idx] as u32 * usable as u32) / desired_fixed_sum) as u16;
                let alloc = scaled.min(remaining);
                sizes[idx] = alloc;
                remaining = remaining.saturating_sub(alloc);
            }
        }
    } else {
        for (idx, spec) in specs.iter().enumerate() {
            if matches!(
                spec.size,
                ContainerSize::Fixed(_) | ContainerSize::Percent(_)
            ) {
                let alloc = desired[idx].min(remaining);
                sizes[idx] = alloc;
                remaining = remaining.saturating_sub(alloc);
            }
        }
    }

    // Pass 2: reserve each fill band's minimum before sharing leftover space.
    // This keeps content minimums (such as Activity's charts) intact when the
    // terminal is just tall enough for the dashboard.
    if !fill_indices.is_empty() && remaining > 0 && total_fill_weight > 0 {
        let min_total: u32 = fill_indices
            .iter()
            .map(|(idx, _)| {
                let spec = specs[*idx];
                spec.min.unwrap_or(0).min(spec.max.unwrap_or(u16::MAX)) as u32
            })
            .sum();
        let enough_for_minimums = min_total <= remaining as u32;
        let extra_total = if enough_for_minimums {
            remaining.saturating_sub(min_total as u16)
        } else {
            0
        };
        let mut extra_remaining = extra_total;
        let mut fill_remaining = remaining;
        for (pos, &(idx, weight)) in fill_indices.iter().enumerate() {
            let is_last = pos + 1 == fill_indices.len();
            let spec = specs[idx];
            let minimum = spec.min.unwrap_or(0).min(spec.max.unwrap_or(u16::MAX));
            let raw = if enough_for_minimums {
                let extra = if is_last {
                    extra_remaining
                } else {
                    ((extra_total as u32 * weight) / total_fill_weight) as u16
                };
                extra_remaining = extra_remaining.saturating_sub(extra);
                minimum.saturating_add(extra)
            } else if min_total > 0 {
                ((fill_remaining as u32 * minimum as u32) / min_total) as u16
            } else if is_last {
                fill_remaining
            } else {
                ((remaining as u32 * weight) / total_fill_weight) as u16
            };
            let clamped = clamp_bounds(raw, spec.min, spec.max).min(fill_remaining);
            sizes[idx] = clamped;
            fill_remaining = fill_remaining.saturating_sub(clamped);
        }
    }

    (eff_gap, sizes)
}

fn resolve_cross_size(
    size: ContainerSize,
    avail: u16,
    min_v: Option<u16>,
    max_v: Option<u16>,
) -> u16 {
    let raw = match size {
        ContainerSize::Fixed(n) => n,
        ContainerSize::Percent(pct) => ((avail as u32 * pct.min(100) as u32) / 100) as u16,
        ContainerSize::Fill(_) | ContainerSize::Auto => avail,
    };
    clamp_bounds(raw, min_v, max_v).min(avail)
}

fn clamp_bounds(val: u16, min_v: Option<u16>, max_v: Option<u16>) -> u16 {
    let mut out = val;
    if let Some(min_bound) = min_v {
        out = out.max(min_bound);
    }
    if let Some(max_bound) = max_v {
        out = out.min(max_bound);
    }
    out
}

pub fn compute_inner_rect(outer: Rect, has_border: bool, padding: u16) -> Rect {
    compute_inner_rect_with_title(outer, has_border, false, padding)
}

pub fn compute_inner_rect_with_title(
    outer: Rect,
    has_border: bool,
    has_title: bool,
    padding: u16,
) -> Rect {
    let border_inset = if has_border && outer.width >= 2 && outer.height >= 2 {
        1
    } else {
        0
    };

    let after_border = Rect::new(
        outer.x.saturating_add(border_inset),
        outer.y.saturating_add(border_inset),
        outer.width.saturating_sub(border_inset * 2),
        outer.height.saturating_sub(border_inset * 2),
    );

    if after_border.width == 0 || after_border.height == 0 {
        return Rect::ZERO;
    }

    let pad_x = padding.min(after_border.width / 2);
    let pad_y = padding.min(after_border.height / 2);
    let top_pad = if border_inset == 0 && has_title {
        pad_y.max(1).min(after_border.height)
    } else {
        pad_y
    };

    Rect::new(
        after_border.x.saturating_add(pad_x),
        after_border.y.saturating_add(top_pad),
        after_border.width.saturating_sub(pad_x * 2),
        after_border
            .height
            .saturating_sub(top_pad.saturating_add(pad_y)),
    )
}

#[cfg(test)]
mod mosaic_search_tests {
    use super::*;

    fn balanced_tree(ids: &[String]) -> MosaicNode {
        if ids.len() == 1 {
            return MosaicNode::Leaf { id: ids[0].clone() };
        }
        let middle = ids.len() / 2;
        MosaicNode::Split {
            direction: MosaicDirection::Auto,
            ratio: 0.5,
            first: Box::new(balanced_tree(&ids[..middle])),
            second: Box::new(balanced_tree(&ids[middle..])),
        }
    }

    #[test]
    fn candidate_count_is_bounded_even_for_maximum_terminal_dimensions() {
        for usable in [2, 24, 160, u16::MAX] {
            let candidates = mosaic_split_candidates(usable, usable / 2, 1, 1);
            assert!(candidates.len() <= MAX_MOSAIC_SPLIT_CANDIDATES);
        }
    }

    #[test]
    fn candidate_generation_respects_required_minimums() {
        let candidates = mosaic_split_candidates(160, 20, 48, 32);
        assert!(!candidates.is_empty());
        assert!(candidates.iter().all(|size| (48..=128).contains(size)));
        assert!(mosaic_split_candidates(60, 30, 40, 30).is_empty());
    }

    #[test]
    fn search_budget_is_a_hard_upper_bound() {
        let mut budget = MosaicSearchBudget::new(3);
        assert!(budget.consume());
        assert!(budget.consume());
        assert!(budget.consume());
        assert!(!budget.consume());
        assert_eq!(budget.remaining, 0);
    }

    #[test]
    fn large_mosaic_degrades_to_usable_panels_without_unbounded_search() {
        let mut config = Config::default();
        let ids: Vec<String> = (0..24).map(|index| format!("panel_{index:02}")).collect();
        config.ui.containers = ids
            .iter()
            .map(|id| {
                let mut container = ContainerConfig::default();
                container.name = id.clone();
                container.min_width = Some(18);
                container.min_height = Some(4);
                container
            })
            .collect();
        config.ui.active_containers = Some(ids.clone());
        config.ui.min_container_width = 18;
        config.ui.mosaic = Some(balanced_tree(&ids));

        let layout =
            compute_dashboard_layout(Rect::new(0, 0, 120, 40), &config, ViewMode::Dashboard);
        assert!(!layout.containers.is_empty());
        assert!(layout.containers.iter().all(|container| {
            container.outer_rect.width > 0
                && container.outer_rect.height > 0
                && container.outer_rect.right() <= layout.area.right()
                && container.outer_rect.bottom() <= layout.area.bottom()
        }));
    }
}
