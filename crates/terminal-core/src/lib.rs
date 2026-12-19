//! Engine-neutral terminal types.
//!
//! Everything here is owned, immutable once built, and free of foreign
//! pointers, so frames can cross threads and reach the renderer without any
//! tie to the engine that produced them. Rows are shared through `Arc` so an
//! unchanged row costs nothing in the next frame.

pub mod family;
pub mod schemes;
mod schemes_data;

use std::fmt::Write as _;
use std::sync::Arc;

/// Terminal grid dimensions in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GridSize {
    pub cols: u16,
    pub rows: u16,
}

/// A 24-bit color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// A cell color as the terminal state describes it, before resolution
/// against the palette and defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Color {
    #[default]
    Default,
    Palette(u8),
    Rgb(Rgb),
}

/// Underline shapes (SGR 4 and 4:x).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// Text attribute bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Attrs(pub u8);

impl Attrs {
    pub const BOLD: u8 = 1 << 0;
    pub const ITALIC: u8 = 1 << 1;
    pub const FAINT: u8 = 1 << 2;
    pub const BLINK: u8 = 1 << 3;
    pub const INVERSE: u8 = 1 << 4;
    pub const INVISIBLE: u8 = 1 << 5;
    pub const STRIKETHROUGH: u8 = 1 << 6;
    pub const OVERLINE: u8 = 1 << 7;

    pub fn has(self, bit: u8) -> bool {
        self.0 & bit != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub underline_color: Color,
    pub attrs: Attrs,
    pub underline: Underline,
}

/// How a cell participates in the grid. The engine decides widths; the
/// renderer must never re-derive them from glyph advances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CellWidth {
    #[default]
    Narrow,
    /// First column of a two-column character.
    Wide,
    /// Second column of a wide character; draws nothing itself.
    SpacerTail,
    /// Placeholder at the end of a row when a wide character wrapped.
    SpacerHead,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Cell {
    /// The grapheme cluster in this cell; empty for blank and spacer cells.
    pub text: Box<str>,
    pub width: CellWidth,
    pub style: Style,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Row {
    pub cells: Box<[Cell]>,
}

impl Row {
    /// The row's text with trailing blanks removed; spacer cells contribute
    /// nothing, blank cells contribute a space.
    pub fn text(&self) -> String {
        let mut s = String::new();
        for cell in self.cells.iter() {
            match cell.width {
                CellWidth::SpacerTail | CellWidth::SpacerHead => {}
                _ if cell.text.is_empty() => s.push(' '),
                _ => s.push_str(&cell.text),
            }
        }
        s.truncate(s.trim_end_matches(' ').len());
        s
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CursorShape {
    #[default]
    Block,
    BlockHollow,
    Bar,
    Underline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Cursor {
    /// Visible and inside the viewport.
    pub visible: bool,
    pub x: u16,
    pub y: u16,
    pub shape: CursorShape,
    pub blinking: bool,
    /// Cursor sits on the tail of a wide character.
    pub on_wide_tail: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Colors {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Option<Rgb>,
    pub palette: Box<[Rgb; 256]>,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            foreground: Rgb::default(),
            background: Rgb::default(),
            cursor: None,
            palette: Box::new([Rgb::default(); 256]),
        }
    }
}

impl Colors {
    pub fn resolve(&self, color: Color, default: Rgb) -> Rgb {
        match color {
            Color::Default => default,
            Color::Palette(i) => self.palette[usize::from(i)],
            Color::Rgb(rgb) => rgb,
        }
    }
}

/// One immutable frame of a terminal's viewport.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSnapshot {
    /// Increases whenever the engine produced a changed frame.
    pub revision: u64,
    pub size: GridSize,
    pub rows: Vec<Arc<Row>>,
    pub cursor: Cursor,
    pub colors: Arc<Colors>,
    /// Indices of rows that changed since the previous revision; every row
    /// when the whole frame must be redrawn.
    pub damaged_rows: Vec<u16>,
    /// The application asked to hold presentation (synchronized output).
    pub render_hold: bool,
    /// Where the viewport is and what the application asked of the mouse:
    /// what a view needs to scroll and select locally.
    pub view: ViewState,
    /// Selected cells per viewport row, kept apart from the shared rows:
    /// selection is view state and never changes cell data.
    pub selection: Vec<SelectedCells>,
    /// Image placements in the viewport, in draw order within each layer.
    /// Shared with the previous frame while the placements are unchanged.
    pub images: Arc<[ImagePlacement]>,
}

/// Where an image is drawn relative to the cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageLayer {
    BelowBackground,
    BelowText,
    AboveText,
}

/// An image's decoded pixels, owned and shared across frames. `engine`,
/// `id`, and `generation` identify the contents: a new generation means
/// new pixels.
#[derive(Debug, PartialEq, Eq)]
pub struct ImagePixels {
    /// The engine instance the image belongs to, unique in the process:
    /// image ids and generations are only unique within one engine, and a
    /// replaced engine (a restored checkpoint) may reuse them.
    pub engine: u64,
    pub id: u32,
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    /// Straight (not premultiplied) RGBA, `width * height * 4` bytes. Empty
    /// from an engine told not to keep pixels in its frames.
    pub rgba: Box<[u8]>,
}

/// One placement of an image. Pixel values are in canonical cell pixels
/// ([`family::CANONICAL_CELL_PX`]); a view scales them to its cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePlacement {
    pub image: Arc<ImagePixels>,
    pub layer: ImageLayer,
    /// Order within the layer: lower draws first.
    pub z: i32,
    /// Top-left cell in the viewport; may be negative (partly off screen).
    pub col: i32,
    pub row: i32,
    /// Offset of the image inside the top-left cell.
    pub offset_x: u32,
    pub offset_y: u32,
    /// Size to draw at.
    pub width: u32,
    pub height: u32,
    /// The part of the image to draw, in image pixels.
    pub source_x: u32,
    pub source_y: u32,
    pub source_width: u32,
    pub source_height: u32,
}

/// Selected columns of one viewport row, both ends inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectedCells {
    pub row: u16,
    pub start: u16,
    pub end: u16,
}

