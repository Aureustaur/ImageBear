//! Copy-on-Write tile-diff and layer-tree undo/redo history stack.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::layer::{Layer, LayerId, LayerKind, PaintTarget};
use crate::selection::SelectionMask;
use crate::tile::{MaskTile, PixelRect, TILE_PIXELS, Tile, TileCoord};

/// Bytes needed by one 256x256 single-channel mask tile.
const MASK_TILE_BYTES: usize = TILE_PIXELS;
/// Rough per-map-entry bookkeeping for hash buckets and allocator headers.
const ENTRY_HASH_OVERHEAD: usize = 32;
/// Rough per-layer metadata overhead beyond the inline `Layer` value.
const LAYER_METADATA_OVERHEAD: usize = 48;
/// Fixed allowance for vector-path allocations stored behind `LayerKind::Vector`.
const VECTOR_METADATA_OVERHEAD: usize = 128;

/// Diff of 256x256 raster tiles modified on a single layer.
#[derive(Clone, Debug)]
pub struct LayerTileDiff {
    pub layer_id: LayerId,
    pub before: HashMap<TileCoord, Option<Arc<Tile>>>,
    pub after: HashMap<TileCoord, Option<Arc<Tile>>>,
}

/// Diff of 256x256 mask tiles modified on a single layer's mask.
#[derive(Clone, Debug)]
pub struct LayerMaskDiff {
    pub layer_id: LayerId,
    pub before: HashMap<TileCoord, Option<Arc<MaskTile>>>,
    pub after: HashMap<TileCoord, Option<Arc<MaskTile>>>,
}

/// Reversible document actions recorded in `HistoryStack`.
#[derive(Clone, Debug)]
pub enum HistoryAction {
    TileEdit(LayerTileDiff),
    MaskEdit(LayerMaskDiff),
    /// O(layer-tree nodes) CoW `Arc`-shared tree snapshot for layer/group/mask structure changes.
    TreeSnapshot {
        before_layers: Vec<Layer>,
        before_active: LayerId,
        before_target: PaintTarget,
        after_layers: Vec<Layer>,
        after_active: LayerId,
        after_target: PaintTarget,
    },
    SelectionChange {
        before: SelectionMask,
        after: SelectionMask,
    },
    DocumentResize {
        before_width: u32,
        before_height: u32,
        before_layers: Vec<Layer>,
        before_selection: SelectionMask,
        after_width: u32,
        after_height: u32,
        after_layers: Vec<Layer>,
        after_selection: SelectionMask,
    },
}

/// A single user-visible entry in the History panel.
#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub label: String,
    pub action: HistoryAction,
    pub dirty_rect: PixelRect,
}

/// Default number of user-visible states retained per document.
///
/// CS6 keeps 20 by default; PhotoBear keeps 100 because entries are CoW tile diffs and
/// `Arc`-shared layer-tree snapshots, so deep history stays cheap for untouched tiles.
pub const DEFAULT_HISTORY_LIMIT: usize = 100;

/// Linear history stack with cursor-based undo, redo, and direct state jumping.
#[derive(Clone, Debug)]
pub struct HistoryStack {
    entries: Vec<HistoryEntry>,
    cursor: usize,
    max_entries: usize,
    /// Retained-memory ceiling; `usize::MAX` keeps every entry the count limit allows.
    max_bytes: usize,
    /// Estimated bytes retained by `entries`, counting each unique tile payload once.
    memory_bytes: usize,
    /// Live reference counts and byte sizes for tile payloads retained across entries.
    tile_refs: HashMap<usize, (usize, usize)>,
    /// Live reference counts for mask payloads retained across entries.
    mask_refs: HashMap<usize, usize>,
    /// Cursor position of the last save, for dirty-document prompts. `None` means the document
    /// has never been saved.
    save_point: Option<usize>,
    /// Monotonic content revision for autosave. Unlike the cursor, this keeps changing after
    /// the retained history depth is full and oldest entries start being dropped.
    revision: u64,
}

impl Default for HistoryStack {
    fn default() -> Self {
        Self::new(DEFAULT_HISTORY_LIMIT)
    }
}

impl HistoryStack {
    pub fn new(max_entries: usize) -> Self {
        Self {
            entries: Vec::new(),
            cursor: 0,
            max_entries: max_entries.max(1),
            max_bytes: usize::MAX,
            memory_bytes: 0,
            tile_refs: HashMap::new(),
            mask_refs: HashMap::new(),
            save_point: None,
            revision: 0,
        }
    }

