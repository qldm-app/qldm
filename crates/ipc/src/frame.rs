//! Message framing: a 32-bit length followed by JSON.

use std::io::{self, Read, Write};

use serde::Serialize;
use serde::de::DeserializeOwned;

pub const MAX_CALL: usize = 1 << 20;
pub const MAX_ANSWER: usize = 16 << 20;

/// Returns `None` if the connection was closed between two messages.
pub fn read<T: DeserializeOwned>(from: &mut impl Read, most: usize) -> io::Result<Option<T>> {
    let mut len = [0; 4];
    let mut got = 0;
    while got < len.len() {
        match from.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe && got == 0 => return Ok(None),
            Err(e) => return Err(e),
        }
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > most {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a message of {len} bytes is too long"),
        ));
    }
    let mut body = Vec::new();
    from.take(len as u64).read_to_end(&mut body)?;
    if body.len() < len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write(to: &mut impl Write, message: &impl Serialize, most: usize) -> io::Result<()> {
    let mut bytes = vec![0; 4];
    serde_json::to_writer(&mut bytes, message)?;
    let len = bytes.len() - 4;
    if len > most {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("a message of {len} bytes is too long"),
        ));
    }
    bytes[..4].copy_from_slice(&(len as u32).to_le_bytes());
    to.write_all(&bytes)?;
    to.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames() {
        let mut wire = Vec::new();
        write(&mut wire, &"häh", 100).unwrap();
        assert_eq!(wire[..4], [6, 0, 0, 0]);
        let read_from = |mut b: &[u8]| read::<String>(&mut b, 100);
        assert_eq!(read_from(&wire).unwrap().as_deref(), Some("häh"));
        assert!(read_from(&[]).unwrap().is_none(), "closed between two messages");
        assert!(read_from(&wire[..2]).is_err());
        assert!(read_from(&wire[..7]).is_err(), "closed in the middle");
        assert!(read_from(&[0xff; 8]).is_err(), "too long");
        assert!(read_from(&[2, 0, 0, 0, b'{', b'x']).is_err(), "not JSON");
        assert!(write(&mut Vec::new(), &"x".repeat(200), 100).is_err());
    }
}
