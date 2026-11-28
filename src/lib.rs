//! WASM entry points. Coordinates are in the pixel space of the frames passed in.

mod detect;

pub use detect::{refine_edge, analyze_frames, Analysis};

const OUT_LEN: usize = 12;

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let size = len.max(1);
    let Ok(layout) = std::alloc::Layout::from_size_align(size, 16) else {
        return std::ptr::null_mut();
    };
    unsafe { std::alloc::alloc(layout) }
}

#[no_mangle]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, len: usize) {
    if ptr.is_null() {
        return;
    }
    let size = len.max(1);
    let Ok(layout) = std::alloc::Layout::from_size_align(size, 16) else {
        return;
    };
    unsafe { std::alloc::dealloc(ptr, layout) }
}

/// `frames` is `count` tightly packed RGBA images of `width` × `height`.
/// Writes 12 u32s: x, y, width, height, bar_px, suggested_bar_px,
/// confidence (0–1000), is_screen, content_x, content_y, content_w, content_h.
/// Crop fields are the automatic result. When `is_screen` is 0 the crop is the
/// full frame, and content_* plus suggested_bar_px still describe the guess.
#[no_mangle]
pub unsafe extern "C" fn analyze(
    ptr: *const u8,
    width: u32,
    height: u32,
    count: u32,
    out: *mut u32,
) {
    let fallback = Analysis::full(width, height);
    let result = if ptr.is_null() || out.is_null() || width < 2 || height < 2 || count == 0 {
        fallback
    } else {
        let count = count.min(8) as usize;
        let frame_bytes = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        let need = frame_bytes.saturating_mul(count);
        if frame_bytes == 0 || need == 0 {
            fallback
        } else {
            let bytes = unsafe { std::slice::from_raw_parts(ptr, need) };
            let frames: Vec<&[u8]> = (0..count)
                .map(|i| &bytes[i * frame_bytes..(i + 1) * frame_bytes])
                .collect();
            analyze_frames(&frames, width as usize, height as usize)
        }
    };
    write_out(out, &result);
}

/// Snap `guess_y` to the strongest horizontal edge within `radius` rows.
#[no_mangle]
pub unsafe extern "C" fn refine_cut(
    ptr: *const u8,
    width: u32,
    height: u32,
    x: u32,
    region_w: u32,
    guess_y: u32,
    radius: u32,
) -> u32 {
    if ptr.is_null() || width < 2 || height < 2 || region_w == 0 {
        return guess_y;
    }
    let need = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    if need == 0 {
        return guess_y;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, need) };
    refine_edge(
        bytes,
        width as usize,
        height as usize,
        x as usize,
        region_w as usize,
        guess_y as usize,
        radius as usize,
    ) as u32
}

fn write_out(out: *mut u32, a: &Analysis) {
    if out.is_null() {
        return;
    }
    let values = [
        a.x,
        a.y,
        a.width,
        a.height,
        a.bar_px,
        a.suggested_bar_px,
        a.confidence,
        u32::from(a.is_screen),
        a.content_x,
        a.content_y,
        a.content_w,
        a.content_h,
    ];
    unsafe {
        std::ptr::copy_nonoverlapping(values.as_ptr(), out, OUT_LEN);
    }
}