    pub fn push(&mut self, entry: HistoryEntry) {
        if self.cursor < self.entries.len() {
            // Drop the redo branch through the ledger so its payload bytes stop counting.
            let discarded: Vec<HistoryEntry> = self.entries.drain(self.cursor..).collect();
            for entry in &discarded {
                self.release_entry(entry);
            }
            // A redo branch was discarded; a save point inside it can no longer be reached.
            if self.save_point.is_some_and(|saved| saved > self.cursor) {
                self.save_point = None;
            }
        }
        self.add_entry(&entry);
        self.entries.push(entry);
        self.cursor = self.entries.len();
        self.revision = self.revision.wrapping_add(1);
        self.trim_to_limits();
    }

    /// Records the current state as saved, clearing the document's modified flag.
    pub fn mark_saved(&mut self) {
        self.save_point = Some(self.cursor);
    }

    /// Whether the document differs from its last saved state. New documents start modified
    /// because they have never been written to disk.
    pub fn is_modified(&self) -> bool {
        self.save_point != Some(self.cursor)
    }

    /// Maximum number of states retained before the oldest one is dropped.
    #[inline]
    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    /// Retained-memory ceiling in bytes; `usize::MAX` means no byte cap.
    #[inline]
    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Estimated bytes retained by the history entries, counting shared tile payloads once.
    #[inline]
    pub fn memory_bytes(&self) -> usize {
        self.memory_bytes
    }

    /// Changes the retained depth. Older states above the limit are dropped immediately when
    /// the document sits at the newest state; otherwise the redo branch is kept until the next
    /// edit truncates it, so the cursor never points at a state that no longer exists.
    pub fn set_max_entries(&mut self, max_entries: usize) {
        self.max_entries = max_entries.max(1);
        self.trim_to_limits();
    }

    /// Changes the retained-memory ceiling. Older states are dropped immediately when the
    /// document sits at the newest state; a redo branch is kept intact until the next edit
    /// truncates it, matching the entry-count limit's behavior.
    pub fn set_max_bytes(&mut self, max_bytes: usize) {
        self.max_bytes = max_bytes;
        self.trim_to_limits();
    }

    fn trim_to_limits(&mut self) {
        if self.cursor < self.entries.len() {
            return;
        }
        self.trim_to_entry_limit();
        self.trim_to_byte_limit();
    }

    fn trim_to_entry_limit(&mut self) {
        if self.entries.len() <= self.max_entries {
            return;
        }
        let overflow = self.entries.len() - self.max_entries;
        let removed: Vec<HistoryEntry> = self.entries.drain(0..overflow).collect();
        for entry in &removed {
            self.release_entry(entry);
        }
        if let Some(saved) = self.save_point {
            self.save_point = if saved < overflow {
                None
            } else {
                Some(saved - overflow)
            };
        }
        self.cursor -= overflow;
    }

    /// Drops the oldest states until the byte estimate fits, always keeping the newest state.
    fn trim_to_byte_limit(&mut self) {
        while self.memory_bytes > self.max_bytes && self.entries.len() > 1 {
            let removed = self.entries.remove(0);
            self.release_entry(&removed);
            self.cursor -= 1;
            self.save_point = match self.save_point {
                Some(0) | None => None,
                Some(saved) => Some(saved - 1),
            };
        }
    }

    /// Adds one entry to the retained-memory ledger. `before` and `after` can share the same
    /// `Arc`, and later entries can share tiles with earlier ones, so each allocation is charged
    /// once through `tile_refs` / `mask_refs`.
    fn add_entry(&mut self, entry: &HistoryEntry) {
        self.memory_bytes = self.memory_bytes.saturating_add(Self::entry_bytes(entry));

        let mut tiles = HashMap::new();
        let mut masks = HashSet::new();
        Self::collect_pointers(&entry.action, &mut tiles, &mut masks);

        for (ptr, bytes) in tiles {
            let entry = self.tile_refs.entry(ptr).or_insert((0, bytes));
            if entry.0 == 0 {
                self.memory_bytes = self.memory_bytes.saturating_add(entry.1);
            }
            entry.0 += 1;
        }
        for ptr in masks {
            let count = self.mask_refs.entry(ptr).or_insert(0);
            if *count == 0 {
                self.memory_bytes = self.memory_bytes.saturating_add(MASK_TILE_BYTES);
            }
            *count += 1;
        }
    }

