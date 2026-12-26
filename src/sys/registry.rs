//! Reading and writing the registry.

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PWSTR, Result};

use super::wide;

pub struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    pub fn open(root: HKEY, path: &str) -> Option<Key> {
        Self::open_with(root, path, KEY_READ)
    }
    pub fn open_with(root: HKEY, path: &str, access: REG_SAM_FLAGS) -> Option<Key> {
        let mut key = HKEY::default();
        let answer = unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, access, &mut key) };
        (answer == ERROR_SUCCESS).then_some(Key(key))
    }
    /// Opens it for writing, and makes it if it is not there.
    pub fn create(root: HKEY, path: &str) -> Result<Key> {
        let mut key = HKEY::default();
        let path = HSTRING::from(path);
        let access = KEY_READ | KEY_WRITE;
        unsafe { RegCreateKeyExW(root, &path, None, None, REG_OPTION_NON_VOLATILE, access, None, &mut key, None) }
            .ok()?;
        Ok(Key(key))
    }
    pub fn key(&self, path: &str) -> Option<Key> {
        Self::open(self.0, path)
    }

    /// The value as it is stored, with its type.
    pub fn raw(&self, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
        let name = HSTRING::from(name);
        let mut size = 0;
        let mut kind = REG_VALUE_TYPE::default();
        unsafe { RegQueryValueExW(self.0, &name, None, Some(&mut kind), None, Some(&mut size)) }.ok().ok()?;
        let mut data = vec![0; size as usize];
        let into = Some(data.as_mut_ptr());
        unsafe { RegQueryValueExW(self.0, &name, None, Some(&mut kind), into, Some(&mut size)) }.ok().ok()?;
        data.truncate(size as usize);
        Some((kind, data))
    }
    pub fn text(&self, name: &str) -> Option<String> {
        let (kind, data) = self.raw(name)?;
        (kind == REG_SZ || kind == REG_EXPAND_SZ || kind == REG_MULTI_SZ).then(|| text(&data))
    }
    pub fn number(&self, name: &str) -> Option<u32> {
        let (kind, data) = self.raw(name)?;
        (kind == REG_DWORD).then(|| u32::from_le_bytes(data.get(..4)?.try_into().ok()?).into()).flatten()
    }
    pub fn long(&self, name: &str) -> Option<u64> {
        let (kind, data) = self.raw(name)?;
        (kind == REG_QWORD).then(|| u64::from_le_bytes(data.get(..8)?.try_into().ok()?).into()).flatten()
    }

    pub fn values(&self) -> Vec<(String, REG_VALUE_TYPE, Vec<u8>)> {
        let mut list = Vec::new();
        let mut name = vec![0u16; 16384];
        for index in 0.. {
            let mut length = name.len() as u32;
            let start = Some(PWSTR(name.as_mut_ptr()));
            if unsafe { RegEnumValueW(self.0, index, start, &mut length, None, None, None, None) } != ERROR_SUCCESS {
                break;
            }
            let name = String::from_utf16_lossy(&name[..length as usize]);
            if let Some((kind, data)) = self.raw(&name) {
                list.push((name, kind, data));
            }
        }
        list
    }
    pub fn keys(&self) -> Vec<String> {
        let mut list = Vec::new();
        let mut name = [0u16; 256];
        for index in 0.. {
            let mut length = name.len() as u32;
            let start = Some(PWSTR(name.as_mut_ptr()));
            if unsafe { RegEnumKeyExW(self.0, index, start, &mut length, None, None, None, None) } != ERROR_SUCCESS {
                break;
            }
            list.push(String::from_utf16_lossy(&name[..length as usize]));
        }
        list
    }

    pub fn set(&self, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<()> {
        unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, kind, Some(data)) }.ok()
    }
    pub fn set_text(&self, name: &str, value: &str) -> Result<()> {
        let data: Vec<u8> = value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.set(name, REG_SZ, &data)
    }
    pub fn remove(&self, name: &str) -> Result<()> {
        unsafe { RegDeleteValueW(self.0, &HSTRING::from(name)) }.ok()
    }
}

/// The text in a value.
pub fn text(data: &[u8]) -> String {
    let units: Vec<u16> = data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    wide(&units)
}
