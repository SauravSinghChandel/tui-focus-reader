use crate::layout::{self, Ink, Row};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    mem,
    os::fd::AsRawFd,
};
pub struct Terminal {
    file: File,
    saved: libc::termios,
    mouse_enabled: bool,
}
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.mouse(false);
        let _ = self.file.write_all(b"\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1049l");
        unsafe {
            libc::tcsetattr(self.file.as_raw_fd(), libc::TCSANOW, &self.saved);
        }
    }
}
impl Terminal {
    pub fn start() -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open("/dev/tty")?;
        let saved = unsafe {
            let mut saved = mem::zeroed();
            if libc::tcgetattr(file.as_raw_fd(), &mut saved) != 0 {
                return Err(io::Error::last_os_error());
            }
            let mut raw = saved;
            libc::cfmakeraw(&mut raw);
            if libc::tcsetattr(file.as_raw_fd(), libc::TCSANOW, &raw) != 0 {
                return Err(io::Error::last_os_error());
            }
            saved
        };
        let mut t = Self {
            file,
            saved,
            mouse_enabled: false,
        };
        t.file.write_all(b"\x1b[?1049h\x1b[?25l\x1b[?7l")?;
        Ok(t)
    }
    pub fn mouse(&mut self, enable: bool) -> io::Result<()> {
        if self.mouse_enabled != enable {
            self.write(if enable {
                "\x1b[?1000h\x1b[?1006h"
            } else {
                "\x1b[?1006l\x1b[?1000l"
            })?;
            self.mouse_enabled = enable;
        }
        Ok(())
    }
    pub fn size(&self) -> (usize, usize) {
        let mut size: libc::winsize = unsafe { mem::zeroed() };
        if unsafe { libc::ioctl(self.file.as_raw_fd(), libc::TIOCGWINSZ, &mut size) } != 0
            || size.ws_col == 0
        {
            return (80, 24);
        }
        (size.ws_col.into(), usize::from(size.ws_row).max(1))
    }
    pub fn write(&mut self, s: &str) -> io::Result<()> {
        self.file.write_all(s.as_bytes())
    }
    fn ready(&self, ms: i32) -> io::Result<bool> {
        let mut p = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut p, 1, ms) };
        if rc < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return Err(io::Error::last_os_error());
        }
        Ok(rc > 0)
    }
    fn byte(&mut self) -> io::Result<u8> {
        let mut b = [0];
        self.file.read_exact(&mut b)?;
        Ok(b[0])
    }
    pub fn key(&mut self, size: (usize, usize)) -> io::Result<String> {
        while !self.ready(300)? {
            if self.size() != size {
                return Ok("resize".into());
            }
        }
        let b = self.byte()?;
        if b == 27 && self.ready(20)? {
            let mut seq = vec![self.byte()?];
            if matches!(seq[0], b'[' | b'O') {
                while seq.len() < 24 && self.ready(20)? {
                    let next = self.byte()?;
                    seq.push(next);
                    if (64..=126).contains(&next) {
                        break;
                    }
                }
            }
            return Ok(match &seq[..] {
                s if s.starts_with(b"[<64;") => "up",
                s if s.starts_with(b"[<65;") => "down",
                s if s.starts_with(b"[<") => "mouse",
                b"[A" | b"OA" => "up",
                b"[B" | b"OB" => "down",
                b"[C" | b"OC" => "right",
                b"[D" | b"OD" => "left",
                b"[5~" => "pgup",
                b"[6~" => "pgdown",
                b"[H" => "home",
                b"[F" => "end",
                _ => "escape",
            }
            .into());
        }
        let mut s = vec![b];
        while s.len() < 4 && std::str::from_utf8(&s).is_err() && self.ready(20)? {
            s.push(self.byte()?)
        }
        Ok(String::from_utf8_lossy(&s).into_owned())
    }
}
pub struct Palette {
    pub theme: String,
    pub dim: usize,
}
impl Palette {
    pub fn style(&self, ink: Ink, dim: bool) -> String {
        use Ink::*;
        let light = self.theme == "light";
        let mono = self.theme == "mono";
        let color = if dim && self.dim > 0 {
            if light {
                248 + self.dim * 6 / 100
            } else {
                246 - self.dim * 10 / 100
            }
        } else if mono {
            if ink == Quiet { 245 } else { 252 }
        } else {
            match ink {
                Title | Keyword => {
                    if light {
                        60
                    } else {
                        147
                    }
                }
                Bold => {
                    if light {
                        233
                    } else {
                        231
                    }
                }
                Link => {
                    if light {
                        24
                    } else {
                        116
                    }
                }
                Number | Code => {
                    if light {
                        130
                    } else {
                        222
                    }
                }
                String => {
                    if light {
                        22
                    } else {
                        150
                    }
                }
                Quiet => {
                    if light {
                        242
                    } else {
                        245
                    }
                }
                _ => {
                    if light {
                        235
                    } else {
                        253
                    }
                }
            }
        };
        let attr = match ink {
            Title | Bold => "1;",
            Italic => "3;",
            Link => "4;",
            Strike => "9;",
            _ => "",
        };
        format!("\x1b[0;{attr}38;5;{color}m")
    }
    pub fn paint(&self, row: &Row, dim: bool, offset: usize, w: usize, needle: &str) -> String {
        let mut buf = std::string::String::new();
        let mut x = 0;
        let mut run = 0;
        let mut previous = None;
        let mut until = 0;
        for (i, c) in row.text.char_indices() {
            let n = layout::cells(c);
            if x + n > offset + w {
                break;
            }
            if x < offset {
                x += n;
                continue;
            }
            x += n;
            while row.runs.get(run + 1).is_some_and(|r| r.0 <= i) {
                run += 1
            }
            if !needle.is_empty()
                && row.text[i..]
                    .get(..needle.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(needle))
            {
                until = i + needle.len()
            }
            let ink = row.runs[run].1;
            if previous != Some((ink, i < until)) {
                if i < until {
                    buf.push_str("\x1b[0;38;5;234;48;5;222m")
                } else {
                    buf.push_str(&self.style(ink, dim));
                    if row.code {
                        buf.push_str(if self.theme == "light" {
                            "\x1b[48;5;254m"
                        } else {
                            "\x1b[48;5;235m"
                        })
                    }
                }
                previous = Some((ink, i < until))
            }
            buf.push(c)
        }
        if row.code && previous.is_some() {
            buf.push_str(&" ".repeat((offset + w).saturating_sub(x).min(w)))
        }
        buf.push_str("\x1b[0m");
        buf
    }
}
