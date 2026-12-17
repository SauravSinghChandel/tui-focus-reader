//! Convert MD4C's synchronous CommonMark events to owned Rust values.
//! ABI: https://github.com/mity/md4c/blob/release-0.5.2/src/md4c.h
use std::ffi::c_void;
type Ptr = *mut c_void;
type Callback = unsafe extern "C" fn(i32, Ptr, Ptr) -> i32;
#[repr(C)]
struct Parser {
    abi: u32,
    flags: u32,
    enter: Callback,
    leave: Callback,
    open: Callback,
    close: Callback,
    text: unsafe extern "C" fn(i32, *const u8, u32, Ptr) -> i32,
    debug: Option<extern "C" fn(*const u8, Ptr)>,
    syntax: Option<extern "C" fn()>,
}
#[repr(C)]
struct Attribute {
    text: *const u8,
    size: u32,
    types: Ptr,
    offsets: Ptr,
}
#[link(name = "libmd4c.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn md_parse(text: *const u8, len: u32, parser: *const Parser, data: Ptr) -> i32;
}
#[derive(Debug)]
pub enum Event {
    Start(i32, String),
    End(i32),
    Open(i32, String),
    Close(i32),
    Text(String),
}
unsafe fn string(p: *const u8, n: u32) -> String {
    if p.is_null() || n == 0 {
        return String::new();
    }
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p, n as usize) }).into_owned()
}
unsafe fn attr(p: Ptr, index: usize) -> String {
    let a = unsafe { &*p.cast::<Attribute>().add(index) };
    unsafe { string(a.text, a.size) }
}
fn emit(data: Ptr, event: Event) -> i32 {
    // md_parse calls back synchronously with the original, exclusively borrowed vector.
    unsafe { (*data.cast::<Vec<Event>>()).push(event) }
    0
}
unsafe extern "C" fn enter(t: i32, p: Ptr, data: Ptr) -> i32 {
    let extra = match t {
        3 => unsafe { *p.cast::<u32>() }.to_string(), // ordered list start
        7 => unsafe { attr(p, 1) },                   // fenced language
        _ => String::new(),
    };
    emit(data, Event::Start(t, extra))
}
unsafe extern "C" fn leave(t: i32, _: Ptr, data: Ptr) -> i32 {
    emit(data, Event::End(t))
}
unsafe extern "C" fn open(t: i32, p: Ptr, data: Ptr) -> i32 {
    emit(
        data,
        Event::Open(
            t,
            if matches!(t, 2 | 3) {
                unsafe { attr(p, 0) }
            } else {
                String::new()
            },
        ),
    )
}
unsafe extern "C" fn close(t: i32, _: Ptr, data: Ptr) -> i32 {
    emit(data, Event::Close(t))
}
unsafe extern "C" fn text(t: i32, p: *const u8, n: u32, data: Ptr) -> i32 {
    emit(
        data,
        Event::Text(match t {
            2 => "\n".into(),
            3 => " ".into(),
            _ => unsafe { string(p, n) },
        }),
    )
}
pub fn parse(input: &str) -> Vec<Event> {
    let parser = Parser {
        abi: 0,
        flags: 0x0100 | 0x0200 | 0x0060,
        enter,
        leave,
        open,
        close,
        text,
        debug: None,
        syntax: None,
    };
    let mut events = Vec::<Event>::new();
    if let Ok(len) = input.len().try_into()
        && unsafe {
            md_parse(
                input.as_ptr(),
                len,
                &parser,
                (&mut events as *mut Vec<Event>).cast(),
            )
        } == 0
    {
        events
    } else {
        vec![Event::Text(input.to_owned())]
    }
}