    /// Removes one entry from the ledger, freeing payload bytes only when the last reference goes.
    fn release_entry(&mut self, entry: &HistoryEntry) {
        self.memory_bytes = self.memory_bytes.saturating_sub(Self::entry_bytes(entry));

        let mut tiles = HashMap::new();
        let mut masks = HashSet::new();
        Self::collect_pointers(&entry.action, &mut tiles, &mut masks);

        for (ptr, _) in tiles {
            let freed = match self.tile_refs.get_mut(&ptr) {
                Some((count, bytes)) => {
                    *count = count.saturating_sub(1);
                    if *count == 0 { Some(*bytes) } else { None }
                }
                None => None,
            };
            if let Some(bytes) = freed {
                self.tile_refs.remove(&ptr);
                self.memory_bytes = self.memory_bytes.saturating_sub(bytes);
            }
        }
        for ptr in masks {
            let last = match self.mask_refs.get_mut(&ptr) {
                Some(count) => {
                    *count = count.saturating_sub(1);
                    *count == 0
                }
                None => false,
            };
            if last {
                self.mask_refs.remove(&ptr);
                self.memory_bytes = self.memory_bytes.saturating_sub(MASK_TILE_BYTES);
            }
        }
    }

    /// Approximate bytes for one entry, excluding tile payloads tracked by the ledger.
    fn entry_bytes(entry: &HistoryEntry) -> usize {
        let action = match &entry.action {
            HistoryAction::TileEdit(diff) => {
                size_of::<LayerTileDiff>()
                    + (diff.before.len() + diff.after.len())
                        * (size_of::<(TileCoord, Option<Arc<Tile>>)>() + ENTRY_HASH_OVERHEAD)
            }
            HistoryAction::MaskEdit(diff) => {
                size_of::<LayerMaskDiff>()
                    + (diff.before.len() + diff.after.len())
                        * (size_of::<(TileCoord, Option<Arc<MaskTile>>)>() + ENTRY_HASH_OVERHEAD)
            }
            HistoryAction::TreeSnapshot {
                before_layers,
                after_layers,
                ..
            } => Self::layers_bytes(before_layers) + Self::layers_bytes(after_layers),
            HistoryAction::SelectionChange { before, after } => {
                Self::selection_bytes(before) + Self::selection_bytes(after)
            }
            HistoryAction::DocumentResize {
                before_layers,
                before_selection,
                after_layers,
                after_selection,
                ..
            } => {
                Self::layers_bytes(before_layers)
                    + Self::layers_bytes(after_layers)
                    + Self::selection_bytes(before_selection)
                    + Self::selection_bytes(after_selection)
            }
        };
        size_of::<HistoryEntry>() + entry.label.capacity() + action
    }

    /// Approximate metadata bytes for a layer tree; tile payloads stay owned by the document.
    fn layers_bytes(layers: &[Layer]) -> usize {
        let mut total = std::mem::size_of_val(layers);
        for layer in layers {
            total += layer.name.capacity() + LAYER_METADATA_OVERHEAD;
            if let Some(mask) = &layer.mask {
                total += mask.tiles.len() * size_of::<(TileCoord, Arc<MaskTile>)>();
            }
            match &layer.kind {
                LayerKind::Group(group) => total += Self::layers_bytes(&group.children),
                LayerKind::Text(text) => {
                    total += text.text.capacity() + text.font_family.capacity();
                }
                LayerKind::Vector(_) => total += VECTOR_METADATA_OVERHEAD,
                _ => {}
            }
        }
        total
    }

    /// Approximate heap bytes of a selection mask: tile coverage plus its contour runs.
    fn selection_bytes(selection: &SelectionMask) -> usize {
        let bounds = selection.bounds();
        (bounds.w as usize)
            .saturating_mul(bounds.h as usize)
            .saturating_add(
                selection
                    .contour_runs()
                    .len()
                    .saturating_mul(size_of::<([i32; 2], [i32; 2])>()),
            )
    }

    /// Collects the unique `Arc` payload pointers an entry retains.
    fn collect_pointers(
        action: &HistoryAction,
        tiles: &mut HashMap<usize, usize>,
        masks: &mut HashSet<usize>,
    ) {
        match action {
            HistoryAction::TileEdit(diff) => {
                for tile in diff.before.values().chain(diff.after.values()).flatten() {
                    tiles.insert(Arc::as_ptr(tile) as usize, tile.memory_bytes());
                }
            }
            HistoryAction::MaskEdit(diff) => {
                for mask in diff.before.values().chain(diff.after.values()).flatten() {
                    masks.insert(Arc::as_ptr(mask) as usize);
                }
            }
            _ => {}
        }
    }

    #[inline]
    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    #[inline]
    pub fn can_redo(&self) -> bool {
        self.cursor < self.entries.len()
    }

    #[inline]
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// Number of currently applied entries (`0` = initial document state).
    #[inline]
    pub fn current_index(&self) -> usize {
        self.cursor
    }

