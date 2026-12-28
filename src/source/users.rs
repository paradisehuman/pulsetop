//! User names by numeric id, looked up once each.

use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::Arc;

#[derive(Default)]
pub struct Users(HashMap<u32, Arc<str>>);

impl Users {
    pub fn name(&mut self, uid: u32) -> Arc<str> {
        self.0
            .entry(uid)
            .or_insert_with(|| lookup(uid).unwrap_or_else(|| uid.to_string()).into())
            .clone()
    }
}

fn lookup(uid: u32) -> Option<String> {
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    let mut found = std::ptr::null_mut();
    // SAFETY: `passwd` is plain data for which all-zero is valid. Every pointer
    // is live for the call and `buf.len()` is the real length. The name points
    // into `buf`, which outlives the copy made here.
    unsafe {
        let mut pwd: libc::passwd = std::mem::zeroed();
        let rc = libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr(), buf.len(), &mut found);
        if rc != 0 || found.is_null() {
            return None;
        }
        Some(CStr::from_ptr(pwd.pw_name).to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_and_unknown_ids() {
        let mut users = Users::default();
        assert_eq!(&*users.name(0), "root");
        assert_eq!(&*users.name(3_999_999_999), "3999999999");
    }
}
