use aes::Aes128;
use aes::cipher::{BlockDecrypt, KeyInit, KeyIvInit, StreamCipher, StreamCipherSeek, generic_array::GenericArray};
use xts_mode::Xts128;

pub fn ecb_dec(key: &[u8; 16], block: &[u8; 16]) -> [u8; 16] {
    let mut b = GenericArray::clone_from_slice(block);
    Aes128::new(GenericArray::from_slice(key)).decrypt_block(&mut b);
    b.into()
}

fn xts(key: &[u8; 32]) -> Xts128<Aes128> {
    Xts128::new(
        Aes128::new(GenericArray::from_slice(&key[..16])),
        Aes128::new(GenericArray::from_slice(&key[16..])),
    )
}

/// NCA header XTS: 0x200-byte sectors, tweak is the sector index big-endian (Nintendo variant).
pub fn xts_dec(key: &[u8; 32], buf: &mut [u8], first_sector: u128) {
    xts(key).decrypt_area(buf, 0x200, first_sector, u128::to_be_bytes);
}

/// AES-CTR over an NCA section. `abs` is the byte offset inside the NCA; it need not be
/// block-aligned, so the keystream is seeked instead of re-reading the aligned block.
pub fn ctr_apply(key: &[u8; 16], ctr_upper: u64, abs: u64, buf: &mut [u8]) {
    let aligned = abs & !0xF;
    let iv = (((ctr_upper as u128) << 64) | (aligned >> 4) as u128).to_be_bytes();
    let mut c = ctr::Ctr128BE::<Aes128>::new(GenericArray::from_slice(key), &iv.into());
    c.seek(abs - aligned);
    c.apply_keystream(buf);
}

#[cfg(test)]
pub fn ecb_enc(key: &[u8; 16], block: &[u8; 16]) -> [u8; 16] {
    use aes::cipher::BlockEncrypt;
    let mut b = GenericArray::clone_from_slice(block);
    Aes128::new(GenericArray::from_slice(key)).encrypt_block(&mut b);
    b.into()
}

#[cfg(test)]
pub fn xts_enc(key: &[u8; 32], buf: &mut [u8], first_sector: u128) {
    xts(key).encrypt_area(buf, 0x200, first_sector, u128::to_be_bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctr_unaligned_matches_aligned() {
        let key = [7u8; 16];
        let mut whole = [0u8; 64];
        ctr_apply(&key, 0xABCD, 0x1000, &mut whole);
        let mut part = [0u8; 21];
        ctr_apply(&key, 0xABCD, 0x1000 + 13, &mut part);
        assert_eq!(part, whole[13..34]);
    }

    #[test]
    fn xts_roundtrip_and_sector_independent() {
        let key = [3u8; 32];
        let mut a = vec![0x5Au8; 0x400];
        xts_enc(&key, &mut a, 0);
        let mut second = a[0x200..].to_vec();
        xts_dec(&key, &mut second, 1);
        assert_eq!(second, vec![0x5A; 0x200]);
        xts_dec(&key, &mut a, 0);
        assert_eq!(a, vec![0x5A; 0x400]);
    }
}
