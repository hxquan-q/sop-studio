const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// 校验 PNG 块和结束标记，不解码、重写或改色。
pub(crate) fn complete(bytes: &[u8]) -> Option<()> {
    let mut remaining = bytes.strip_prefix(SIGNATURE)?;
    let mut first = true;
    let mut has_data = false;
    loop {
        let (length, body) = remaining.split_at_checked(4)?;
        let length = usize::try_from(u32::from_be_bytes(length.try_into().ok()?)).ok()?;
        let (chunk, tail) = body.split_at_checked(4_usize.checked_add(length)?)?;
        let (stored_crc, next) = tail.split_at_checked(4)?;
        let (kind, data) = chunk.split_at(4);
        if crc32fast::hash(chunk).to_be_bytes() != stored_crc {
            return None;
        }
        match kind {
            b"IHDR" if first && data.len() == 13 && data[..4] != [0; 4] && data[4..8] != [0; 4] => {
                first = false;
            }
            _ if first => return None,
            b"IHDR" => return None,
            b"IDAT" => has_data |= !data.is_empty(),
            b"IEND" => return (has_data && data.is_empty() && next.is_empty()).then_some(()),
            _ => {}
        }
        remaining = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] =
        b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\x90wS\xde\
        \0\0\0\x0cIDAT\x78\x9c\x63\x10\x32\x09\x03\0\0\xf8\0\x9d\xccj!\x78\0\0\0\0IEND\xaeB`\x82";

    #[test]
    fn checks_chunks_without_decoding_pixels() {
        assert_eq!(complete(PNG), Some(()));
        for len in 0..PNG.len() {
            assert_eq!(complete(&PNG[..len]), None, "partial at byte {len}");
        }
        let mut changed = PNG.to_vec();
        changed[42] ^= 1;
        assert_eq!(complete(&changed), None);
        let no_data = [&PNG[..33], &PNG[PNG.len() - 12..]].concat();
        assert_eq!(complete(&no_data), None);
        let extra = [PNG, b"\0"].concat();
        assert_eq!(complete(&extra), None);
    }
}
