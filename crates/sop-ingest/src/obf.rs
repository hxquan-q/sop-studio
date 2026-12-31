//! 编译期混淆固定表头，每个字面量只在首次使用时还原。

pub(crate) const fn encode<const N: usize>(input: &[u8], seed: u8) -> [u8; N] {
    let mut out = [0u8; N];
    let mut index = 0;
    while index < N {
        let mask = seed
            .wrapping_add((index as u8).wrapping_mul(41))
            .rotate_left(2)
            ^ 0xA5;
        out[index] = input[index] ^ mask;
        index += 1;
    }
    out
}

pub(crate) fn decode<const N: usize>(encoded: &[u8; N], seed: u8) -> String {
    // 同一字面量用同一掩码异或两次，必定还原为原始 UTF-8。
    let plain = encode::<N>(std::hint::black_box(encoded), std::hint::black_box(seed));
    String::from_utf8(plain.into()).unwrap_or_else(|_| unreachable!("表头字面量还原失败"))
}

macro_rules! obf_str {
    ($seed:literal, $literal:literal) => {{
        const RAW: &[u8] = $literal.as_bytes();
        const LEN: usize = RAW.len();
        static ENC: [u8; LEN] = crate::obf::encode::<LEN>(RAW, $seed);
        static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        CACHE
            .get_or_init(|| crate::obf::decode(&ENC, $seed))
            .as_str()
    }};
}

pub(crate) use obf_str;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_utf8_hides_plaintext_and_decodes_exactly() {
        const LABEL: &str = "SAP新物料编码";
        const ENC: [u8; LABEL.len()] = encode::<{ LABEL.len() }>(LABEL.as_bytes(), 0x2B);
        assert_ne!(&ENC, LABEL.as_bytes());
        assert_eq!(decode(&ENC, 0x2B), LABEL);
        assert_eq!(obf_str!(0x53, "生产物料清单"), "生产物料清单");
    }
}
