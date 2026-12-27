//! The spreadsheet pane: `.xlsx`, `.csv` and `.tsv` in a grid drawn only where it shows.
//! Reading, editing and writing back live in [`beep_controller::sheets`]; a CSV too large to hold
//! stays on its machine and arrives page by page as it scrolls into view.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use beep_controller::sheets::csv::{PAGE_SIZE, PageCache, is_csv_name};
use beep_controller::sheets::{
    Cell, CellKind, Hit, MAX_EDITABLE_BYTES, MAX_VIEWABLE_BYTES, Pos, SEARCH_LIMIT, Workbook,
    cell_ref, col_letters, parse_tsv, to_tsv,
};
use beep_controller::{ControllerHandle, CsvOp, CsvReply};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle,
    Focusable as _, Global, InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, Render,
    ScrollEvent, SharedString, Size, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, actions, canvas, div, point, px, size,
};

use crate::icons::{self, UiGlyph, format_bytes_compact};
use crate::theme::{BeepPalette, RADIUS_XS, mono_font, sans_font};

const ROW_HEIGHT: f64 = 24.0;
const COL_WIDTH: f32 = 96.0;
const ROW_HEAD_WIDTH: f32 = 52.0;
/// The most cells a copy takes to the clipboard.
const MAX_COPY_CELLS: usize = 200_000;
const CONTEXT: &str = "BeepSheet";

actions!(
    beep_sheet,
    [
        NextCell,
        PreviousCell,
        Cancel,
        SaveSheet,
        FindCells,
        Undo,
        Redo,
        CopyCells,
        CutCells,
        PasteCells
    ]
);

struct KeysBound;

#[cfg(target_os = "macos")]
macro_rules! chord {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}

#[cfg(not(target_os = "macos"))]
macro_rules! chord {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}

impl Global for KeysBound {}

/// Binds the grid's keys once. The `> Input` ones take them from a focused field too.
fn bind_keys(cx: &mut App) {
    if cx.has_global::<KeysBound>() {
        return;
    }
    cx.set_global(KeysBound);
    for context in [CONTEXT, "BeepSheet > Input"] {
        cx.bind_keys([
            KeyBinding::new("tab", NextCell, Some(context)),
            KeyBinding::new("shift-tab", PreviousCell, Some(context)),
            KeyBinding::new("escape", Cancel, Some(context)),
            KeyBinding::new(chord!("s"), SaveSheet, Some(context)),
            KeyBinding::new(chord!("f"), FindCells, Some(context)),
        ]);
    }
    cx.bind_keys([
        KeyBinding::new(chord!("z"), Undo, Some(CONTEXT)),
        KeyBinding::new(chord!("shift-z"), Redo, Some(CONTEXT)),
        KeyBinding::new(chord!("y"), Redo, Some(CONTEXT)),
        KeyBinding::new(chord!("c"), CopyCells, Some(CONTEXT)),
        KeyBinding::new(chord!("x"), CutCells, Some(CONTEXT)),
        KeyBinding::new(chord!("v"), PasteCells, Some(CONTEXT)),
    ]);
}

const TABLE_HEADER: &str = "That is the header of a table, which only Excel can rename.";

/// What stands for a line end and a tab in a field, which holds one line.
const LINE_END: char = '\u{21b5}';
const TAB: char = '\u{21e5}';

fn to_field(raw: &str) -> String {
    raw.replace("\r\n", "\n")
        .replace(['\n', '\r'], &LINE_END.to_string())
        .replace('\t', &TAB.to_string())
}

/// What `value` of a field means in a cell that held `was`, with the line ends that one had.
fn from_field(value: &str, was: &str) -> String {
    let line_end = if was.contains("\r\n") { "\r\n" } else { "\n" };
    value.replace(LINE_END, line_end).replace(TAB, "\t")
}

/// Where a spreadsheet is read from and written to.
#[derive(Debug, Clone)]
pub struct SheetSource {
    /// The machine the session is on.
    pub machine: String,
    pub path: PathBuf,
    /// The work folder and the file's place in it, as writes are addressed.
    pub root: String,
    pub rel: String,
    /// The file is on this computer's own disk.
    pub local: bool,
}

impl SheetSource {
    fn name(&self) -> String {
        self.path.file_name().map_or_else(
            || "Spreadsheet".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    fn io_machine(&self) -> String {
        if self.local {
            "local".to_owned()
        } else {
            self.machine.clone()
        }
    }
}

struct Book {
    workbook: Arc<Workbook>,
    /// The file as read, to tell whether it changed underneath.
    baseline: Arc<[u8]>,
    active: usize,
}

struct Paged {
    delimiter: u8,
    rows: u64,
    cols: usize,
    size: u64,
    cache: PageCache,
    pending: HashSet<u64>,
    /// Pages that would not load, not asked for again until a reload.
    failed: HashSet<u64>,
}

enum Content {
    Loading,
    Failed(String),
    Book(Book),
    Paged(Paged),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Cell,
    Formula,
}

#[derive(Debug, Clone)]
struct Editing {
    field: Field,
    sheet: usize,
    pos: Pos,
    /// What the field was given to start from. Leaving it so changes nothing.
    initial: Option<String>,
}

#[derive(Default)]
struct Find {
    case_sensitive: bool,
    hits: Vec<Hit>,
    index: usize,
    more: bool,
    /// Where a paged search goes on from.
    next_row: u64,
    searching: bool,
    ran: bool,
    error: Option<String>,
    seq: u64,
}

#[derive(Default)]
struct ScrollState {
    x: f64,
    y: f64,
    content: (f64, f64),
    viewport: Bounds<Pixels>,
}

impl ScrollState {
    fn viewport_size(&self) -> (f64, f64) {
        (
            f64::from(f32::from(self.viewport.size.width)),
            f64::from(f32::from(self.viewport.size.height)),
        )
    }

    fn clamp(&mut self) {
        let (width, height) = self.viewport_size();
        self.x = self.x.min(self.content.0 - width).max(0.0);
        self.y = self.y.min(self.content.1 - height).max(0.0);
    }
}

/// The grid's scroll position, shared with its scrollbars.
#[derive(Clone, Default)]
struct GridScroll(Rc<RefCell<ScrollState>>);

impl ScrollbarHandle for GridScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().viewport
    }

    fn offset(&self) -> Point<Pixels> {
        let state = self.0.borrow();
        point(px(-state.x as f32), px(-state.y as f32))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let mut state = self.0.borrow_mut();
        state.x = f64::from(-f32::from(offset.x));
        state.y = f64::from(-f32::from(offset.y));
        state.clamp();
    }

