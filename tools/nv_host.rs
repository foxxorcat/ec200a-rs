use crate::fs::{
    Fs,
    nv::{Capacity, Error, NvStoreV2, NvWorkspace, RecordV2, Slot},
};
use std::{cell::RefCell, collections::BTreeMap};
#[derive(Default)]
pub(crate) struct Disk {
    pub files: BTreeMap<String, Vec<u8>>,
    pub write_error: bool,
    pub writes: usize,
    damage_write: bool,
    read_error: Option<String>,
}
thread_local! {pub(crate) static DISK:RefCell<Disk>=RefCell::default();}
pub mod quectel {
    use super::*;
    fn name(p: *const u8) -> String {
        unsafe { std::ffi::CStr::from_ptr(p.cast()) }
            .to_str()
            .unwrap()
            .to_owned()
    }
    pub unsafe fn quectel_nv_fat_file_is_exist(path: *const u8) -> i32 {
        DISK.with_borrow(|d| d.files.contains_key(&name(path)) as i32)
    }
    pub unsafe fn quectel_nv_fat_write_file(path: *const u8, ptr: *const u8, len: u32) -> i32 {
        DISK.with_borrow_mut(|d| {
            d.writes += 1;
            if d.write_error {
                return 6;
            }
            let mut b = unsafe { std::slice::from_raw_parts(ptr, len as usize) }.to_vec();
            if d.damage_write {
                b[16] ^= 1;
            }
            d.files.insert(name(path), b);
            0
        })
    }
    pub unsafe fn quectel_nv_fat_read_file(path: *const u8, ptr: *mut u8, len: u32) -> i32 {
        DISK.with_borrow(|d| {
            let key = name(path);
            if d.read_error.as_ref() == Some(&key) {
                return 6;
            }
            let Some(b) = d.files.get(&key) else {
                return 2;
            };
            unsafe {
                std::ptr::copy_nonoverlapping(b.as_ptr(), ptr, b.len().min(len as usize));
            }
            0
        })
    }
    pub unsafe fn quectel_nv_fat_delete_file(path: *const u8) -> i32 {
        DISK.with_borrow_mut(|d| {
            d.files.remove(&name(path));
        });
        0
    }
}
fn full<const N: usize>(mut store: NvStoreV2<'_, N>)
where
    [u8; N]: Capacity,
{
    let mut w = NvWorkspace::<N>::new();
    assert_eq!(size_of_val(&w), 2 * (N + 25));
    assert_eq!(store.load(&mut w), Ok(None));
    let data = [0x55; N];
    for (slot, sequence) in [(Slot::A, 1), (Slot::B, 2), (Slot::A, 3)] {
        let expected = RecordV2 {
            slot,
            sequence,
            data: &data,
        };
        assert_eq!(store.save(&mut w, &data), Ok(expected));
        assert_eq!(store.load(&mut w), Ok(Some(expected)));
        assert_eq!(store.save_if_changed(&mut w, &data), Ok(expected));
    }
    assert_eq!(store.save(&mut w, &[0; 1025]), Err(Error::TooLong));
}
#[test]
fn both_capacities_and_v1_isolated() {
    let mut fs = Fs(&mut ());
    fs.nv("config").unwrap().save(b"retained").unwrap();
    full(fs.nv_v2::<512>("config").unwrap());
    full(fs.nv_v2::<1024>("config").unwrap());
    assert_eq!(
        fs.nv("config").unwrap().load().unwrap().unwrap().data(),
        b"retained"
    );
    DISK.with_borrow(|d| {
        assert_eq!(d.files.len(), 5);
        assert_eq!(d.writes, 7);
        assert_eq!(&d.files["rv2s_config_a"][..8], b"RAB2\x02\0\0\x02");
        assert_eq!(&d.files["rv2k_config_a"][..8], b"RAB2\x02\0\0\x04");
    });
}
#[test]
fn damaged_and_transient_slots() {
    let mut fs = Fs(&mut ());
    let mut store = fs.nv_v2::<512>("k").unwrap();
    let mut w = NvWorkspace::new();
    store.save(&mut w, b"old").unwrap();
    DISK.with_borrow_mut(|d| d.damage_write = true);
    assert_eq!(store.save(&mut w, b"new"), Err(Error::Verify));
    assert_eq!(store.load(&mut w).unwrap().unwrap().data, b"old");
    DISK.with_borrow_mut(|d| {
        d.damage_write = false;
        d.read_error = Some("rv2s_k_b".into());
    });
    assert_eq!(store.load(&mut w).unwrap().unwrap().data, b"old");
    assert_eq!(store.save(&mut w, b"new"), Err(Error::Oslo(6)));
    DISK.with_borrow_mut(|d| d.read_error = None);
    assert_eq!(store.save(&mut w, b"new").unwrap().slot, Slot::B);
    DISK.with_borrow_mut(|d| d.files.get_mut("rv2s_k_a").unwrap()[0] = 0);
    assert_eq!(store.load(&mut w).unwrap().unwrap().data, b"new");
}
#[test]
fn malformed_lengths_magic_crc_and_conflict() {
    let mut fs = Fs(&mut ());
    let mut w = NvWorkspace::new();
    fs.nv_v2::<512>("other")
        .unwrap()
        .save(&mut w, b"other")
        .unwrap();
    let mut store = fs.nv_v2::<512>("k").unwrap();
    store.save(&mut w, b"ok").unwrap();
    let key = "rv2s_k_a";
    let orig = DISK.with_borrow(|d| d.files[key].clone());
    for idx in [0, 4, 7, 16, 528, 535, 536, 537, 538] {
        let mut b = orig.clone();
        match idx {
            536 => b.push(0),
            537 => b.push(0xff),
            538 => b.truncate(535),
            _ => b[idx] ^= 0x40,
        }
        DISK.with_borrow_mut(|d| {
            d.files.insert(key.into(), b);
        });
        assert_eq!(store.load(&mut w), Err(Error::Corrupt));
    }
    DISK.with_borrow_mut(|d| {
        d.files.insert(key.into(), orig);
        d.files
            .insert("rv2s_k_b".into(), d.files["rv2s_other_a"].clone());
    });
    assert_eq!(store.load(&mut w), Err(Error::Conflict));
    assert_eq!(store.save(&mut w, b"new"), Err(Error::Conflict));
}
