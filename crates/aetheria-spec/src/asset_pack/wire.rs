//! Bounds-checked little-endian reader used by canonical `.apkg` decoding.

use aetheria_math::StateHash;

use super::AssetPackError;

pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8], start: usize) -> Self {
        Self { data, pos: start }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub(crate) fn offset(&self) -> usize {
        self.pos
    }

    pub(crate) fn read_exact(&mut self, len: usize) -> Result<&'a [u8], AssetPackError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or(AssetPackError::Truncated { offset: self.pos })?;
        if end > self.data.len() {
            return Err(AssetPackError::Truncated { offset: self.pos });
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    pub(crate) fn read_u16(&mut self) -> Result<u16, AssetPackError> {
        let bytes = self.read_exact(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    pub(crate) fn read_u32(&mut self) -> Result<u32, AssetPackError> {
        let bytes = self.read_exact(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub(crate) fn read_hash(&mut self) -> Result<StateHash, AssetPackError> {
        let bytes = self.read_exact(32)?;
        let mut raw = [0_u8; 32];
        raw.copy_from_slice(bytes);
        Ok(StateHash::from_bytes(raw))
    }
}