    fn content_size(&self) -> Size<Pixels> {
        let content = self.0.borrow().content;
        size(px(content.0 as f32), px(content.1 as f32))
    }
}

pub struct SheetView {
    controller: ControllerHandle,
    source: SheetSource,
    focus: FocusHandle,
    content: Content,
    /// The cell the keys act on, and the other corner of the selected block.
    selected: Pos,
    anchor: Pos,
    editing: Option<Editing>,
    find: Option<Find>,
    saving: bool,
    conflict: bool,
    confirm_discard: bool,
    note: Option<String>,
    scroll: GridScroll,
    /// Bumped by each load, so a late reply for an earlier one is dropped.
    load: u64,
    cell_input: Entity<InputState>,
    formula_input: Entity<InputState>,
    find_input: Entity<InputState>,
    _subscriptions: [Subscription; 3],
}

impl SheetView {
    pub fn new(
        controller: ControllerHandle,
        source: SheetSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        bind_keys(cx);
        let cell_input = cx.new(|cx| InputState::new(window, cx));
        let formula_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Type a value or =formula"));
        let find_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search cells"));
        let subscriptions = [
            cx.subscribe_in(
                &cell_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    this.on_field_event(Field::Cell, event, window, cx);
                },
            ),
            cx.subscribe_in(
                &formula_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    this.on_field_event(Field::Formula, event, window, cx);
                },
            ),
            cx.subscribe_in(
                &find_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    this.on_find_event(event, window, cx);
                },
            ),
        ];
        let mut this = Self {
            controller,
            source,
            focus: cx.focus_handle(),
            content: Content::Loading,
            selected: (0, 0),
            anchor: (0, 0),
            editing: None,
            find: None,
            saving: false,
            conflict: false,
            confirm_discard: false,
            note: None,
            scroll: GridScroll::default(),
            load: 0,
            cell_input,
            formula_input,
            find_input,
            _subscriptions: subscriptions,
        };
        this.load(cx);
        this
    }

    /// Whether this view already shows that file.
    pub fn shows(&self, source: &SheetSource) -> bool {
        self.source.machine == source.machine && self.source.path == source.path
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// Whether the keys are in the grid. Its fields say for themselves that they take text.
    pub fn has_focus(&self, window: &Window) -> bool {
        // A tab off screen can still hold the window's focus handle.
        self.focus.is_focused(window) && self.focus.is_rendered(window)
    }

    /// Whether closing now would lose something typed.
    pub fn unsaved(&self, cx: &App) -> bool {
        let typed = self.editing.as_ref().is_some_and(|edit| {
            self.pending(edit, cx)
                .is_some_and(|value| value != self.raw_at(edit.sheet, edit.pos))
        });
        self.saving || typed || self.book().is_some_and(|book| book.workbook.is_dirty())
    }

    /// What a field would put into its cell.
    fn pending(&self, edit: &Editing, cx: &App) -> Option<String> {
        let value = self.field_value(edit.field, cx);
        (edit.initial.as_ref() != Some(&value))
            .then(|| from_field(&value, &self.raw_at(edit.sheet, edit.pos)))
    }

    fn book(&self) -> Option<&Book> {
        match &self.content {
            Content::Book(book) => Some(book),
            _ => None,
        }
    }

    fn active_sheet(&self) -> usize {
        self.book().map_or(0, |book| book.active)
    }

    fn writable(&self) -> bool {
        self.book().is_some_and(|book| {
            !self.source.rel.is_empty()
                && !self.source.root.is_empty()
                && !book.workbook.is_lossy()
                && book.baseline.len() as u64 <= MAX_EDITABLE_BYTES
        })
    }

    /// Cells are locked while a save runs, which writes them as they were when it started.
    fn editable(&self) -> bool {
        self.writable() && !self.saving
    }

    fn dims(&self) -> (usize, usize) {
        match &self.content {
            Content::Book(book) => {
                let sheet = &book.workbook.sheets[book.active];
                (sheet.rows, sheet.cols)
            }
            Content::Paged(paged) => (
                usize::try_from(paged.rows).unwrap_or(usize::MAX).max(1),
                paged.cols.max(1),
            ),
            Content::Loading | Content::Failed(_) => (0, 0),
        }
    }

    fn cell(&self, sheet: usize, pos: Pos) -> Option<Cell> {
        match &self.content {
            Content::Book(book) => book.workbook.sheets.get(sheet)?.cells.get(&pos).cloned(),
            Content::Paged(paged) => paged
                .cache
                .row(pos.0 as u64)?
                .get(pos.1)
                .filter(|value| !value.is_empty())
                .map(|value| Cell::from_raw(value, None)),
            Content::Loading | Content::Failed(_) => None,
        }
    }

    fn raw_at(&self, sheet: usize, pos: Pos) -> String {
        self.cell(sheet, pos)
            .map(|cell| cell.raw)
            .unwrap_or_default()
    }

    fn width_of(&self, col: usize) -> f32 {
        self.book()
            .and_then(|book| book.workbook.sheets[book.active].col_widths.get(&col))
            .copied()
            .unwrap_or(COL_WIDTH)
    }

    fn col_left(&self, col: usize) -> f64 {
        let extra: f64 = self.book().map_or(0.0, |book| {
            book.workbook.sheets[book.active]
                .col_widths
                .range(..col)
                .map(|(_, &width)| f64::from(width - COL_WIDTH))
                .sum()
        });
        col as f64 * f64::from(COL_WIDTH) + extra
    }

    // ----- loading -----

    fn load(&mut self, cx: &mut Context<Self>) {
        self.load += 1;
        let load = self.load;
        self.editing = None;
        self.conflict = false;
        self.confirm_discard = false;
        self.find = None;
        let controller = self.controller.clone();
        let source = self.source.clone();
        let opened = cx.background_spawn(async move { open(controller, source).await });
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            let _ = this.update(cx, |this, cx| {
                if this.load != load {
                    return;
                }
                this.content = match opened {
                    Ok(content) => content,
                    Err(error) => Content::Failed(format!("{error:#}")),
                };
                if let Content::Book(book) = &mut this.content {
                    let last = book.workbook.sheets.len() - 1;
                    book.active = book.active.min(last);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks for the pages of a large file that hold `rows` and are not here.
    fn request_pages(&mut self, first: usize, last: usize, cx: &mut Context<Self>) {
        let load = self.load;
        let source = &self.source;
        let Content::Paged(paged) = &mut self.content else {
            return;
        };
        for page in first as u64 / PAGE_SIZE..=last as u64 / PAGE_SIZE {
            paged.cache.touch(page * PAGE_SIZE);
            if page * PAGE_SIZE >= paged.rows
                || paged.cache.has(page)
                || paged.failed.contains(&page)
                || !paged.pending.insert(page)
            {
                continue;
            }
            let reply = self.controller.query_csv(
                source.machine.clone(),
                source.root.clone(),
                source.rel.clone(),
                CsvOp::Rows {
                    delimiter: Some(paged.delimiter),
                    start: page * PAGE_SIZE,
                    count: PAGE_SIZE as u32,
                },
            );
            cx.spawn(async move |this, cx| {
                let reply = reply.await;
                let _ = this.update(cx, |this, cx| {
                    let Content::Paged(paged) = &mut this.content else {
                        return;
                    };
                    if this.load != load {
                        return;
                    }
                    paged.pending.remove(&page);
                    match reply {
                        Ok(Ok(CsvReply::Rows { rows, .. })) => paged.cache.insert(page, rows),
                        Ok(Err(error)) => {
                            paged.failed.insert(page);
                            this.note = Some(format!("{error:#}"));
                        }
                        _ => _ = paged.failed.insert(page),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    // ----- editing -----

    fn field(&self, field: Field) -> &Entity<InputState> {
        match field {
            Field::Cell => &self.cell_input,
            Field::Formula => &self.formula_input,
        }
    }

    fn field_value(&self, field: Field, cx: &App) -> String {
        self.field(field).read(cx).value().to_string()
    }

    fn apply(&mut self, sheet: usize, updates: Vec<(Pos, String)>, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let header = updates
            .iter()
            .any(|(pos, raw)| self.is_header(sheet, *pos) && *raw != self.raw_at(sheet, *pos));
        if let Content::Book(book) = &mut self.content
            && Arc::get_mut(&mut book.workbook)
                .is_some_and(|workbook| workbook.apply(sheet, updates))
        {
            self.note = None;
            self.confirm_discard = false;
        }
        if header {
            self.note = Some(TABLE_HEADER.to_owned());
        }
        cx.notify();
    }

    fn is_header(&self, sheet: usize, pos: Pos) -> bool {
        self.book()
            .and_then(|book| book.workbook.sheets.get(sheet))
            .is_some_and(|sheet| sheet.is_table_header(pos))
    }

    /// Puts what a field holds into its cell.
    fn commit(&mut self, cx: &mut Context<Self>) {
        if let Some(edit) = self.editing.take()
            && let Some(value) = self.pending(&edit, cx)
        {
            self.apply(edit.sheet, vec![(edit.pos, value)], cx);
        }
    }

    fn start_edit(&mut self, value: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        self.commit(cx);
        let sheet = self.active_sheet();
        if self.is_header(sheet, self.selected) {
            self.note = Some(TABLE_HEADER.to_owned());
            cx.notify();
            return;
        }
        let typed = value.is_some();
        let value = value.unwrap_or_else(|| self.raw_at(sheet, self.selected));
        self.anchor = self.selected;
        self.cell_input.update(cx, |input, cx| {
            input.set_value(to_field(&value), window, cx);
            input.focus(window, cx);
        });
        self.editing = Some(Editing {
            field: Field::Cell,
            sheet,
            pos: self.selected,
            initial: (!typed).then(|| self.field_value(Field::Cell, cx)),
        });
        cx.notify();
    }

    fn on_field_event(
        &mut self,
        field: Field,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self
            .editing
            .as_ref()
            .is_some_and(|edit| edit.field == field);
        match event {
            InputEvent::PressEnter { .. } if active => {
                self.commit(cx);
                if field == Field::Cell {
                    self.step(1, 0, false, cx);
                }
                self.focus.focus(window, cx);
            }
            InputEvent::Focus | InputEvent::Change
                if field == Field::Formula
                    && !active
                    && self.editable()
                    && self.formula_input.focus_handle(cx).is_focused(window) =>
            {
                self.commit(cx);
                self.editing = Some(Editing {
                    field,
                    sheet: self.active_sheet(),
                    pos: self.selected,
                    initial: matches!(event, InputEvent::Focus)
                        .then(|| self.field_value(field, cx)),
                });
            }
            InputEvent::Blur if active => self.commit(cx),
            _ => {}
        }
        cx.notify();
    }

    fn select(&mut self, pos: Pos, extend: bool, cx: &mut Context<Self>) {
        let (rows, cols) = self.dims();
        self.commit(cx);
        self.selected = (
            pos.0.min(rows.saturating_sub(1)),
            pos.1.min(cols.saturating_sub(1)),
        );
        if !extend {
            self.anchor = self.selected;
        }
        cx.notify();
    }

    fn step(&mut self, rows: isize, cols: isize, extend: bool, cx: &mut Context<Self>) {
        let pos = (
            self.selected.0.saturating_add_signed(rows),
            self.selected.1.saturating_add_signed(cols),
        );
        self.select(pos, extend, cx);
        self.reveal(self.selected);
    }

    /// Scrolls just far enough to show `pos`.
    fn reveal(&mut self, pos: Pos) {
        let left = self.col_left(pos.1);
        let width = f64::from(self.width_of(pos.1));
        let top = pos.0 as f64 * ROW_HEIGHT;
        let mut scroll = self.scroll.0.borrow_mut();
        let (view_width, view_height) = scroll.viewport_size();
        scroll.x = scroll.x.max(left + width - view_width).min(left);
        scroll.y = scroll.y.max(top + ROW_HEIGHT - view_height).min(top);
    }

    /// The selected block: its first and last cell.
    fn block(&self) -> (Pos, Pos) {
        let (a, b) = (self.anchor, self.selected);
        ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)))
    }

    fn block_cells(&self) -> usize {
        let (first, last) = self.block();
        (last.0 - first.0 + 1).saturating_mul(last.1 - first.1 + 1)
    }

    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        if self.block_cells() > MAX_COPY_CELLS {
            self.note = Some("That selection is too large to copy.".to_owned());
            cx.notify();
            return false;
        }
        let (first, last) = self.block();
        if let Content::Paged(paged) = &self.content
            && (first.0..=last.0).any(|row| paged.cache.row(row as u64).is_none())
        {
            self.note = Some("Scroll through those rows before copying them.".to_owned());
            cx.notify();
            return false;
        }
        let sheet = self.active_sheet();
        let values: Vec<Vec<String>> = (first.0..=last.0)
            .map(|row| {
                (first.1..=last.1)
                    .map(|col| self.raw_at(sheet, (row, col)))
                    .collect()
            })
            .collect();
        let rows: Vec<Vec<&str>> = values
            .iter()
            .map(|row| row.iter().map(String::as_str).collect())
            .collect();
        cx.write_to_clipboard(ClipboardItem::new_string(to_tsv(&rows)));
        true
    }

    fn clear_block(&mut self, cx: &mut Context<Self>) {
        let (first, last) = self.block();
        let Some(book) = self.book() else {
            return;
        };
        // Only cells that hold something: a selection can span far more than the file.
        let updates = book.workbook.sheets[book.active]
            .cells
            .range((first.0, 0)..=(last.0, usize::MAX))
            .filter(|((_, col), _)| (first.1..=last.1).contains(col))
            .map(|(&pos, _)| (pos, String::new()))
            .collect();
        self.apply(book.active, updates, cx);
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let (first, _) = self.block();
        let mut updates = Vec::new();
        let mut last = first;
        for (row, values) in parse_tsv(&text).into_iter().enumerate() {
            for (col, value) in values.into_iter().enumerate() {
                let pos = (first.0 + row, first.1 + col);
                last = (last.0.max(pos.0), last.1.max(pos.1));
                updates.push((pos, value));
            }
        }
        self.apply(self.active_sheet(), updates, cx);
        self.anchor = first;
        let (rows, cols) = self.dims();
        self.selected = (
            last.0.min(rows.saturating_sub(1)),
            last.1.min(cols.saturating_sub(1)),
        );
    }

    fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        self.editing = None;
        let Content::Book(book) = &mut self.content else {
            return;
        };
        let Some(workbook) = Arc::get_mut(&mut book.workbook) else {
            return;
        };
        let at = if redo {
            workbook.redo()
        } else {
            workbook.undo()
        };
        if let Some(hit) = at {
            book.active = hit.sheet;
            self.selected = hit.pos;
            self.anchor = hit.pos;
            self.note = None;
            self.reveal(hit.pos);
        }
        cx.notify();
    }

    fn add(&mut self, row: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        self.commit(cx);
        let Content::Book(book) = &mut self.content else {
            return;
        };
        let Some(workbook) = Arc::get_mut(&mut book.workbook) else {
            return;
        };
        let sheet = &mut workbook.sheets[book.active];
        let pos = if row {
            sheet.rows += 1;
            (sheet.rows - 1, 0)
        } else {
            sheet.cols += 1;
            (0, sheet.cols - 1)
        };
        // The new size is not in the scrollbar's measure until the next frame.
        {
            let mut scroll = self.scroll.0.borrow_mut();
            scroll.content.0 += f64::from(COL_WIDTH);
            scroll.content.1 += ROW_HEIGHT;
        }
        self.select(pos, false, cx);
        self.reveal(pos);
        self.focus.focus(window, cx);
    }

    fn choose_sheet(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        if let Content::Book(book) = &mut self.content {
            book.active = index;
        }
        self.selected = (0, 0);
        self.anchor = (0, 0);
        let mut scroll = self.scroll.0.borrow_mut();
        (scroll.x, scroll.y) = (0.0, 0.0);
        drop(scroll);
        self.focus.focus(window, cx);
        cx.notify();
    }

    // ----- saving -----

    fn save(&mut self, overwrite: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            // The field goes away with the edit: the keys go back to the grid.
            self.commit(cx);
            self.focus.focus(window, cx);
        }
        let editable = self.editable();
        let Some(book) = self.book() else {
            return;
        };
        if !editable || !book.workbook.is_dirty() {
            return;
        }
        let (workbook, baseline) = (book.workbook.clone(), book.baseline.clone());
        let controller = self.controller.clone();
        let source = self.source.clone();
        let load = self.load;
        self.saving = true;
        self.note = Some(format!("Saving {}…", source.name()));
        let saved = cx.background_spawn(async move {
            write(controller, source, workbook, baseline, overwrite).await
        });
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                if this.load != load {
                    return;
                }
                let name = this.source.name();
                match saved {
                    Ok(Saved::Changed) => {
                        this.conflict = true;
                        this.note = Some(format!("{name} changed since you opened it."));
                    }
                    Ok(Saved::Unknown(error)) => {
                        this.conflict = true;
                        this.note =
                            Some(format!("Not saved. {name} could not be checked: {error}"));
                    }
                    Ok(Saved::Done(mut workbook, baseline)) => {
                        if let Content::Book(book) = &mut this.content {
                            // Rows and columns added blank stay on screen.
                            for (sheet, was) in
                                workbook.sheets.iter_mut().zip(&book.workbook.sheets)
                            {
                                sheet.rows = sheet.rows.max(was.rows);
                                sheet.cols = sheet.cols.max(was.cols);
                            }
                            book.workbook = Arc::from(workbook);
                            book.baseline = baseline;
                        }
                        this.conflict = false;
                        this.note = Some(format!("Saved {name}"));
                    }
                    Err(error) => this.note = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Reads the file again, as when it is opened again, unless that would lose edits.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.unsaved(cx) {
            self.note = None;
            self.load(cx);
        }
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The field being typed in goes away with the load: the keys go back to the grid.
        self.focus.focus(window, cx);
        self.note = Some(format!("Reloaded {}", self.source.name()));
        self.load(cx);
        cx.notify();
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.confirm_discard, true) {
            self.reload(window, cx);
        }
        cx.notify();
    }

    // ----- search -----

    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        self.find.get_or_insert_default();
        self.find_input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn on_find_event(&mut self, event: &InputEvent, _: &mut Window, cx: &mut Context<Self>) {
        let paged = matches!(self.content, Content::Paged(_));
        match event {
            InputEvent::Change if paged => {
                // A large file is searched on Enter, not at each letter.
                if let Some(find) = &mut self.find {
                    *find = Find {
                        case_sensitive: find.case_sensitive,
                        seq: find.seq + 1,
                        ..Find::default()
                    };
                }
                cx.notify();
            }
            InputEvent::Change => self.search(false, cx),
            InputEvent::PressEnter { shift, .. } => {
                let ran = self
                    .find
                    .as_ref()
                    .is_some_and(|find| find.ran && !find.hits.is_empty());
                if ran {
                    self.step_hit(if *shift { -1 } else { 1 }, cx);
                } else {
                    self.search(false, cx);
                }
            }
            _ => {}
        }
    }

    /// Searches for what the field holds; `more` goes on from where a large file's last
    /// reply stopped.
    fn search(&mut self, more: bool, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).value().to_string();
        let Some(find) = &mut self.find else {
            return;
        };
        find.seq += 1;
        find.error = None;
        if query.is_empty() {
            *find = Find {
                case_sensitive: find.case_sensitive,
                seq: find.seq,
                ..Find::default()
            };
            cx.notify();
            return;
        }

        match &self.content {
            Content::Book(book) => {
                (find.hits, find.more) = book.workbook.search(&query, find.case_sensitive);
                find.index = 0;
                find.ran = true;
                self.show_hit(cx);
            }
            Content::Paged(paged) => {
                let seq = find.seq;
                find.searching = true;
                let reply = self.controller.query_csv(
                    self.source.machine.clone(),
                    self.source.root.clone(),
                    self.source.rel.clone(),
                    CsvOp::Search {
                        delimiter: Some(paged.delimiter),
                        query,
                        start_row: if more { find.next_row } else { 0 },
                        limit: SEARCH_LIMIT as u32,
                        case_sensitive: find.case_sensitive,
                    },
                );
                cx.spawn(async move |this, cx| {
                    let reply = reply.await;
                    let _ = this.update(cx, |this, cx| {
                        let Some(find) = this.find.as_mut().filter(|find| find.seq == seq) else {
                            return;
                        };
                        find.searching = false;
                        match reply {
                            Ok(Ok(CsvReply::Search {
                                hits,
                                has_more,
                                next_row,
                            })) => {
                                let had = if more { find.hits.len() } else { 0 };
                                find.hits.truncate(had);
                                find.hits.extend(hits.into_iter().filter_map(|hit| {
                                    Some(Hit {
                                        sheet: 0,
                                        pos: (usize::try_from(hit.row).ok()?, hit.col as usize),
                                    })
                                }));
                                find.index = had.min(find.hits.len().saturating_sub(1));
                                find.more = has_more;
                                find.next_row = next_row;
                                find.ran = true;
                                this.show_hit(cx);
                            }
                            Ok(Err(error)) => find.error = Some(format!("{error:#}")),
                            _ => find.error = Some("The search did not finish.".to_owned()),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Content::Loading | Content::Failed(_) => {}
        }
        cx.notify();
    }

    fn step_hit(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        if find.hits.is_empty() {
            return;
        }
        let count = find.hits.len() as isize;
        find.index = (find.index as isize + by).rem_euclid(count) as usize;
        self.show_hit(cx);
    }

    fn show_hit(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self
            .find
            .as_ref()
            .and_then(|find| find.hits.get(find.index).cloned())
        else {
            return;
        };
        if let Content::Book(book) = &mut self.content {
            book.active = hit.sheet;
        }
        self.select(hit.pos, false, cx);
        // Centred, where it can be.
        {
            let mut scroll = self.scroll.0.borrow_mut();
            let height = scroll.viewport_size().1;
            scroll.y = (hit.pos.0 as f64 * ROW_HEIGHT - height / 2.0).max(0.0);
        }
        self.reveal(hit.pos);
    }

    // ----- keys and mouse -----

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        if modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        let page = (self.scroll.0.borrow().viewport_size().1 / ROW_HEIGHT) as isize;
        let extend = modifiers.shift;
        match key.key.as_str() {
            "up" => self.step(-1, 0, extend, cx),
            "down" => self.step(1, 0, extend, cx),
            "left" => self.step(0, -1, extend, cx),
            "right" => self.step(0, 1, extend, cx),
            "pageup" => self.step(-page, 0, extend, cx),
            "pagedown" => self.step(page, 0, extend, cx),
            "home" => self.step(0, -(self.selected.1 as isize), extend, cx),
            "end" => self.step(0, self.dims().1 as isize, extend, cx),
            "enter" | "f2" => self.start_edit(None, window, cx),
            "backspace" | "delete" => self.clear_block(cx),
            _ => match &key.key_char {
                Some(text) if !text.chars().any(char::is_control) => {
                    self.start_edit(Some(text.clone()), window, cx);
                }
                _ => return,
            },
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn on_cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        } else if self.find.is_some() {
            self.close_find(window, cx);
        } else {
            cx.propagate();
        }
    }

    fn tab(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        self.step(0, by, false, cx);
        self.focus.focus(window, cx);
    }

    fn on_cell_down(
        &mut self,
        pos: Pos,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A press inside the cell being typed in belongs to its field.
        if self
            .editing
            .as_ref()
            .is_some_and(|edit| edit.field == Field::Cell && edit.pos == pos)
        {
            return;
        }
        self.select(pos, event.modifiers.shift, cx);
        self.focus.focus(window, cx);
        window.prevent_default();
        if event.click_count == 2 {
            self.start_edit(None, window, cx);
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(ROW_HEIGHT as f32));
        let (mut dx, mut dy) = (f32::from(delta.x), f32::from(delta.y));
        if event.modifiers.shift && dx == 0.0 {
            (dx, dy) = (dy, 0.0);
        }
        let mut scroll = self.scroll.0.borrow_mut();
        scroll.x -= f64::from(dx);
        scroll.y -= f64::from(dy);
        scroll.clamp();
        drop(scroll);
        // A page that would not load is asked for again.
        if let Content::Paged(paged) = &mut self.content {
            paged.failed.clear();
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The formula bar follows the selected cell, and what is typed into it.
    fn sync_formula(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = match &self.editing {
            Some(edit) if edit.field == Field::Formula => return,
            Some(edit) => self.field_value(edit.field, cx),
            None => to_field(&self.raw_at(self.active_sheet(), self.selected)),
        };
        if self.field_value(Field::Formula, cx) != value {
            self.formula_input
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    // ----- drawing -----

    fn button(
        &self,
        id: &'static str,
        content: impl IntoElement,
        palette: &BeepPalette,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let hover = palette.hover;
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(22.))
            .min_w(px(22.))
            .px(px(7.))
            .rounded(px(RADIUS_XS))
            .cursor_pointer()
            .font_family(sans_font())
            .text_size(px(12.))
            .text_color(palette.muted)
            .hover(move |style| style.bg(hover))
            .child(content)
    }

    fn render_formula_bar(&self, palette: &BeepPalette, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = bar_row(palette)
            .border_b_1()
            .child(
                div()
                    .w(px(64.))
                    .flex_none()
                    .font_family(mono_font())
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(cell_ref(self.selected)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(mono_font())
                    .text_size(px(12.))
                    .child(
                        Input::new(&self.formula_input)
                            .appearance(false)
                            .xsmall()
                            .disabled(!self.editable()),
                    ),
            )
            .child(
                self.button(
                    "sheet-find",
                    icons::render_glyph(UiGlyph::Search, 13.0, palette.muted),
                    palette,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.find.is_some() {
                        this.close_find(window, cx);
                    } else {
                        this.open_find(window, cx);
                    }
                })),
            );
        if self.writable() {
            bar = bar
                .child(
                    self.button("sheet-add-row", "+ Row", palette)
                        .on_click(cx.listener(|this, _, window, cx| this.add(true, window, cx))),
                )
                .child(
                    self.button("sheet-add-col", "+ Col", palette)
                        .on_click(cx.listener(|this, _, window, cx| this.add(false, window, cx))),
                );
        }
        bar.into_any_element()
    }

    fn render_find(
        &self,
        find: &Find,
        palette: &BeepPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = if let Some(error) = &find.error {
            error.clone()
        } else if find.searching {
            "Scanning…".to_owned()
        } else if !find.hits.is_empty() {
            let more = if find.more { "+" } else { "" };
            format!("{} / {}{more}", find.index + 1, find.hits.len())
        } else if find.ran {
            "0 matches".to_owned()
        } else if matches!(self.content, Content::Paged(_)) {
            "Press Enter to search the file".to_owned()
        } else {
            String::new()
        };

        let mut case = self.button("sheet-find-case", "Aa", palette);
        if find.case_sensitive {
            case = case.bg(palette.bg_selected).text_color(palette.fg);
        }
        let mut bar = bar_row(palette)
            .border_b_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.))
                    .child(Input::new(&self.find_input).appearance(false).xsmall()),
            )
            .child(case.on_click(cx.listener(|this, _, _, cx| {
                if let Some(find) = &mut this.find {
                    find.case_sensitive = !find.case_sensitive;
                }
                this.search(false, cx);
            })))
            .child(
                div()
                    .flex_none()
                    .font_family(mono_font())
                    .text_size(px(11.))
                    .text_color(palette.dim)
                    .child(count),
            )
            .child(
                self.button(
                    "sheet-find-prev",
                    icons::render_glyph(UiGlyph::ChevronUp, 10.0, palette.muted),
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| this.step_hit(-1, cx))),
            )
            .child(
                self.button(
                    "sheet-find-next",
                    icons::render_glyph(UiGlyph::ChevronDown, 10.0, palette.muted),
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| this.step_hit(1, cx))),
            );
        if find.more && matches!(self.content, Content::Paged(_)) {
            bar = bar.child(
                self.button("sheet-find-more", "More", palette)
                    .on_click(cx.listener(|this, _, _, cx| this.search(true, cx))),
            );
        }
        bar.child(
            self.button(
                "sheet-find-close",
                icons::render_glyph(UiGlyph::Close, 11.0, palette.muted),
                palette,
            )
            .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
        )
        .into_any_element()
    }

    fn render_grid(&mut self, palette: &BeepPalette, cx: &mut Context<Self>) -> AnyElement {
        let (rows, cols) = self.dims();
        let content = (self.col_left(cols), rows as f64 * ROW_HEIGHT);
        let (scroll_x, scroll_y, view_width, view_height) = {
            let mut scroll = self.scroll.0.borrow_mut();
            scroll.content = content;
            scroll.clamp();
            let (width, height) = scroll.viewport_size();
            (scroll.x, scroll.y, width, height)
        };
        let first_row = (scroll_y / ROW_HEIGHT) as usize;
        let end_row = (((scroll_y + view_height) / ROW_HEIGHT).ceil() as usize).min(rows);
        self.request_pages(first_row, end_row.max(first_row + 1) - 1, cx);

        // The columns on screen, each with its left edge and width in the view.
        let mut columns = Vec::new();
        let mut left = 0.0;
        for col in 0..cols {
            let width = f64::from(self.width_of(col));
            if left >= scroll_x + view_width {
                break;
            }
            if left + width > scroll_x {
                columns.push((col, (left - scroll_x) as f32, width as f32));
            }
            left += width;
        }

        let sheet = self.active_sheet();
        let (first, last) = self.block();
        let hit = self
            .find
            .as_ref()
            .and_then(|find| find.hits.get(find.index))
            .filter(|hit| hit.sheet == sheet || matches!(self.content, Content::Paged(_)))
            .map(|hit| hit.pos);
        let head = |selected: bool| {
            let cell = div()
                .absolute()
                .flex()
                .items_center()
                .justify_center()
                .border_r_1()
                .border_b_1()
                .border_color(palette.border)
                .bg(palette.bg_surface)
                .font_family(sans_font())
                .text_size(px(11.))
                .text_color(palette.dim);
            if selected {
                cell.bg(palette.bg_elevated)
                    .text_color(palette.fg)
                    .border_color(palette.border_strong)
            } else {
                cell
            }
        };

        let mut body = div()
            .absolute()
            .left(px(ROW_HEAD_WIDTH))
            .top(px(ROW_HEIGHT as f32))
            .right_0()
            .bottom_0()
            .overflow_hidden();
        let mut row_heads = div()
            .absolute()
            .left_0()
            .top(px(ROW_HEIGHT as f32))
            .bottom_0()
            .w(px(ROW_HEAD_WIDTH))
            .overflow_hidden();

        for row in first_row..end_row {
            let top = (row as f64 * ROW_HEIGHT - scroll_y) as f32;
            let loading = matches!(&self.content, Content::Paged(paged) if paged.cache.row(row as u64).is_none());
            row_heads = row_heads.child(
                head((first.0..=last.0).contains(&row))
                    .left_0()
                    .top(px(top))
                    .w(px(ROW_HEAD_WIDTH))
                    .h(px(ROW_HEIGHT as f32))
                    .child((row + 1).to_string()),
            );
            for &(col, left, width) in &columns {
                let pos = (row, col);
                let editing = self.editing.as_ref().is_some_and(|edit| {
                    edit.field == Field::Cell && edit.pos == pos && edit.sheet == sheet
                });
                let mut cell_box = div()
                    .id(SharedString::from(format!("sheet-cell-{row}-{col}")))
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(width))
                    .h(px(ROW_HEIGHT as f32))
                    .flex()
                    .items_center()
                    .px(px(6.))
                    .overflow_hidden()
                    .border_r_1()
                    .border_b_1()
                    .border_color(palette.border)
                    .font_family(mono_font())
                    .text_size(px(12.))
                    .text_color(palette.fg);

                let in_block =
                    (first.0..=last.0).contains(&row) && (first.1..=last.1).contains(&col);
                if hit == Some(pos) {
                    cell_box = cell_box.bg(palette.hot.opacity(0.25));
                } else if in_block && first != last {
                    cell_box = cell_box.bg(palette.bg_selected);
                }

                let value = self.cell(sheet, pos);
                if let Some(value) = &value {
                    if matches!(value.kind, CellKind::Number | CellKind::Date) {
                        cell_box = cell_box.justify_end();
                    }
                    if value.kind == CellKind::Error {
                        cell_box = cell_box.text_color(palette.err);
                    }
                }
                if self
                    .book()
                    .is_some_and(|book| book.workbook.sheets[sheet].dirty.contains_key(&pos))
                {
                    cell_box = cell_box.child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(px(2.))
                            .bg(palette.warn),
                    );
                }
                let cell_box = if editing {
                    cell_box.px(px(0.)).child(
                        Input::new(&self.cell_input)
                            .appearance(false)
                            .xsmall()
                            .w_full(),
                    )
                } else {
                    let text = match value {
                        Some(value) => value.display.replace(['\r', '\n'], " "),
                        None if loading && col == 0 => "…".to_owned(),
                        None => String::new(),
                    };
                    cell_box.child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(text),
                    )
                };

                body = body.child(
                    cell_box
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event, window, cx| {
                                this.on_cell_down(pos, event, window, cx);
                            }),
                        )
                        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                            if event.pressed_button == Some(MouseButton::Left)
                                && this.editing.is_none()
                                && this.selected != pos
                            {
                                this.select(pos, true, cx);
                            }
                        })),
                );
                if pos == self.selected {
                    body = body.child(
                        div()
                            .absolute()
                            .left(px(left - 1.))
                            .top(px(top - 1.))
                            .w(px(width + 1.))
                            .h(px(ROW_HEIGHT as f32 + 1.))
                            .border_1()
                            .border_color(palette.accent),
                    );
                }
            }
        }

        let mut col_heads = div()
            .absolute()
            .left(px(ROW_HEAD_WIDTH))
            .top_0()
            .right_0()
            .h(px(ROW_HEIGHT as f32))
            .overflow_hidden();
        for &(col, left, width) in &columns {
            col_heads = col_heads.child(
                head((first.1..=last.1).contains(&col))
                    .left(px(left))
                    .top_0()
                    .w(px(width))
                    .h(px(ROW_HEIGHT as f32))
                    .child(col_letters(col)),
            );
        }

        let measured = self.scroll.clone();
        let view = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, _| {
                let mut scroll = measured.0.borrow_mut();
                if scroll.viewport != bounds {
                    scroll.viewport = bounds;
                    let view = view.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, (), _, _| {},
        )
        .size_full();

        let inset = || {
            div()
                .absolute()
                .left(px(ROW_HEAD_WIDTH))
                .top(px(ROW_HEIGHT as f32))
                .right_0()
                .bottom_0()
        };
        div()
            .id("sheet-grid")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(inset().child(measure))
            .child(body)
            .child(col_heads)
            .child(row_heads)
            .child(
                head(false)
                    .left_0()
                    .top_0()
                    .w(px(ROW_HEAD_WIDTH))
                    .h(px(ROW_HEIGHT as f32)),
            )
            .child(inset().child(Scrollbar::new(&self.scroll)))
            .into_any_element()
    }

    fn render_tabs(&self, palette: &BeepPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let book = self.book()?;
        if book.workbook.sheets.len() < 2 {
            return None;
        }
        let mut tabs = div()
            .id("sheet-tabs")
            .flex()
            .flex_none()
            .gap(px(2.))
            .px(px(8.))
            .py(px(4.))
            .overflow_x_scroll()
            .border_t_1()
            .border_color(palette.border);
        for (index, sheet) in book.workbook.sheets.iter().enumerate() {
            let mut tab = div()
                .id(SharedString::from(format!("sheet-tab-{index}")))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .h(px(22.))
                .px(px(10.))
                .rounded(px(RADIUS_XS))
                .cursor_pointer()
                .font_family(sans_font())
                .text_size(px(12.))
                .text_color(palette.muted)
                .child(sheet.name.clone());
            if index == book.active {
                tab = tab.bg(palette.bg_selected).text_color(palette.fg);
            }
            if !sheet.dirty.is_empty() {
                tab = tab.child(div().size(px(5.)).rounded_full().bg(palette.warn));
            }
            tabs = tabs.child(tab.on_click(
                cx.listener(move |this, _, window, cx| this.choose_sheet(index, window, cx)),
            ));
        }
        Some(tabs.into_any_element())
    }

    fn meta(&self) -> String {
        let (size, dirty, lock) = match &self.content {
            Content::Book(book) => {
                let size = book.baseline.len() as u64;
                let lock = if self.writable() {
                    ""
                } else if book.workbook.is_lossy() {
                    " · read-only (not UTF-8)"
                } else if size > MAX_EDITABLE_BYTES {
                    " · read-only (over 3 MB)"
                } else {
                    " · read-only (outside workspace)"
                };
                (size, book.workbook.is_dirty(), lock)
            }
            Content::Paged(paged) => (paged.size, false, " · read-only (paged)"),
            Content::Loading | Content::Failed(_) => return String::new(),
        };
        let (rows, cols) = self.dims();
        let name = if self.source.rel.is_empty() {
            self.source.name()
        } else {
            self.source.rel.clone()
        };
        let edited = if dirty { " · edited" } else { "" };
        format!(
            "{name} · {rows}×{cols} · {}{edited}{lock}",
            format_bytes_compact(size)
        )
    }

    fn render_footer(&self, palette: &BeepPalette, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = bar_row(palette).border_t_1().child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_family(mono_font())
                .text_size(px(11.))
                .text_color(palette.dim)
                .child(self.note.clone().unwrap_or_else(|| self.meta())),
        );
        if !self.writable() {
            return bar.into_any_element();
        }
        let dirty = self.unsaved(cx);
        let primary = |button: gpui_kit::Stateful<gpui_kit::Div>, on: bool| {
            if on {
                button.bg(palette.accent).text_color(palette.on_accent)
            } else {
                button.border_1().border_color(palette.border).opacity(0.5)
            }
        };
        if self.conflict {
            bar = bar
                .child(
                    self.button("sheet-reload", "Reload", palette)
                        .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))),
                )
                .child(
                    primary(
                        self.button("sheet-overwrite", "Overwrite", palette),
                        !self.saving,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.save(true, window, cx))),
                );
        } else {
            if dirty && !self.saving {
                let label = if self.confirm_discard {
                    "Discard edits?"
                } else {
                    "Discard"
                };
                bar = bar.child(
                    self.button("sheet-discard", label, palette)
                        .on_click(cx.listener(|this, _, window, cx| this.discard(window, cx))),
                );
            }
            bar = bar.child(
                primary(
                    self.button("sheet-save", "Save", palette),
                    dirty && !self.saving,
                )
                .on_click(cx.listener(|this, _, window, cx| this.save(false, window, cx))),
            );
        }
        bar.into_any_element()
    }
}