/// Viewport position and input-relevant modes of a frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewState {
    /// Rows in history plus the active area.
    pub total_rows: u64,
    /// First row of the viewport, counted from the top of history.
    pub offset: u64,
    /// Rows in the viewport.
    pub len: u64,
    /// The application enabled a mouse tracking mode.
    pub mouse_tracking: bool,
    /// The alternate screen is active (it has no history).
    pub alt_screen: bool,
}

/// The terminal modes that decide how keys, mouse events, focus, and
/// pastes are encoded for the application. Mode numbers are DEC private
/// modes unless marked ANSI.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct InputModes {
    /// Application cursor keys (DECCKM, 1).
    pub cursor_keys: bool,
    /// Application keypad (DECNKM, 66).
    pub keypad_keys: bool,
    /// Mouse reporting: X10 (9), normal (1000), button-event (1002), and
    /// any-event (1003) tracking.
    pub mouse_x10: bool,
    pub mouse_normal: bool,
    pub mouse_button: bool,
    pub mouse_any: bool,
    /// Mouse report formats: UTF-8 (1005), SGR (1006), urxvt (1015), SGR
    /// pixels (1016).
    pub mouse_utf8: bool,
    pub mouse_sgr: bool,
    pub mouse_urxvt: bool,
    pub mouse_sgr_pixels: bool,
    /// The wheel sends arrow keys on the alternate screen (1007).
    pub mouse_alternate_scroll: bool,
    /// Focus in and out reports (1004).
    pub focus_events: bool,
    /// Bracketed paste (2004).
    pub bracketed_paste: bool,
    /// Paste events of the kitty keyboard protocol (5522).
    pub kitty_paste_events: bool,
    /// Keypad keys ignore application mode while Num Lock is on (1035).
    pub ignore_keypad_with_numlock: bool,
    /// Alt prefixes the key with ESC (1036), and sends ESC (1039).
    pub alt_esc_prefix: bool,
    pub alt_sends_escape: bool,
    /// Enter sends CR LF (LNM, ANSI 20).
    pub linefeed: bool,
    /// The keyboard is locked (KAM, ANSI 2).
    pub keyboard_locked: bool,
    /// The alternate screen is active.
    pub alt_screen: bool,
    /// The kitty keyboard protocol's flags in effect (0 when off).
    pub kitty_keyboard: u8,
}

/// The visible screen at a mirror's `sequence`, as one view on screen
/// frames needs it: the rows that differ from the previous frame it was
/// sent, or everything when `full`.
#[derive(Debug, Clone)]
pub struct ScreenFrame {
    /// Counts the subscription's frames from 1.
    pub number: u64,
    pub full: bool,
    pub sequence: u64,
    pub size: GridSize,
    /// Where the screen is in the pane's history: `view.offset` numbers
    /// row 0 the way decorations number lines.
    pub view: ViewState,
    /// Changed rows by screen row.
    pub rows: Vec<(u16, Arc<Row>)>,
    pub cursor: Cursor,
    pub modes: InputModes,
    /// When full, or when it changed.
    pub title: Option<String>,
    pub colors: Option<Arc<Colors>>,
    pub images: Option<Arc<[ImagePlacement]>>,
    /// Pixels of placed images the view has not been sent yet.
    pub pixels: Vec<Arc<ImagePixels>>,
    pub render_hold: bool,
}

