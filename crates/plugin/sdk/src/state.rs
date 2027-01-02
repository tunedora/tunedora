//! 저장하는 모양은 `"TDPS"`, 형식 버전, 노브의 수, 노브마다 번호와 값이다. 숫자는 리틀 엔디언이다.

const MAGIC: [u8; 4] = *b"TDPS";
const FORMAT: u32 = 1;
/// 이보다 크면 우리가 쓴 것이 아니다
pub const MAX_BYTES: usize = 1 << 20;

pub fn write(values: impl ExactSizeIterator<Item = (u32, f64)>) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend(FORMAT.to_le_bytes());
    out.extend((values.len() as u32).to_le_bytes());
    for (id, value) in values {
        out.extend(id.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out
}

/// 모르는 모양이면 `None`. 아무것도 바꾸지 않았다
pub fn read(mut bytes: &[u8]) -> Option<Vec<(u32, f64)>> {
    if take(&mut bytes)? != MAGIC || u32::from_le_bytes(take(&mut bytes)?) != FORMAT {
        return None;
    }
    let count = u32::from_le_bytes(take(&mut bytes)?) as usize;
    if bytes.len() != count.checked_mul(12)? {
        return None;
    }
    let value = |_| {
        let id = u32::from_le_bytes(take(&mut bytes)?);
        Some((id, f64::from_le_bytes(take(&mut bytes)?)))
    };
    (0..count).map(value).collect()
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
    let (first, rest) = bytes.split_first_chunk()?;
    *bytes = rest;
    Some(*first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_and_anything_else_is_refused() {
        let values = vec![(1, -6.5), (7, 12.0)];
        let bytes = write(values.iter().copied());
        assert_eq!(read(&bytes), Some(values));
        for n in 0..bytes.len() {
            assert_eq!(read(&bytes[..n]), None, "{n}");
        }
        let mut newer = bytes.clone();
        newer[4] = 2;
        assert_eq!(read(&newer), None);
        let mut huge = bytes;
        huge[8..12].fill(0xff);
        assert_eq!(read(&huge), None);
    }
}