    /// Monotonic content revision, suitable for deciding when an autosave is stale.
    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn step_undo(&mut self) -> Option<&HistoryEntry> {
        if self.cursor == 0 {
            return None;
        }
        self.cursor -= 1;
        self.revision = self.revision.wrapping_add(1);
        self.entries.get(self.cursor)
    }

    pub fn step_redo(&mut self) -> Option<&HistoryEntry> {
        if self.cursor >= self.entries.len() {
            return None;
        }
        let idx = self.cursor;
        self.cursor += 1;
        self.revision = self.revision.wrapping_add(1);
        self.entries.get(idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(label: String) -> HistoryEntry {
        HistoryEntry {
            label,
            action: HistoryAction::SelectionChange {
                before: SelectionMask::default(),
                after: SelectionMask::default(),
            },
            dirty_rect: PixelRect::EMPTY,
        }
    }

    #[test]
    fn default_depth_keeps_well_over_ten_states() {
        let mut stack = HistoryStack::default();
        assert!(stack.max_entries() >= 10);
        for i in 0..DEFAULT_HISTORY_LIMIT + 25 {
            stack.push(entry(format!("Step {i}")));
        }
        assert_eq!(stack.entries().len(), DEFAULT_HISTORY_LIMIT);
        assert_eq!(stack.current_index(), DEFAULT_HISTORY_LIMIT);
        assert_eq!(stack.entries()[0].label, "Step 25");
    }

    #[test]
    fn shrinking_depth_drops_oldest_states_and_keeps_cursor_valid() {
        let mut stack = HistoryStack::new(20);
        for i in 0..20 {
            stack.push(entry(format!("Step {i}")));
        }

        stack.set_max_entries(10);
        assert_eq!(stack.entries().len(), 10);
        assert_eq!(stack.current_index(), 10);
        assert_eq!(stack.entries()[0].label, "Step 10");
        assert_eq!(stack.entries()[9].label, "Step 19");

        for _ in 0..10 {
            assert!(stack.step_undo().is_some());
        }
        assert!(!stack.can_undo());
        assert_eq!(stack.current_index(), 0);
    }

    #[test]
    fn save_point_tracks_edits_undo_and_redo() {
        let mut stack = HistoryStack::new(20);
        assert!(stack.is_modified(), "a new document starts unsaved");

        stack.mark_saved();
        assert!(!stack.is_modified());

        for i in 0..12 {
            stack.push(entry(format!("Step {i}")));
        }
        assert!(stack.is_modified());
        stack.mark_saved();
        assert!(!stack.is_modified());

        for _ in 0..4 {
            assert!(stack.step_undo().is_some());
        }
        assert!(stack.is_modified());
        for _ in 0..4 {
            assert!(stack.step_redo().is_some());
        }
        assert!(!stack.is_modified());
    }

    #[test]
    fn revision_tracks_content_changes_but_not_save_marks() {
        let mut stack = HistoryStack::new(4);
        assert_eq!(stack.revision(), 0);

        stack.push(entry("Step".to_string()));
        assert_eq!(stack.revision(), 1);
        assert!(stack.step_undo().is_some());
        assert_eq!(stack.revision(), 2);
        assert!(stack.step_redo().is_some());
        assert_eq!(stack.revision(), 3);

        stack.mark_saved();
        stack.set_max_entries(2);
        assert_eq!(stack.revision(), 3);
    }

    #[test]
    fn trimming_history_keeps_or_drops_the_save_point_correctly() {
        let mut stack = HistoryStack::new(20);
        for i in 0..12 {
            stack.push(entry(format!("Step {i}")));
        }
        stack.mark_saved();
        stack.set_max_entries(8);
        assert_eq!(stack.entries().len(), 8);
        assert!(!stack.is_modified(), "save point shifts with the entries");

        let mut stack = HistoryStack::new(20);
        for i in 0..20 {
            stack.push(entry(format!("Step {i}")));
        }
        for _ in 0..18 {
            assert!(stack.step_undo().is_some());
        }
        stack.mark_saved();
        for _ in 0..18 {
            assert!(stack.step_redo().is_some());
        }
        stack.set_max_entries(10);
        assert_eq!(stack.entries().len(), 10);
        assert!(
            stack.is_modified(),
            "dropping the saved state makes the document modified"
        );
    }

    #[test]
    fn shrinking_depth_under_a_redo_branch_defers_until_the_next_push() {
        let mut stack = HistoryStack::new(20);
        for i in 0..20 {
            stack.push(entry(format!("Step {i}")));
        }
        for _ in 0..5 {
            assert!(stack.step_undo().is_some());
        }

        // The five redo states stay reachable until an edit truncates the branch.
        stack.set_max_entries(10);
        assert_eq!(stack.entries().len(), 20);
        assert_eq!(stack.current_index(), 15);

        stack.push(entry("New Step".to_string()));
        assert_eq!(stack.entries().len(), 10);
        assert_eq!(stack.current_index(), 10);
        assert_eq!(stack.entries()[9].label, "New Step");
    }

    fn tile_entry(label: &str, tile: Arc<Tile>) -> HistoryEntry {
        let coord = TileCoord::new(0, 0);
        HistoryEntry {
            label: label.to_string(),
            action: HistoryAction::TileEdit(LayerTileDiff {
                layer_id: LayerId(1),
                before: HashMap::from([(coord, Some(Arc::clone(&tile)))]),
                after: HashMap::from([(coord, Some(tile))]),
            }),
            dirty_rect: PixelRect::new(0, 0, 256, 256),
        }
    }

    #[test]
    fn tile_diff_bytes_count_shared_payloads_once() {
        let mut stack = HistoryStack::new(100);
        assert_eq!(stack.memory_bytes(), 0);
        assert_eq!(stack.max_bytes(), usize::MAX);

        let tile = Arc::new(Tile::new_transparent());
        stack.push(tile_entry("Brush", Arc::clone(&tile)));

        let unique = TILE_PIXELS * 4;
        assert!(stack.memory_bytes() >= unique);
        assert!(
            stack.memory_bytes() < unique * 2,
            "the same Arc in before and after is charged once"
        );
    }

    #[test]
    fn byte_cap_evicts_oldest_states_and_keeps_newest() {
        let mut stack = HistoryStack::new(100);
        stack.set_max_bytes(TILE_PIXELS * 4 + 64 * 1024);

        for i in 0..3 {
            stack.push(tile_entry(
                &format!("Step {i}"),
                Arc::new(Tile::new_transparent()),
            ));
        }

        assert_eq!(stack.entries().len(), 1);
        assert_eq!(stack.entries()[0].label, "Step 2");
        assert_eq!(stack.current_index(), 1);
        assert!(stack.can_undo());
        assert!(stack.memory_bytes() <= stack.max_bytes());
    }

    #[test]
    fn byte_cap_shifts_the_save_point_with_dropped_states() {
        let mut stack = HistoryStack::new(100);
        stack.push(tile_entry("One", Arc::new(Tile::new_transparent())));
        stack.push(tile_entry("Two", Arc::new(Tile::new_transparent())));
        stack.mark_saved();
        assert!(!stack.is_modified());

        stack.set_max_bytes(TILE_PIXELS * 4 + 64 * 1024);
        assert_eq!(stack.entries().len(), 1);
        assert_eq!(stack.current_index(), 1);
        assert!(
            !stack.is_modified(),
            "the retained newest state is the saved one"
        );
    }

    #[test]
    fn unlimited_default_keeps_every_entry() {
        let mut stack = HistoryStack::new(10);
        for i in 0..5 {
            stack.push(tile_entry(
                &format!("Step {i}"),
                Arc::new(Tile::new_transparent()),
            ));
        }
        assert_eq!(stack.entries().len(), 5);
        assert_eq!(stack.max_bytes(), usize::MAX);
        assert!(stack.memory_bytes() >= TILE_PIXELS * 4 * 5);
    }

    #[test]
    fn byte_cap_waits_for_the_newest_state_before_trimming() {
        let mut stack = HistoryStack::new(20);
        for i in 0..3 {
            stack.push(tile_entry(
                &format!("Step {i}"),
                Arc::new(Tile::new_transparent()),
            ));
        }
        assert!(stack.step_undo().is_some());
        assert!(stack.step_undo().is_some());
        assert_eq!(stack.current_index(), 1);

        stack.set_max_bytes(1);
        assert_eq!(
            stack.entries().len(),
            3,
            "redo states stay reachable until the next edit"
        );

        stack.push(tile_entry("New", Arc::new(Tile::new_transparent())));
        assert_eq!(stack.entries().len(), 1);
        assert_eq!(stack.entries()[0].label, "New");
    }

    #[test]
    fn count_trim_releases_tile_bytes_from_the_ledger() {
        let mut stack = HistoryStack::new(10);
        for i in 0..3 {
            stack.push(tile_entry(
                &format!("Step {i}"),
                Arc::new(Tile::new_transparent()),
            ));
        }
        assert!(stack.memory_bytes() >= TILE_PIXELS * 4 * 3);

        stack.set_max_entries(1);
        assert_eq!(stack.entries().len(), 1);
        assert!(stack.memory_bytes() < TILE_PIXELS * 4 * 2);
    }
}
