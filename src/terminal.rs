use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};

pub const BAUD_RANGE: std::ops::RangeInclusive<u32> = 50..=115_200;
pub const COLUMNS: std::ops::RangeInclusive<u8> = 8..=132;
pub const ROWS: std::ops::RangeInclusive<u8> = 2..=60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyboardMode {
    #[default]
    Uart,
    Ps2,
    Matrix,
}

impl KeyboardMode {
    pub const ALL: [Self; 3] = [Self::Uart, Self::Ps2, Self::Matrix];
    pub fn name(self) -> &'static str {
        match self {
            Self::Uart => "UART",
            Self::Ps2 => "PS/2",
            Self::Matrix => "Row / column",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSettings {
    pub baud: u32,
    pub columns: u8,
    pub rows: u8,
    pub depth: u8,
    pub rx: bool,
    pub tx: bool,
    pub local_echo: bool,
    pub telnet: bool,
    pub port: u16,
    pub keyboard_mode: KeyboardMode,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            baud: 9_600,
            columns: 40,
            rows: 12,
            depth: 4,
            rx: true,
            tx: false,
            local_echo: false,
            telnet: false,
            port: 2323,
            keyboard_mode: KeyboardMode::Uart,
        }
    }
}

impl TerminalSettings {
    pub fn encode(self) -> String {
        let flags = u8::from(self.rx)
            | (u8::from(self.tx) << 1)
            | (u8::from(self.local_echo) << 2)
            | (u8::from(self.telnet) << 3);
        format!(
            "{},{},{},{},{},{},{}",
            self.columns,
            self.rows,
            self.depth,
            self.baud,
            flags,
            self.port,
            match self.keyboard_mode {
                KeyboardMode::Uart => "uart",
                KeyboardMode::Ps2 => "ps2",
                KeyboardMode::Matrix => "matrix",
            }
        )
    }

