const MAX_EVENT: usize = 1024 * 1024;

pub(crate) struct Event {
    pub name: String,
    pub data: String,
}

/// Byte framing precedes UTF-8 decoding, so a network chunk may split any Chinese code point.
#[derive(Default)]
pub(crate) struct Decoder {
    bytes: Vec<u8>,
    name: String,
    data: Vec<String>,
    size: usize,
    first: bool,
    started: bool,
}

impl Decoder {
    pub(crate) fn feed(&mut self, input: &[u8]) -> Result<Vec<Event>, String> {
        let mut events = Vec::new();
        // Parse while adding bytes rather than retaining an arbitrarily large network chunk.
        for &byte in input {
            if self.first {
                self.first = false;
                if byte == b'\n' {
                    continue;
                }
            }
            match byte {
                b'\n' | b'\r' => {
                    let bytes = std::mem::take(&mut self.bytes);
                    let line = std::str::from_utf8(&bytes)
                        .map_err(|_| "SSE 响应不是有效的 UTF-8 文本".to_string())?;
                    let line = if !self.started {
                        self.started = true;
                        line.strip_prefix('\u{feff}').unwrap_or(line)
                    } else {
                        line
                    };
                    self.line(line, &mut events)?;
                    self.first = byte == b'\r';
                }
                _ => self.bytes.push(byte),
            }
            if self.bytes.len().saturating_add(self.size) > MAX_EVENT {
                return Err("SSE 单条事件过大，已停止读取".into());
            }
        }
        Ok(events)
    }

    fn line(&mut self, line: &str, output: &mut Vec<Event>) -> Result<(), String> {
        if line.is_empty() {
            if !self.data.is_empty() {
                output.push(Event {
                    name: std::mem::take(&mut self.name),
                    data: self.data.join("\n"),
                });
            }
            self.name.clear();
            self.data.clear();
            self.size = 0;
            return Ok(());
        }
        self.size = self.size.saturating_add(line.len() + 1);
        if self.size > MAX_EVENT {
            return Err("SSE 单条事件过大，已停止读取".into());
        }
        if line.starts_with(':') {
            return Ok(());
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.name = value.into(),
            "data" => self.data.push(value.into()),
            _ => {}
        }
        Ok(())
    }
}