fn bar_row(palette: &BeepPalette) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .min_h(px(32.))
        .px(px(8.))
        .border_color(palette.border)
}

impl Render for SheetView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette.sheet)
            .text_color(palette.fg);
        let message = match &self.content {
            Content::Loading => Some((format!("Opening {}…", self.source.name()), palette.dim)),
            Content::Failed(error) => Some((error.clone(), palette.err)),
            Content::Book(_) | Content::Paged(_) => None,
        };
        if let Some((message, color)) = message {
            return root
                .items_center()
                .justify_center()
                .px(px(24.))
                .font_family(sans_font())
                .text_size(px(12.5))
                .text_color(color)
                .child(message);
        }

        self.sync_formula(window, cx);
        let grid = self.render_grid(&palette, cx);
        let formula = self.render_formula_bar(&palette, cx);
        let find = self
            .find
            .as_ref()
            .map(|find| self.render_find(find, &palette, cx));
        let tabs = self.render_tabs(&palette, cx);
        let footer = self.render_footer(&palette, cx);

        root.key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &NextCell, window, cx| this.tab(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousCell, window, cx| this.tab(-1, window, cx)))
            .on_action(cx.listener(Self::on_cancel))
            .on_action(cx.listener(|this, _: &SaveSheet, window, cx| this.save(false, window, cx)))
            .on_action(cx.listener(|this, _: &FindCells, window, cx| this.open_find(window, cx)))
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.history(false, cx)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.history(true, cx)))
            .on_action(cx.listener(|this, _: &CopyCells, _, cx| _ = this.copy(cx)))
            .on_action(cx.listener(|this, _: &CutCells, _, cx| {
                if this.editable() && this.copy(cx) {
                    this.clear_block(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PasteCells, _, cx| this.paste(cx)))
            .child(formula)
            .children(find)
            .child(grid)
            .children(tabs)
            .child(footer)
    }
}

/// Reads the file, or only its size and first rows when it is a large CSV.
async fn open(controller: ControllerHandle, source: SheetSource) -> Result<Content> {
    let name = source.name();
    let csv = is_csv_name(&name);
    let mut refused = None;

    if csv && !source.rel.is_empty() {
        let meta = controller
            .query_csv(
                source.machine.clone(),
                source.root.clone(),
                source.rel.clone(),
                CsvOp::Meta {
                    delimiter: None,
                    preview_rows: PAGE_SIZE as u32,
                },
            )
            .await;
        refused = match &meta {
            Ok(Err(error)) => Some(format!("{error:#}")),
            _ => None,
        };
        if let Ok(Ok(CsvReply::Meta {
            size,
            total_rows,
            cols,
            delimiter,
            rows,
            ..
        })) = meta
            && size > MAX_EDITABLE_BYTES
        {
            let mut cache = PageCache::default();
            cache.insert(0, rows);
            return Ok(Content::Paged(Paged {
                delimiter,
                rows: total_rows,
                cols: cols as usize,
                size,
                cache,
                pending: HashSet::new(),
                failed: HashSet::new(),
            }));
        }
    }
    if source.local {
        let size = std::fs::metadata(&source.path)
            .with_context(|| format!("Could not open {name}"))?
            .len();
        check_size(size)?;
        if csv && size > MAX_EDITABLE_BYTES {
            let reason = refused.unwrap_or_else(|| "it is outside the work folder".to_owned());
            bail!("{name} is over 3 MB and cannot be read page by page: {reason}");
        }
    }

    let bytes = read(&controller, &source).await?;
    check_size(bytes.len() as u64)?;
    let baseline: Arc<[u8]> = bytes.as_slice().into();
    let workbook = Workbook::open(&name, bytes)?;
    Ok(Content::Book(Book {
        workbook: Arc::new(workbook),
        baseline,
        active: 0,
    }))
}

fn check_size(size: u64) -> Result<()> {
    if size > MAX_VIEWABLE_BYTES {
        bail!(
            "This file is {}, over the 20 MB preview limit.",
            format_bytes_compact(size)
        );
    }
    Ok(())
}

async fn read(controller: &ControllerHandle, source: &SheetSource) -> Result<Vec<u8>> {
    if source.local {
        return Ok(std::fs::read(&source.path)?);
    }
    controller
        .read_remote_file(
            source.machine.clone(),
            source.path.to_string_lossy().into_owned(),
        )
        .await
}

enum Saved {
    /// The file on disk is no longer the one that was read.
    Changed,
    /// The file could not be read, so nobody knows whether it changed.
    Unknown(String),
    Done(Box<Workbook>, Arc<[u8]>),
}

async fn write(
    controller: ControllerHandle,
    source: SheetSource,
    workbook: Arc<Workbook>,
    baseline: Arc<[u8]>,
    overwrite: bool,
) -> Result<Saved> {
    if !overwrite {
        match read(&controller, &source).await {
            Ok(current) if *current != *baseline => return Ok(Saved::Changed),
            Ok(_) => {}
            Err(error) => return Ok(Saved::Unknown(format!("{error:#}"))),
        }
    }
    let bytes = workbook.save()?;
    if bytes.len() as u64 > MAX_EDITABLE_BYTES {
        bail!("The saved file would be over the 3 MB edit limit.");
    }
    let saved: Arc<[u8]> = bytes.as_slice().into();
    let reread = Workbook::open(&source.name(), bytes.clone())?;
    controller
        .save_file_bytes(source.io_machine(), source.root, source.rel, bytes)
        .await
        .context("The save was cancelled")??;
    Ok(Saved::Done(Box::new(reread), saved))
}

#[cfg(test)]
mod tests {
    use super::{from_field, to_field};

    #[test]
    fn a_field_keeps_line_ends_and_tabs() {
        for raw in ["Line 1\nLine 2", "Line 1\r\nLine 2\tend", "plain"] {
            assert_eq!(from_field(&to_field(raw), raw), raw);
        }
        let edited = to_field("a\r\nb").replace('b', "c");
        assert_eq!(from_field(&edited, "a\r\nb"), "a\r\nc");
    }
}
