//! Tauri build script.
//!
//! The Windows resource icon is synthesized deterministically into `OUT_DIR` (an
//! Obsidian & Brushed Silver 32x32 glyph), so no `.ico` is checked in. The only
//! binary asset is `icons/icon.png` (same glyph, 128x128 RGBA), which
//! `tauri::generate_context!()` embeds as the window icon on non-Windows targets
//! (referenced via `bundle.icon` in `tauri.conf.json`); Windows codegen uses the
//! resource icon produced here instead.

use std::path::PathBuf;

const SIZE: u32 = 32;
// BGRA pixels (ICO bitmaps are little-endian BGRA).
const OBSIDIAN: [u8; 4] = [0x0A, 0x08, 0x07, 0xFF]; // #07080A
const SILVER: [u8; 4] = [0xD2, 0xC8, 0xC0, 0xFF]; // #C0C8D2

fn pixel(x: u32, y: u32) -> [u8; 4] {
    // 1px hairline frame plus a centered silver block.
    let edge = x == 0 || y == 0 || x == SIZE - 1 || y == SIZE - 1;
    let core = (11..21).contains(&x) && (11..21).contains(&y);
    if edge || core {
        SILVER
    } else {
        OBSIDIAN
    }
}

fn synthesize_ico() -> Vec<u8> {
    let xor_len = SIZE * SIZE * 4;
    let and_len = SIZE * SIZE.div_ceil(32) * 4;
    let image_len = 40 + xor_len + and_len;
    let mut ico = Vec::with_capacity((6 + 16 + image_len) as usize);
    // ICONDIR
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    // ICONDIRENTRY: width, height, colors, reserved, planes, bpp, size, offset
    ico.extend_from_slice(&[SIZE as u8, SIZE as u8, 0, 0]);
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&image_len.to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER (height is doubled to account for the AND mask)
    ico.extend_from_slice(&40u32.to_le_bytes());
    ico.extend_from_slice(&SIZE.to_le_bytes());
    ico.extend_from_slice(&(SIZE * 2).to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&0u32.to_le_bytes());
    ico.extend_from_slice(&(xor_len + and_len).to_le_bytes());
    ico.extend_from_slice(&[0u8; 16]);
    // XOR bitmap, bottom-up rows.
    for y in (0..SIZE).rev() {
        for x in 0..SIZE {
            ico.extend_from_slice(&pixel(x, y));
        }
    }
    // AND mask: fully opaque.
    ico.extend(std::iter::repeat_n(0u8, and_len as usize));
    ico
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR")?);
    let icon_path = out_dir.join("sentinel.ico");
    std::fs::write(&icon_path, synthesize_ico())?;

    let windows = tauri_build::WindowsAttributes::new().window_icon_path(&icon_path);
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))?;
    Ok(())
}
