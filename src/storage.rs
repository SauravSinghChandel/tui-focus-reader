//! Narrow, read-only bindings to the system SQLite and json-c runtimes.
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    marker::PhantomData,
    path::Path,
    ptr,
};

type Handle = *mut c_void;
#[link(name = "libsqlite3.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn sqlite3_open_v2(
        path: *const c_char,
        db: *mut Handle,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: Handle) -> c_int;
    fn sqlite3_busy_timeout(db: Handle, ms: c_int) -> c_int;
    fn sqlite3_prepare_v2(
        db: Handle,
        sql: *const c_char,
        n: c_int,
        s: *mut Handle,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(s: Handle) -> c_int;
    fn sqlite3_step(s: Handle) -> c_int;
    fn sqlite3_column_count(s: Handle) -> c_int;
    fn sqlite3_column_text(s: Handle, col: c_int) -> *const c_char;
    fn sqlite3_bind_text(
        s: Handle,
        index: c_int,
        value: *const c_char,
        n: c_int,
        drop: Option<extern "C" fn(Handle)>,
    ) -> c_int;
    fn sqlite3_errmsg(db: Handle) -> *const c_char;
}
struct Db(Handle);
impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
struct Stmt(Handle);
impl Drop for Stmt {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}

// Parameters outlive the statement (SQLITE_STATIC). Copy text before the next step.
pub fn query(path: &Path, sql: &CStr, arg: &str) -> Result<Vec<Vec<String>>, String> {
    let path =
        CString::new(path.as_os_str().as_encoded_bytes()).map_err(|_| "Invalid database path")?;
    let value = CString::new(arg).map_err(|_| "Invalid query argument")?;
    unsafe {
        let mut raw = ptr::null_mut();
        let rc = sqlite3_open_v2(path.as_ptr(), &mut raw, 1, ptr::null()); // SQLITE_OPEN_READONLY, including WAL
        let db = Db(raw);
        if rc != 0 {
            return Err("Could not open session database".into());
        }
        let error = || {
            CStr::from_ptr(sqlite3_errmsg(db.0))
                .to_string_lossy()
                .into_owned()
        };
        sqlite3_busy_timeout(db.0, 120);
        let mut raw = ptr::null_mut();
        if sqlite3_prepare_v2(db.0, sql.as_ptr(), -1, &mut raw, ptr::null_mut()) != 0 {
            return Err(error());
        }
        let s = Stmt(raw);
        if sqlite3_bind_text(s.0, 1, value.as_ptr(), -1, None) != 0 {
            return Err(error());
        }
        let mut rows = Vec::new();
        loop {
            match sqlite3_step(s.0) {
                101 => return Ok(rows),
                100 => rows.push(
                    (0..sqlite3_column_count(s.0))
                        .map(|i| {
                            let v = sqlite3_column_text(s.0, i);
                            if v.is_null() {
                                String::new()
                            } else {
                                CStr::from_ptr(v).to_string_lossy().into_owned()
                            }
                        })
                        .collect(),
                ),
                _ => return Err(error()),
            }
        }
    }
}

#[link(name = "libjson-c.so.5", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn json_tokener_parse(s: *const c_char) -> Handle;
    fn json_object_put(obj: Handle) -> c_int;
    fn json_object_get_type(obj: Handle) -> c_int;
    fn json_object_object_get(obj: Handle, k: *const c_char) -> Handle;
    fn json_object_array_length(obj: Handle) -> usize;
    fn json_object_array_get_idx(obj: Handle, i: usize) -> Handle;
    fn json_object_get_string(obj: Handle) -> *const c_char;
}
pub struct Json(Handle);
impl Drop for Json {
    fn drop(&mut self) {
        unsafe {
            json_object_put(self.0);
        }
    }
}
impl Json {
    pub fn parse(line: &str) -> Option<Self> {
        let line = CString::new(line).ok()?;
        let obj = unsafe { json_tokener_parse(line.as_ptr()) };
        (!obj.is_null()).then(|| Self(obj))
    }
    pub fn root(&self) -> Value<'_> {
        Value(self.0, PhantomData)
    }
}
// Child nodes are borrowed from the immutable root. Missing keys behave as null.
#[derive(Clone, Copy)]
pub struct Value<'a>(Handle, PhantomData<&'a Json>);
impl<'a> Value<'a> {
    fn kind(self) -> c_int {
        if self.0.is_null() {
            0
        } else {
            unsafe { json_object_get_type(self.0) }
        }
    }
    pub fn get(self, k: &CStr) -> Self {
        Self(
            if self.kind() == 4 {
                unsafe { json_object_object_get(self.0, k.as_ptr()) }
            } else {
                ptr::null_mut()
            },
            PhantomData,
        )
    }
    pub fn text(self) -> &'a str {
        if !matches!(self.kind(), 1 | 2 | 3 | 6) {
            return "";
        }
        unsafe {
            CStr::from_ptr(json_object_get_string(self.0))
                .to_str()
                .unwrap_or("")
        }
    }
    pub fn at(self, k: &CStr) -> &'a str {
        self.get(k).text()
    }
    pub fn items(self) -> impl Iterator<Item = Self> {
        let n = if self.kind() == 5 {
            unsafe { json_object_array_length(self.0) }
        } else {
            0
        };
        (0..n).map(move |i| Self(unsafe { json_object_array_get_idx(self.0, i) }, PhantomData))
    }
}
