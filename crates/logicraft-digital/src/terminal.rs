pub use logicraft_circuit::terminal::*;

#[derive(Clone, Copy)]
pub struct Cell {
    pub byte: u8,
    pub fg: u8,
    pub bg: u8,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            byte: b' ',
            fg: 7,
            bg: 0,
        }
    }
}

#[derive(Clone)]
enum Sequence {
    Ground,
    Escape,
    Charset,
    Csi {
        args: [u16; 16],
        index: usize,
        private: bool,
    },
}

#[derive(Clone)]
pub struct Screen {
    pub columns: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    pub row: usize,
    pub column: usize,
    pub cursor: bool,
    style: Cell,
    reverse: bool,
    line_drawing: bool,
    wrap: bool,
    pending_wrap: bool,
    scroll: (usize, usize),
    saved: (usize, usize, Cell, bool, bool),
    sequence: Sequence,
}

impl Screen {
    pub fn new(settings: TerminalSettings) -> Self {
        let columns = usize::from(settings.columns);
        let rows = usize::from(settings.rows);
        Self {
            columns,
            rows,
            cells: vec![Cell::default(); columns * rows],
            row: 0,
            column: 0,
            cursor: true,
            style: Cell::default(),
            reverse: false,
            line_drawing: false,
            wrap: true,
            pending_wrap: false,
            scroll: (0, rows - 1),
            saved: (0, 0, Cell::default(), false, false),
            sequence: Sequence::Ground,
        }
    }

    fn blank(&self) -> Cell {
        let mut cell = self.style;
        if self.reverse {
            std::mem::swap(&mut cell.fg, &mut cell.bg);
        }
        cell.byte = b' ';
        cell
    }

    fn linefeed(&mut self, reverse: bool) {
        let (first, last) = self.scroll;
        let edge = if reverse { first } else { last };
        if self.row == edge {
            let blank = self.blank();
            let rows = &mut self.cells[first * self.columns..(last + 1) * self.columns];
            let tail = rows.len() - self.columns;
            if reverse {
                rows.copy_within(..tail, self.columns);
                rows[..self.columns].fill(blank);
            } else {
                rows.copy_within(self.columns.., 0);
                rows[tail..].fill(blank);
            }
        } else if reverse {
            self.row = self.row.saturating_sub(1);
        } else {
            self.row = (self.row + 1).min(self.rows - 1);
        }
        self.pending_wrap = false;
    }

    fn save(&mut self) {
        self.saved = (
            self.row,
            self.column,
            self.style,
            self.reverse,
            self.line_drawing,
        );
    }

    fn restore(&mut self) {
        (
            self.row,
            self.column,
            self.style,
            self.reverse,
            self.line_drawing,
        ) = self.saved;
    }

