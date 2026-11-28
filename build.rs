use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/liuflow.ico");
    println!("cargo:rerun-if-changed=assets/windows-icon.s");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let ico = fs::read("assets/liuflow.ico").expect("read assets/liuflow.ico");
    assert!(
        ico.starts_with(&[0, 0, 1, 0]) && ico.len() >= 6,
        "invalid ICO header"
    );
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let directory_end = 6 + count * 16;
    assert!(
        count > 0 && directory_end <= ico.len(),
        "invalid ICO directory"
    );

    // An RT_GROUP_ICON entry stores a 16-bit resource ID instead of the ICO file offset.
    let mut group = ico[..6].to_vec();
    let mut images = Vec::new();
    let mut asm = format!(".set frame_count, {count}\n.macro each_frame emit\n");
    for (index, entry) in ico[6..directory_end].chunks_exact(16).enumerate() {
        let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        assert!(
            offset >= directory_end && size > 0 && size <= ico.len().saturating_sub(offset),
            "invalid ICO frame"
        );
        let id = (index + 1) as u16;
        group.extend_from_slice(&entry[..12]);
        group.extend_from_slice(&id.to_le_bytes());
        images.resize(images.len().next_multiple_of(4), 0);
        writeln!(asm, "\\emit {id}, {}, {size}", images.len()).unwrap();
        images.extend_from_slice(&ico[offset..offset + size]);
    }
    asm.push_str(".endm\n");
    images.resize(images.len().next_multiple_of(4), 0);
    writeln!(
        asm,
        ".set group_offset, {}\n.set group_size, {}",
        images.len(),
        group.len()
    )
    .unwrap();
    images.extend_from_slice(&group);
    asm.push_str(include_str!("assets/windows-icon.s"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out_dir.join("windows-icon.bin"), images).expect("write icon resource data");
    fs::write(out_dir.join("windows-icon.s"), asm).expect("write icon resource assembly");
}