impl ScreenFrame {
    /// A full frame of `frame`: every row and every part.
    pub fn full(
        frame: &FrameSnapshot,
        modes: InputModes,
        title: Option<String>,
        number: u64,
        sequence: u64,
    ) -> ScreenFrame {
        let mut pixels: Vec<Arc<ImagePixels>> = Vec::new();
        for p in frame.images.iter() {
            if !pixels.iter().any(|q| Arc::ptr_eq(q, &p.image)) {
                pixels.push(Arc::clone(&p.image));
            }
        }
        ScreenFrame {
            number,
            full: true,
            sequence,
            size: frame.size,
            view: frame.view,
            rows: (0u16..).zip(frame.rows.iter().map(Arc::clone)).collect(),
            cursor: frame.cursor,
            modes,
            title,
            colors: Some(Arc::clone(&frame.colors)),
            images: Some(Arc::clone(&frame.images)),
            pixels,
            render_hold: frame.render_hold,
        }
    }
}

impl InputModes {
    /// The application asked for mouse reports, in any tracking mode.
    pub fn mouse_tracking(&self) -> bool {
        self.mouse_x10 || self.mouse_normal || self.mouse_button || self.mouse_any
    }
}

impl ViewState {
    /// Rows between the viewport's bottom and the active area's bottom;
    /// zero when following new output.
    pub fn rows_back(&self) -> u64 {
        self.total_rows.saturating_sub(self.offset + self.len)
    }
}

impl FrameSnapshot {
    /// Deterministic plain-text dump for fixtures and diagnostics: one line
    /// per row, then the cursor.
    pub fn text_dump(&self) -> String {
        let mut out = String::new();
        for row in &self.rows {
            out.push_str(&row.text());
            out.push('\n');
        }
        let c = &self.cursor;
        let _ = writeln!(
            out,
            "-- {}x{} cursor {},{} {:?}{}",
            self.size.cols,
            self.size.rows,
            c.x,
            c.y,
            c.shape,
            if c.visible { "" } else { " hidden" }
        );
        out
    }

    /// Like [`Self::text_dump`], with one line per styled run so fixtures can
    /// pin colors and attributes. Unstyled cells are not listed.
    pub fn style_dump(&self) -> String {
        let mut out = self.text_dump();
        for (y, row) in self.rows.iter().enumerate() {
            let mut x = 0usize;
            while x < row.cells.len() {
                let style = row.cells[x].style;
                let start = x;
                while x < row.cells.len() && row.cells[x].style == style {
                    x += 1;
                }
                if style != Style::default() {
                    let _ = writeln!(out, "style {y}:{start}..{x} {style:?}");
                }
            }
        }
        out
    }
}

/// Origin of bytes that should be written back toward the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplySource {
    /// Generated by the terminal engine in answer to a query.
    Protocol,
}

/// Side effects observed while ingesting bytes, copied out of the engine.
/// Nothing here has been acted on; the caller applies its own policy.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Effects {
    pub bells: u32,
    /// Latest title, when it changed during this ingestion.
    pub title: Option<String>,
    /// Latest working directory report, when it changed.
    pub pwd: Option<String>,
    /// Synchronized-output transitions in order (`true` = hold begins).
    pub render_hold: Vec<bool>,
    /// Engine-generated replies. Empty unless reply capture was enabled.
    pub replies: Vec<(ReplySource, Vec<u8>)>,
    /// Text the program wrote to the system clipboard (OSC 52), in order.
    /// Empty unless clipboard capture was enabled.
    pub clipboard: Vec<Vec<u8>>,
    /// Clipboard writes refused: too large, another destination, or a
    /// request to clear.
    pub clipboard_refused: u32,
    /// Steps of commands the shell reported through shell integration
    /// (OSC 133), in order.
    pub commands: Vec<CommandMark>,
}

/// One step of a command, as the shell reports it through shell
/// integration (OSC 133). Shells differ in which steps they send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandMark {
    PromptStart,
    InputStart,
    /// The command starts running; `command` is its command line when the
    /// shell sent one.
    OutputStart {
        command: Option<String>,
    },
    /// The command finished; `exit_code` when the shell reported it.
    End {
        exit_code: Option<i32>,
    },
}

impl Effects {
    pub fn is_empty(&self) -> bool {
        *self == Effects::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(text: &str, width: CellWidth) -> Cell {
        Cell {
            text: text.into(),
            width,
            style: Style::default(),
        }
    }

    #[test]
    fn row_text_skips_spacers_and_trims() {
        let row = Row {
            cells: vec![
                cell("a", CellWidth::Narrow),
                cell("", CellWidth::Narrow),
                cell("世", CellWidth::Wide),
                cell("", CellWidth::SpacerTail),
                cell("", CellWidth::Narrow),
            ]
            .into(),
        };
        assert_eq!(row.text(), "a 世");
    }

    #[test]
    fn colors_resolve_palette_and_defaults() {
        let mut colors = Colors::default();
        colors.palette[1] = Rgb { r: 1, g: 2, b: 3 };
        let fallback = Rgb { r: 9, g: 9, b: 9 };
        assert_eq!(
            colors.resolve(Color::Palette(1), fallback),
            Rgb { r: 1, g: 2, b: 3 }
        );
        assert_eq!(colors.resolve(Color::Default, fallback), fallback);
    }
}
