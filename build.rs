//! Embeds the app icon and version info into the Windows exe, so the shortcut,
//! taskbar, Explorer and the "Installed apps" list show a real app icon.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[path = "src/icon_shape.rs"]
mod icon_shape;

const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon_shape.rs");
    println!("cargo:rerun-if-env-changed=RC");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(rc) = find_rc() else {
        return;
    };
    let Some(out) = std::env::var_os("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let ico = out.join("nyx.ico");
    if fs::write(&ico, make_ico()).is_err() {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let v: Vec<u64> = version.split('.').filter_map(|n| n.parse().ok()).collect();
    let num = |i: usize| v.get(i).copied().unwrap_or(0);
    let text = format!(
        "1 ICON \"nyx.ico\"\n\
         1 VERSIONINFO\n\
         FILEVERSION {},{},{},{}\n\
         PRODUCTVERSION {},{},{},{}\n\
         FILEOS 0x40004L\n\
         FILETYPE 0x1L\n\
         BEGIN\n\
         \x20 BLOCK \"StringFileInfo\"\n\
         \x20 BEGIN\n\
         \x20   BLOCK \"040904B0\"\n\
         \x20   BEGIN\n\
         \x20     VALUE \"CompanyName\", \"Nyx\"\n\
         \x20     VALUE \"FileDescription\", \"Nyx Launcher\"\n\
         \x20     VALUE \"FileVersion\", \"{version}\"\n\
         \x20     VALUE \"InternalName\", \"NyxLauncher\"\n\
         \x20     VALUE \"OriginalFilename\", \"NyxLauncher.exe\"\n\
         \x20     VALUE \"ProductName\", \"Nyx Launcher\"\n\
         \x20     VALUE \"ProductVersion\", \"{version}\"\n\
         \x20   END\n\
         \x20 END\n\
         \x20 BLOCK \"VarFileInfo\"\n\
         \x20 BEGIN\n\
         \x20   VALUE \"Translation\", 0x409, 1200\n\
         \x20 END\n\
         END\n",
        num(0),
        num(1),
        num(2),
        num(3),
        num(0),
        num(1),
        num(2),
        num(3)
    );
    let rc_file = out.join("nyx.rc");
    if fs::write(&rc_file, text).is_err() {
        return;
    }
    let res = out.join("nyx.res");
    let ok = Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res)
        .arg(&rc_file)
        .current_dir(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok && res.is_file() {
        println!("cargo:rustc-link-arg-bins={}", res.display());
    } else {
        println!("cargo:warning=Could not build the icon resource; the exe will have the default icon.");
    }
}

fn find_rc() -> Option<PathBuf> {
    if let Some(rc) = std::env::var_os("RC") {
        let p = PathBuf::from(rc);
        if p.is_file() {
            return Some(p);
        }
    }
    let arch = if cfg!(target_pointer_width = "64") {
        "x64"
    } else {
        "x86"
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(v) = std::env::var_os(var) {
            roots.push(PathBuf::from(v).join("Windows Kits").join("10").join("bin"));
        }
    }
    let mut found: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    for root in roots {
        let Ok(rd) = fs::read_dir(&root) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path().join(arch).join("rc.exe");
            if p.is_file() {
                let key: Vec<u32> = e
                    .file_name()
                    .to_string_lossy()
                    .split('.')
                    .filter_map(|n| n.parse().ok())
                    .collect();
                found.push((key, p));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.pop().map(|(_, p)| p)
}

fn make_ico() -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = SIZES.iter().map(|&s| (s, dib(s))).collect();
    let mut out = Vec::new();
    out.extend(0u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend((images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in &images {
        let b = if *size >= 256 { 0u8 } else { *size as u8 };
        out.push(b);
        out.push(b);
        out.push(0);
        out.push(0);
        out.extend(1u16.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &images {
        out.extend(data);
    }
    out
}

fn dib(size: u32) -> Vec<u8> {
    let n = size as usize;
    let ss: usize = if size <= 32 {
        8
    } else if size <= 128 {
        4
    } else {
        2
    };
    let total = (ss * ss) as f32;
    let mut px = vec![[0u8; 4]; n * n];
    for y in 0..n {
        for x in 0..n {
            let (mut bg, mut fg) = (0u32, 0u32);
            for sy in 0..ss {
                for sx in 0..ss {
                    let fx = (x as f32 + (sx as f32 + 0.5) / ss as f32) * 32.0 / size as f32;
                    let fy = (y as f32 + (sy as f32 + 0.5) / ss as f32) * 32.0 / size as f32;
                    if icon_shape::inside_bg(fx, fy) {
                        if icon_shape::inside_glyph(fx, fy) {
                            fg += 1;
                        } else {
                            bg += 1;
                        }
                    }
                }
            }
            let covered = (bg + fg) as f32;
            if covered == 0.0 {
                continue;
            }
            let a = (covered / total * 255.0).round().clamp(0.0, 255.0) as u8;
            let f = fg as f32 / covered;
            let mix = |lo: f32, hi: f32| ((1.0 - f) * lo + f * hi).round() as u8;
            px[y * n + x] = [mix(6.0, 255.0), mix(6.0, 255.0), mix(8.0, 255.0), a];
        }
    }

    let and_row = (n + 31) / 32 * 4;
    let xor_size = n * n * 4;
    let and_size = and_row * n;
    let mut out = Vec::with_capacity(40 + xor_size + and_size);
    out.extend(40u32.to_le_bytes());
    out.extend((n as i32).to_le_bytes());
    out.extend(((n * 2) as i32).to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(((xor_size + and_size) as u32).to_le_bytes());
    out.extend(0i32.to_le_bytes());
    out.extend(0i32.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    for y in (0..n).rev() {
        for x in 0..n {
            let [r, g, b, a] = px[y * n + x];
            out.extend([b, g, r, a]);
        }
    }
    for y in (0..n).rev() {
        let mut row = vec![0u8; and_row];
        for x in 0..n {
            if px[y * n + x][3] < 128 {
                row[x / 8] |= 1 << (7 - (x % 8));
            }
        }
        out.extend(row);
    }
    out
}