    pub fn put(&mut self, byte: u8) -> Option<&'static [u8]> {
        if byte == 0x1b {
            self.sequence = Sequence::Escape;
            return None;
        }
        if matches!(byte, 0x18 | 0x1a) {
            self.sequence = Sequence::Ground;
            return None;
        }
        match byte {
            b'\r' => {
                self.column = 0;
                self.pending_wrap = false;
                return None;
            }
            b'\n' | 11 | 12 => {
                self.linefeed(false);
                return None;
            }
            8 => {
                self.column = self.column.saturating_sub(1);
                self.pending_wrap = false;
                return None;
            }
            b'\t' => {
                self.column = ((self.column / 8 + 1) * 8).min(self.columns - 1);
                return None;
            }
            0..=31 | 127 => return None,
            _ => {}
        }
        match std::mem::replace(&mut self.sequence, Sequence::Ground) {
            Sequence::Escape => match byte {
                b'[' => {
                    self.sequence = Sequence::Csi {
                        args: [0; 16],
                        index: 0,
                        private: false,
                    }
                }
                b'(' | b')' => self.sequence = Sequence::Charset,
                b'7' => self.save(),
                b'8' => self.restore(),
                b'D' => self.linefeed(false),
                b'M' => self.linefeed(true),
                b'E' => {
                    self.column = 0;
                    self.linefeed(false);
                }
                b'Z' => return Some(b"\x1b[?1;0c"),
                b'c' => {
                    *self = Self::new(TerminalSettings {
                        columns: self.columns as u8,
                        rows: self.rows as u8,
                        ..Default::default()
                    })
                }
                _ => {}
            },
            Sequence::Charset => self.line_drawing = byte == b'0',
            Sequence::Csi {
                mut args,
                mut index,
                mut private,
            } => {
                match byte {
                    b'0'..=b'9' => {
                        args[index] = args[index]
                            .saturating_mul(10)
                            .saturating_add(u16::from(byte - b'0'))
                    }
                    b';' => index = (index + 1).min(args.len() - 1),
                    b'?' => private = true,
                    0x40..=0x7e => return self.csi(byte, &args[..=index], private),
                    _ => return None,
                }
                self.sequence = Sequence::Csi {
                    args,
                    index,
                    private,
                };
            }
            Sequence::Ground => {
                if self.pending_wrap {
                    self.column = 0;
                    self.linefeed(false);
                }
                let mut cell = self.blank();
                cell.byte = if self.line_drawing && (b'j'..=b'x').contains(&byte) {
                    byte | 128
                } else {
                    byte
                };
                self.cells[self.row * self.columns + self.column] = cell;
                if self.column + 1 == self.columns {
                    self.pending_wrap = self.wrap;
                } else {
                    self.column += 1;
                }
            }
        }
        None
    }

    fn csi(&mut self, op: u8, args: &[u16], private: bool) -> Option<&'static [u8]> {
        let count = usize::from(args[0].max(1));
        let position = |i| usize::from(args.get(i).copied().unwrap_or(1).max(1) - 1);
        let blank = self.blank();
        let at = self.row * self.columns + self.column;
        if private {
            if matches!(op, b'h' | b'l') {
                for arg in args {
                    match arg {
                        7 => self.wrap = op == b'h',
                        25 => self.cursor = op == b'h',
                        _ => {}
                    }
                }
            }
            return None;
        }
        if op != b'm' {
            self.pending_wrap = false;
        }
        match op {
            b'A' => self.row = self.row.saturating_sub(count),
            b'B' => self.row = (self.row + count).min(self.rows - 1),
            b'C' => self.column = (self.column + count).min(self.columns - 1),
            b'D' => self.column = self.column.saturating_sub(count),
            b'G' => self.column = position(0).min(self.columns - 1),
            b'H' | b'f' => {
                self.row = position(0).min(self.rows - 1);
                self.column = position(1).min(self.columns - 1);
            }
            b'J' => match args[0] {
                0 => self.cells[at..].fill(blank),
                1 => self.cells[..=at].fill(blank),
                2 | 3 => self.cells.fill(blank),
                _ => {}
            },
            b'K' => {
                let first = self.row * self.columns;
                let end = first + self.columns;
                match args[0] {
                    0 => self.cells[at..end].fill(blank),
                    1 => self.cells[first..=at].fill(blank),
                    2 => self.cells[first..end].fill(blank),
                    _ => {}
                }
            }
            b'r' => {
                let (start, end) = (
                    position(0),
                    args.get(1)
                        .filter(|&&end| end != 0)
                        .map_or(self.rows - 1, |&end| {
                            usize::from(end - 1).min(self.rows - 1)
                        }),
                );
                if start < end {
                    self.scroll = (start, end);
                    self.row = 0;
                    self.column = 0;
                }
            }
            b'm' => {
                let mut args = args.iter().copied();
                while let Some(arg) = args.next() {
                    match arg {
                        0 => {
                            self.style = Cell::default();
                            self.reverse = false;
                        }
                        1 => {
                            if self.style.fg < 8 {
                                self.style.fg += 8;
                            }
                        }
                        22 => self.style.fg %= 8,
                        7 => self.reverse = true,
                        27 => self.reverse = false,
                        30..=37 => self.style.fg = arg as u8 - 30,
                        40..=47 => self.style.bg = arg as u8 - 40,
                        90..=97 => self.style.fg = arg as u8 - 82,
                        100..=107 => self.style.bg = arg as u8 - 92,
                        39 => self.style.fg = 7,
                        49 => self.style.bg = 0,
                        38 | 48 => match args.next() {
                            Some(5) => {
                                if let Some(color) = args.next() {
                                    if arg == 38 {
                                        self.style.fg = color.min(255) as u8;
                                    } else {
                                        self.style.bg = color.min(255) as u8;
                                    }
                                }
                            }
                            Some(2) => {
                                let _ = args.nth(2);
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
            b's' => self.save(),
            b'u' => self.restore(),
            b'c' => return Some(b"\x1b[?1;0c"),
            b'n' if args[0] == 5 => return Some(b"\x1b[0n"),
            _ => {}
        }
        None
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TelnetStatus {
    #[default]
    Off,
    Listening,
    Connected,
    Unavailable,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linefeed_moves_only_the_scroll_region_and_fills_the_exposed_row() {
        for (reverse, expected) in [(false, b"11113333    4444"), (true, b"1111    22224444")] {
            let mut screen = Screen::new(TerminalSettings {
                columns: 4,
                rows: 4,
                ..TerminalSettings::default()
            });
            screen.scroll = (1, 2);
            screen.row = if reverse { 1 } else { 2 };
            screen.style.fg = 2;
            for (cell, &byte) in screen.cells.iter_mut().zip(b"1111222233334444") {
                cell.byte = byte;
            }
            screen.linefeed(reverse);
            assert!(
                screen
                    .cells
                    .iter()
                    .map(|cell| cell.byte)
                    .eq(expected.iter().copied())
            );
            assert_eq!(screen.cells[screen.row * screen.columns].fg, 2);
        }
    }
}
