//! Shared framing rules for Judy's private worker JSONL protocol.
//!
//! Both the worker server and supervisor process use this reader. Keeping one
//! bounded implementation matters: disagreement about line length, draining,
//! UTF-8, or newline handling could desynchronize the child process and make a
//! later response appear to belong to the wrong request.

use std::io::{self, BufRead};

/// Worker protocol version spoken by this executable.
pub const PROTOCOL_VERSION: u32 = 1;

/// Maximum request, response, event, or scenario-source record accepted in memory.
pub const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;

/// One decoded line, or a stable framing error after the entire line was drained.
pub type ProtocolLine = Result<String, &'static str>;

/// Read and drain exactly one bounded line without allocating from its claimed size.
///
/// Oversized and invalid UTF-8 lines are consumed through their newline before
/// returning an error. That invariant lets the caller report a structured error
/// and safely continue with the next request instead of losing framing.
pub fn read_protocol_line(reader: &mut impl BufRead) -> io::Result<Option<ProtocolLine>> {
    let mut line = Vec::with_capacity(8 * 1024);
    let mut too_large = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if line.is_empty() && !too_large {
                return Ok(None);
            }
            break;
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let consumed = newline.map_or(available.len(), |position| position + 1);
        if !too_large {
            let capacity = (MAX_LINE_BYTES + 1).saturating_sub(line.len());
            let copied = consumed.min(capacity);
            line.extend_from_slice(&available[..copied]);
            too_large = copied < consumed || (newline.is_none() && line.len() > MAX_LINE_BYTES);
        }
        reader.consume(consumed);
        if newline.is_some() {
            break;
        }
    }
    if too_large {
        return Ok(Some(Err("request_too_large")));
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(String::from_utf8(line).map_err(|_| "invalid_utf8")))
}
