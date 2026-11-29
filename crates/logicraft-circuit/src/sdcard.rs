pub const SECTOR_BYTES: usize = 512;
const SECTORS_PER_MIB: u64 = (1 << 20) / SECTOR_BYTES as u64;

pub const MAX_SIZE_MIB: u32 = 32_768;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub image: String,
    pub size_mib: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            image: String::new(),
            size_mib: 32,
        }
    }
}

impl Settings {
    pub fn sectors(&self) -> u64 {
        u64::from(self.size_mib.clamp(1, MAX_SIZE_MIB)) * SECTORS_PER_MIB
    }
}
