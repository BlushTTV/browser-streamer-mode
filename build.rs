//! Erzeugt das Programmsymbol und bindet es in die EXE ein.
#[path = "src/icon.rs"]
mod icon;

/// Ohne die Angabe "für Windows 10/11" verbietet Windows den Balken im Browser-Fenster.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v2"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon.rs");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let sizes = [16usize, 20, 24, 32, 40, 48, 64, 256];
    let (mut dir, mut data) = (vec![0u8, 0, 1, 0, sizes.len() as u8, 0], Vec::new());
    for n in sizes {
        let px = icon::draw(n, true);
        let mut img: Vec<u8> = Vec::new();
        for v in [40u32, n as u32, 2 * n as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            img.extend(v.to_le_bytes());
        }
        for row in px.chunks(n).rev() {
            row.iter().for_each(|p| img.extend(p.to_le_bytes()));
        }
        img.extend(vec![0u8; n.div_ceil(32) * 4 * n]);
        dir.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        dir.extend((img.len() as u32).to_le_bytes());
        dir.extend(((6 + 16 * sizes.len() + data.len()) as u32).to_le_bytes());
        data.extend(img);
    }
    dir.extend(data);
    std::fs::write(out.join("a.ico"), dir).unwrap();
    std::fs::write(out.join("a.rc"), "1 ICON \"a.ico\"\n").unwrap();
    std::fs::write(out.join("m.manifest"), MANIFEST).unwrap();
    std::fs::write(out.join("m.rc"), "1 24 \"m.manifest\"\n").unwrap();
    let windres = |from: &str, to: &str| {
        let ok = std::process::Command::new("windres").args([from, to]).current_dir(&out).status().is_ok_and(|s| s.success());
        assert!(ok, "windres (gehört zu MinGW/WinLibs) wird zum Bauen gebraucht");
    };
    windres("a.rc", "a.o");
    // gcc hängt sonst sein eigenes default-manifest.o an; unseres liegt im zuerst durchsuchten Ordner
    windres("m.rc", "default-manifest.o");
    println!("cargo:rustc-link-arg-bins={}", out.join("a.o").display());
    println!("cargo:rustc-link-arg-bins=-B{}", out.display());
}