// The Rust GNU toolchain bundles only some Windows import libraries; `shlwapi` (used by
// egui's link opener) is missing. GNU ld can link straight against a DLL, so copy the
// system's shlwapi.dll into the build folder and add it to the link search path.
fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.ends_with("windows-gnu") {
        return;
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let dll = std::path::Path::new(&root).join(r"System32\shlwapi.dll");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    if std::fs::copy(&dll, out.join("shlwapi.dll")).is_ok() {
        println!("cargo:rustc-link-search=native={}", out.display());
    }
    // Explorer and a pinned taskbar button read the icon from the exe file, not from the running window.
    // There is no windres here, so write the COFF resource object ourselves.
    let ico = std::fs::read("assets/egg.ico").expect("assets/egg.ico");
    let obj = out.join("egg-icon.o");
    std::fs::write(&obj, icon_object(&ico)).unwrap();
    println!("cargo:rustc-link-arg-bins={}", obj.display());
    println!("cargo:rerun-if-changed=assets/egg.ico");
    println!("cargo:rerun-if-changed=build.rs");
}

fn u16_at(b: &[u8], i: usize) -> u16 { u16::from_le_bytes([b[i], b[i + 1]]) }
fn u32_at(b: &[u8], i: usize) -> u32 { u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) }

/// A COFF object whose `.rsrc` section holds the .ico's images as RT_ICON 1..n and RT_GROUP_ICON 1.
fn icon_object(ico: &[u8]) -> Vec<u8> {
    let count = u16_at(ico, 4) as usize;
    let mut images = Vec::new();
    let mut group = vec![0, 0, 1, 0];
    group.extend_from_slice(&(count as u16).to_le_bytes());
    for n in 0..count {
        let e = 6 + n * 16;
        let (size, offset) = (u32_at(ico, e + 8) as usize, u32_at(ico, e + 12) as usize);
        images.push(&ico[offset..offset + size]);
        group.extend_from_slice(&ico[e..e + 12]); // width, height, colours, reserved, planes, bit count, size
        group.extend_from_slice(&(n as u16 + 1).to_le_bytes());
    }

    // Resource tree: root (2 types) -> one entry per id -> one language each -> data entry -> data.
    const SUB: u32 = 0x8000_0000;
    let blobs: Vec<&[u8]> = images.iter().copied().chain([&group[..]]).collect();
    let dir_len = |n: usize| 16 + n * 8;
    let icons_at = dir_len(2);
    let group_at = icons_at + dir_len(count);
    let langs_at = group_at + dir_len(1);
    let entries_at = langs_at + blobs.len() * dir_len(1);
    let data_at = entries_at + blobs.len() * 16;
    let mut sec: Vec<u8> = Vec::new();
    let dir = |sec: &mut Vec<u8>, entries: &[(u32, u32)]| {
        sec.extend_from_slice(&[0; 14]);
        sec.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (id, off) in entries {
            sec.extend_from_slice(&id.to_le_bytes());
            sec.extend_from_slice(&off.to_le_bytes());
        }
    };
    let lang = |i: usize| SUB | (langs_at + i * dir_len(1)) as u32;
    dir(&mut sec, &[(3, SUB | icons_at as u32), (14, SUB | group_at as u32)]);
    dir(&mut sec, &(0..count).map(|n| (n as u32 + 1, lang(n))).collect::<Vec<_>>());
    dir(&mut sec, &[(1, lang(count))]);
    for i in 0..blobs.len() {
        dir(&mut sec, &[(0x0409, (entries_at + i * 16) as u32)]);
    }
    let mut relocs = Vec::new();
    let mut at = data_at;
    for data in &blobs {
        relocs.push(sec.len() as u32);
        sec.extend_from_slice(&(at as u32).to_le_bytes()); // section offset; the ADDR32NB relocation makes it an RVA
        sec.extend_from_slice(&(data.len() as u32).to_le_bytes());
        sec.extend_from_slice(&[0; 8]);
        at = (at + data.len() + 7) & !7;
    }
    assert_eq!(sec.len(), data_at);
    for data in &blobs {
        sec.extend_from_slice(data);
        sec.resize((sec.len() + 7) & !7, 0);
    }

    // COFF: file header, one section header, raw data, relocations, one section symbol, empty string table.
    let raw_at = 20 + 40;
    let reloc_at = raw_at + sec.len();
    let sym_at = reloc_at + relocs.len() * 10;
    let mut o = Vec::new();
    for v in [0x8664u16, 1] { o.extend_from_slice(&v.to_le_bytes()); }
    for v in [0u32, sym_at as u32, 1] { o.extend_from_slice(&v.to_le_bytes()); }
    o.extend_from_slice(&[0; 4]);
    o.extend_from_slice(b".rsrc\0\0\0");
    for v in [0u32, 0, sec.len() as u32, raw_at as u32, reloc_at as u32, 0] { o.extend_from_slice(&v.to_le_bytes()); }
    for v in [relocs.len() as u16, 0] { o.extend_from_slice(&v.to_le_bytes()); }
    o.extend_from_slice(&0x4000_0040u32.to_le_bytes()); // initialised data, readable
    o.extend_from_slice(&sec);
    for r in &relocs {
        o.extend_from_slice(&r.to_le_bytes());
        o.extend_from_slice(&0u32.to_le_bytes());
        o.extend_from_slice(&3u16.to_le_bytes()); // IMAGE_REL_AMD64_ADDR32NB
    }
    o.extend_from_slice(b".rsrc\0\0\0");
    o.extend_from_slice(&0u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&0u16.to_le_bytes());
    o.extend_from_slice(&[3, 0]); // static, no aux records
    o.extend_from_slice(&4u32.to_le_bytes());
    o
}
