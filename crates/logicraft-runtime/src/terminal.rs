pub use logicraft_digital::terminal::*;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};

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
