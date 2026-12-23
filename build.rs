use std::env;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;

fn render_icon_rgba(size: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let radius = s * 0.22;
    let center = (s - 1.0) * 0.5;
    let half = s * 0.5 - 0.5;

    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 - center).abs() - (half - radius);
            let dy = (y as f32 - center).abs() - (half - radius);
            let dist = if dx > 0.0 && dy > 0.0 {
                (dx * dx + dy * dy).sqrt() - radius
            } else {
                dx.max(dy) - radius
            };
            if dist <= 0.5 {
                let alpha = ((0.5 - dist).clamp(0.0, 1.0) * 255.0) as u8;
                let idx = ((y * size + x) * 4) as usize;
                rgba[idx] = 24;
                rgba[idx + 1] = 28;
                rgba[idx + 2] = 38;
                rgba[idx + 3] = alpha;
            }
        }
    }

    // Three orange equalizer bars matching the tray & window icon
    let bars = [
        (0.22f32, 0.34, 0.42, 0.78),
        (0.44, 0.56, 0.22, 0.78),
        (0.66, 0.78, 0.32, 0.78),
    ];
    for (x0f, x1f, y0f, y1f) in bars {
        let x0 = (x0f * s).round() as u32;
        let x1 = (x1f * s).round().max((x0 + 1) as f32) as u32;
        let y0 = (y0f * s).round() as u32;
        let y1 = (y1f * s).round().max((y0 + 1) as f32) as u32;
        for y in y0..y1.min(size) {
            for x in x0..x1.min(size) {
                let idx = ((y * size + x) * 4) as usize;
                rgba[idx] = 235;
                rgba[idx + 1] = 110;
                rgba[idx + 2] = 35;
                rgba[idx + 3] = 255;
            }
        }
    }

    rgba
}

fn write_ico(path: &PathBuf) {
    let sizes = [16u32, 32, 48, 64];
    let mut images: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());

    for &sz in &sizes {
        let rgba = render_icon_rgba(sz);
        let and_row_bytes = ((sz + 31) / 32) * 4;
        let xor_size = sz * sz * 4;
        let and_size = and_row_bytes * sz;

        let mut bmp = Vec::with_capacity((40 + xor_size + and_size) as usize);
        // BITMAPINFOHEADER (40 bytes)
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&(sz as i32).to_le_bytes());
        bmp.extend_from_slice(&((sz * 2) as i32).to_le_bytes()); // height * 2 for XOR + AND
        bmp.extend_from_slice(&1u16.to_le_bytes()); // planes
        bmp.extend_from_slice(&32u16.to_le_bytes()); // bpp
        bmp.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        bmp.extend_from_slice(&(xor_size + and_size).to_le_bytes());
        bmp.extend_from_slice(&0i32.to_le_bytes());
        bmp.extend_from_slice(&0i32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());

        // Bottom-up BGRA pixels
        for y in (0..sz).rev() {
            for x in 0..sz {
                let idx = ((y * sz + x) * 4) as usize;
                bmp.push(rgba[idx + 2]); // B
                bmp.push(rgba[idx + 1]); // G
                bmp.push(rgba[idx]); // R
                bmp.push(rgba[idx + 3]); // A
            }
        }
        // AND mask (all 0s; alpha channel handles transparency)
        bmp.resize(bmp.len() + and_size as usize, 0);
        images.push((sz, bmp));
    }

    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());

    let mut offset = 6 + (images.len() as u32) * 16;
    for (sz, bmp) in &images {
        out.push(if *sz >= 256 { 0 } else { *sz as u8 });
        out.push(if *sz >= 256 { 0 } else { *sz as u8 });
        out.push(0); // palette
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bpp
        out.extend_from_slice(&(bmp.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += bmp.len() as u32;
    }
    for (_, bmp) in images {
        out.extend_from_slice(&bmp);
    }

    let mut f = File::create(path).expect("create ico");
    f.write_all(&out).expect("write ico");
}

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
        let ico_path = out_dir.join("rusty-steel.ico");
        write_ico(&ico_path);

        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico_path.to_str().expect("ico path"));
        res.set("ProductName", "Rusty Steel");
        res.set("FileDescription", "Rusty Steel Audio Mixer");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource skipped: {e}");
        }
    }
}
