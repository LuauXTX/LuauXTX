//! Standalone cdylib compiled by tests/ffi.rs. No runtime dependencies.
use std::ffi::c_char;

#[unsafe(no_mangle)]
pub extern "C" fn wide_handle() -> *mut u8 {
    // Deliberately opaque. Never dereference this sentinel.
    std::ptr::without_provenance_mut(usize::MAX - 3)
}

#[unsafe(no_mangle)]
pub extern "C" fn valid_handle(p: *mut u8) -> bool {
    p == wide_handle()
}

#[unsafe(no_mangle)]
pub extern "C" fn allocate_bytes() -> *mut u8 {
    Box::into_raw(Box::new([0u8; 16])).cast()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn release_bytes(p: *mut u8) {
    unsafe { drop(Box::from_raw(p.cast::<[u8; 16]>())) }
}

#[unsafe(no_mangle)]
pub extern "C" fn native_width() -> usize {
    size_of::<usize>()
}

#[unsafe(no_mangle)]
pub extern "C" fn unsigned_word(v: usize) -> usize {
    v
}

#[unsafe(no_mangle)]
pub extern "C" fn signed_word(v: isize) -> isize {
    v
}

#[repr(C)]
pub struct Words {
    unsigned: usize,
    signed: isize,
}

#[unsafe(no_mangle)]
pub extern "C" fn words(v: Words) -> Words {
    v
}

#[unsafe(no_mangle)]
pub extern "C" fn transform_word(v: usize, cb: extern "C" fn(usize) -> isize) -> isize {
    cb(v)
}

#[unsafe(no_mangle)]
pub extern "C" fn fail_with_error() -> *mut u8 {
    #[cfg(windows)]
    unsafe {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetLastError(code: u32);
        }
        SetLastError(0xdeadbeef);
    }
    #[cfg(unix)]
    unsafe {
        unsafe extern "C" {
            fn close(fd: i32) -> i32;
        }
        close(-1); // EBADF
    }
    std::ptr::null_mut()
}

#[unsafe(no_mangle)]
pub extern "C" fn add(a: i32, b: i32) -> i32 {
    a + b
}

#[unsafe(no_mangle)]
pub extern "C" fn subtract(a: i32, b: i32) -> i32 {
    a - b
}

#[unsafe(no_mangle)]
pub extern "C" fn multiply(a: i32, b: i32) -> i32 {
    a * b
}

#[unsafe(no_mangle)]
pub extern "system" fn invert(value: bool) -> bool {
    !value
}

#[unsafe(no_mangle)]
pub extern "C" fn scale(x: f32, y: f64) -> f64 {
    f64::from(x) * y
}

#[unsafe(no_mangle)]
pub extern "C" fn echo(s: *const c_char) -> *const c_char {
    s
}

#[unsafe(no_mangle)]
pub extern "C" fn null_string() -> *const c_char {
    std::ptr::null()
}

#[unsafe(no_mangle)]
pub extern "C" fn greeting() -> *const c_char {
    c"hello".as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn convert(f: extern "C" fn(u16, u32) -> f32) -> f32 {
    f(u16::MAX, u32::MAX)
}

#[repr(C)]
pub struct Record {
    tag: u8,
    weight: f64,
    delta: i16,
}

#[unsafe(no_mangle)]
pub extern "C" fn adjust(r: Record) -> Record {
    Record {
        tag: r.tag + 1,
        weight: r.weight * 2.0,
        delta: r.delta - 1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn signed(x: i64) -> i64 {
    x
}

#[unsafe(no_mangle)]
pub extern "C" fn unsigned(x: u64) -> u64 {
    x
}

#[unsafe(no_mangle)]
pub extern "C" fn tiny(x: i8) -> i8 {
    x
}

#[unsafe(no_mangle)]
pub extern "C" fn first(p: *const u8) -> u8 {
    if p.is_null() { 0 } else { unsafe { *p } }
}

#[unsafe(no_mangle)]
pub extern "C" fn next_byte(p: *mut u8) -> *mut u8 {
    p.wrapping_add(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn same(a: *const u8, b: *const u8) -> bool {
    a == b
}

#[unsafe(no_mangle)]
pub extern "C" fn store(p: *mut u8, byte: u8) {
    unsafe { *p = byte };
}

#[unsafe(no_mangle)]
pub extern "C" fn twice(x: i32, f: extern "C" fn(i32) -> i32) -> i32 {
    f(f(x))
}

#[unsafe(no_mangle)]
pub extern "C" fn visit(p: *const u8, f: extern "C" fn()) -> u8 {
    f();
    first(p)
}

#[unsafe(no_mangle)]
pub extern "C" fn other_thread(f: extern "C" fn(i32) -> i32) -> i32 {
    std::thread::spawn(move || f(123)).join().unwrap()
}

#[cfg(target_arch = "x86_64")]
#[unsafe(no_mangle)]
pub extern "win64" fn add_win64(a: i32, b: i32) -> i32 {
    a + b
}