    pub fn decode(text: &str) -> Option<Self> {
        let mut fields = text.split(',');
        let columns = fields
            .next()?
            .parse::<u8>()
            .ok()?
            .clamp(*COLUMNS.start(), *COLUMNS.end());
        let rows = fields
            .next()?
            .parse::<u8>()
            .ok()?
            .clamp(*ROWS.start(), *ROWS.end());
        let depth = match fields.next()? {
            "1" => 1,
            "8" => 8,
            _ => 4,
        };
        let baud = fields
            .next()?
            .parse::<u32>()
            .ok()?
            .clamp(*BAUD_RANGE.start(), *BAUD_RANGE.end());
        let flags = fields.next()?.parse::<u8>().ok()?;
        let port = fields.next()?.parse::<u16>().ok()?.max(1);
        let keyboard_mode = match fields.next()? {
            "ps2" => KeyboardMode::Ps2,
            "matrix" => KeyboardMode::Matrix,
            _ => KeyboardMode::Uart,
        };
        Some(Self {
            columns,
            rows,
            depth,
            baud,
            rx: flags & 1 != 0,
            tx: flags & 2 != 0,
            local_echo: flags & 4 != 0,
            telnet: flags & 8 != 0,
            port,
            keyboard_mode,
        })
    }
}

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
            if reverse {
                rows.rotate_right(self.columns);
                rows[..self.columns].fill(blank);
            } else {
                let tail = rows.len() - self.columns;
                rows.rotate_left(self.columns);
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

#[derive(Default)]
struct TelnetCodec {
    control: u8,
    after_cr: bool,
}

impl TelnetCodec {
    fn decode(&mut self, input: &[u8], data: &mut Vec<u8>, replies: &mut VecDeque<u8>) {
        for &byte in input {
            match self.control {
                0 if byte == 255 => self.control = 255,
                255 => match byte {
                    255 => {
                        self.control = 0;
                        data.push(byte);
                    }
                    250 => self.control = 250,
                    251..=254 => self.control = byte,
                    _ => self.control = 0,
                },
                250 if byte == 255 => self.control = 240,
                250 => {}
                240 => self.control = if byte == 240 { 0 } else { 250 },
                251..=254 => {
                    if matches!(self.control, 251 | 253) {
                        replies.extend([255, if self.control == 251 { 254 } else { 252 }, byte]);
                    }
                    self.control = 0;
                }
                _ => {
                    if !(self.after_cr && matches!(byte, b'\n' | 0)) {
                        data.push(byte);
                    }
                    self.after_cr = byte == b'\r';
                }
            }
        }
    }
}

pub struct Telnet {
    listener: Option<TcpListener>,
    client: Option<TcpStream>,
    codec: TelnetCodec,
    output: VecDeque<u8>,
    pending_cr: bool,
}

impl Telnet {
    pub fn bind(port: u16) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .ok()
            .filter(|listener| listener.set_nonblocking(true).is_ok());
        Self {
            listener,
            client: None,
            codec: TelnetCodec::default(),
            output: VecDeque::new(),
            pending_cr: false,
        }
    }

    pub fn status(&self) -> TelnetStatus {
        if self.client.is_some() {
            TelnetStatus::Connected
        } else if self.listener.is_some() {
            TelnetStatus::Listening
        } else {
            TelnetStatus::Unavailable
        }
    }

    pub fn send(&mut self, byte: u8) {
        if self.client.is_none() {
            return;
        }
        if self.output.len() > 65_536 {
            self.client = None;
            self.output.clear();
            return;
        }
        if self.pending_cr && byte != b'\n' {
            self.output.push_back(0);
        }
        self.pending_cr = byte == b'\r';
        self.output.push_back(byte);
        if byte == 255 {
            self.output.push_back(255);
        }
    }

    pub fn poll(&mut self, data: &mut Vec<u8>) {
        if self.client.is_none()
            && let Some(listener) = &self.listener
            && let Ok((client, _)) = listener.accept()
            && client.set_nonblocking(true).is_ok()
        {
            let _ = client.set_nodelay(true);
            self.client = Some(client);
            self.codec = TelnetCodec::default();
            self.output.clear();
            self.pending_cr = false;
        }
        let Some(client) = &mut self.client else {
            return;
        };
        let mut buffer = [0; 1024];
        match client.read(&mut buffer) {
            Ok(0) => {
                self.client = None;
                return;
            }
            Ok(count) => self.codec.decode(&buffer[..count], data, &mut self.output),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => {
                self.client = None;
                return;
            }
        }
        if self.output.len() > 65_536 {
            self.client = None;
            self.output.clear();
            return;
        }
        if std::mem::take(&mut self.pending_cr) {
            self.output.push_back(0);
        }
        if !self.output.is_empty() {
            match client.write(self.output.as_slices().0) {
                Ok(count) => {
                    self.output.drain(..count);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => self.client = None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telnet_negotiation_and_cr_handling_work_across_reads() {
        let mut codec = TelnetCodec::default();
        let mut data = Vec::new();
        let mut replies = VecDeque::new();
        codec.decode(&[b'A', b'\r', 255], &mut data, &mut replies);
        codec.decode(
            &[253, 1, b'\n', 255, 250, 42, 9, 255, 240, 255, 255, b'B'],
            &mut data,
            &mut replies,
        );
        assert_eq!(data, [b'A', b'\r', 255, b'B']);
        assert_eq!(replies, [255, 252, 1]);
    }

    #[test]
    fn local_telnet_socket_passes_input_and_output() {
        if std::env::var_os("LOGICRAFT_TELNET_CHECK").is_none() {
            return;
        }
        let mut telnet = Telnet::bind(0);
        let address = telnet.listener.as_ref().unwrap().local_addr().unwrap();
        assert!(address.ip().is_loopback());
        let mut client = TcpStream::connect(address).unwrap();
        client
            .set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        client.write_all(b"A\r\n").unwrap();
        let mut received = Vec::new();
        let start = std::time::Instant::now();
        while received.len() < 2 {
            telnet.poll(&mut received);
            assert!(start.elapsed().as_secs() < 1);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(received, b"A\r");
        assert_eq!(telnet.status(), TelnetStatus::Connected);
        for byte in [b'B', b'\r', 255] {
            telnet.send(byte);
        }
        telnet.poll(&mut received);
        let mut reply = [0; 5];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(reply, [b'B', b'\r', 0, 255, 255]);
    }
}
