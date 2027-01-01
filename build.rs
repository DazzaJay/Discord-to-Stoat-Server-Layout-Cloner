use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let obj_out = out_dir.join("app_icon.o");

    for tool in ["llvm-windres", "x86_64-w64-mingw32-windres", "windres"] {
        if let Ok(status) = Command::new(tool)
            .args(["assets/app.rc", "-O", "coff", "-o"])
            .arg(&obj_out)
            .status()
        {
            if status.success() {
                println!("cargo:rustc-link-arg-bins={}", obj_out.display());
                return;
            }
        }
    }

    let res_out = out_dir.join("app_icon.res");
    if let Ok(status) = Command::new("llvm-rc")
        .args(["/fo"])
        .arg(&res_out)
        .arg("assets/app.rc")
        .status()
    {
        if status.success() {
            println!("cargo:rustc-link-arg-bins={}", res_out.display());
            return;
        }
    }

    // Pure-Rust fallback: emit a valid COFF object containing .rsrc$01 and .rsrc$02
    // so the Windows .exe always gets its RT_ICON + RT_GROUP_ICON resource even without rc.exe/windres.
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if let Err(e) = emit_ico_coff(Path::new("assets/icon.ico"), &obj_out, &target_arch) {
        println!("cargo:warning=Failed generating embedded .exe icon resource: {e}");
    } else {
        println!("cargo:rustc-link-arg-bins={}", obj_out.display());
    }
}

fn emit_ico_coff(ico_path: &Path, out_path: &Path, target_arch: &str) -> Result<(), String> {
    let ico = fs::read(ico_path).map_err(|e| format!("read {}: {e}", ico_path.display()))?;
    if ico.len() < 6 {
        return Err("ICO file too small".to_string());
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 {
        return Err("Invalid ICO header".to_string());
    }
    if ico.len() < 6 + count * 16 {
        return Err("Truncated ICO directory".to_string());
    }

    // Build RT_GROUP_ICON (GRPICONDIR + count * GRPICONDIRENTRY, 6 + count * 14 bytes)
    let mut group_data = Vec::with_capacity(6 + count * 14);
    group_data.extend_from_slice(&ico[0..6]);

    let mut icon_slices: Vec<(u16, &[u8])> = Vec::with_capacity(count);
    for i in 0..count {
        let dir = &ico[6 + i * 16..6 + (i + 1) * 16];
        let bytes_in_res = u32::from_le_bytes([dir[8], dir[9], dir[10], dir[11]]) as usize;
        let image_offset = u32::from_le_bytes([dir[12], dir[13], dir[14], dir[15]]) as usize;
        let end = image_offset
            .checked_add(bytes_in_res)
            .ok_or("ICO image offset overflow")?;
        if end > ico.len() {
            return Err(format!("ICO entry {i} out of bounds"));
        }
        let icon_id = (i + 1) as u16;
        icon_slices.push((icon_id, &ico[image_offset..end]));

        group_data.extend_from_slice(&dir[0..12]);
        group_data.extend_from_slice(&icon_id.to_le_bytes());
    }

    // Assemble .rsrc$02 (raw payloads padded to 4-byte alignment)
    let mut rsrc02 = Vec::new();
    let mut payload_offsets: Vec<(u32, u32)> = Vec::with_capacity(count + 1);
    for (_, slice) in &icon_slices {
        let off = rsrc02.len() as u32;
        rsrc02.extend_from_slice(slice);
        while rsrc02.len() % 4 != 0 {
            rsrc02.push(0);
        }
        payload_offsets.push((off, slice.len() as u32));
    }
    let group_off = rsrc02.len() as u32;
    rsrc02.extend_from_slice(&group_data);
    while rsrc02.len() % 4 != 0 {
        rsrc02.push(0);
    }
    payload_offsets.push((group_off, group_data.len() as u32));

    // Build .rsrc$01:
    // Root directory: 2 type entries -> RT_ICON (3), RT_GROUP_ICON (14)
    // Type 3 (RT_ICON): `count` name/id entries -> IDs 1..=count -> Language 1033 (0x0409)
    // Type 14 (RT_GROUP_ICON): 1 name/id entry -> ID 1 -> Language 1033 (0x0409)
    let mut rsrc01 = Vec::new();
    let mut relocs: Vec<(u32, u32)> = Vec::new(); // (offset_in_rsrc01, symbol_index)

    // Root dir: 16 + 2 * 8 = 32 bytes
    let root_off = 0u32;
    let type_icon_dir_off = 32u32;
    let type_icon_dir_size = 16 + (count as u32) * 8;
    let type_group_dir_off = type_icon_dir_off + type_icon_dir_size;
    let type_group_dir_size = 16 + 8;

    let lang_dirs_start = type_group_dir_off + type_group_dir_size;
    let lang_dir_size = 16 + 8; // 24 bytes each
    let total_leaf_count = count + 1;
    let data_entries_start = lang_dirs_start + (total_leaf_count as u32) * lang_dir_size;

    // 1. Root dir
    let _ = root_off;
    push_dir_header(&mut rsrc01, 0, 2);
    push_dir_entry(&mut rsrc01, 3, 0x8000_0000 | type_icon_dir_off);
    push_dir_entry(&mut rsrc01, 14, 0x8000_0000 | type_group_dir_off);

    // 2. Type 3 (RT_ICON) dir
    push_dir_header(&mut rsrc01, 0, count as u16);
    for (idx, (icon_id, _)) in icon_slices.iter().enumerate() {
        let l_off = lang_dirs_start + (idx as u32) * lang_dir_size;
        push_dir_entry(&mut rsrc01, *icon_id as u32, 0x8000_0000 | l_off);
    }

    // 3. Type 14 (RT_GROUP_ICON) dir
    push_dir_header(&mut rsrc01, 0, 1);
    let group_lang_off = lang_dirs_start + (count as u32) * lang_dir_size;
    push_dir_entry(&mut rsrc01, 1, 0x8000_0000 | group_lang_off);

    // 4. Language directories (all 0x0409)
    for leaf_idx in 0..total_leaf_count {
        let data_entry_off = data_entries_start + (leaf_idx as u32) * 16;
        push_dir_header(&mut rsrc01, 0, 1);
        push_dir_entry(&mut rsrc01, 0x0409, data_entry_off);
    }

    // 5. Data entries (16 bytes each) + relocations to .rsrc$02 symbols
    // Symbols: sym 0 = .rsrc$01, sym 1 = .rsrc$02, sym 2.. = $R000000, $R000001...
    for (leaf_idx, (_off, size)) in payload_offsets.iter().enumerate() {
        let offset_to_data_pos = rsrc01.len() as u32;
        rsrc01.extend_from_slice(&0u32.to_le_bytes()); // patched via ADDR32NB relocation
        rsrc01.extend_from_slice(&size.to_le_bytes());
        rsrc01.extend_from_slice(&0u32.to_le_bytes()); // CodePage
        rsrc01.extend_from_slice(&0u32.to_le_bytes()); // Reserved
        relocs.push((offset_to_data_pos, (2 + leaf_idx) as u32));
    }

    let (machine, reloc_type): (u16, u16) = match target_arch {
        "x86_64" => (0x8664, 0x0003),  // IMAGE_FILE_MACHINE_AMD64, IMAGE_REL_AMD64_ADDR32NB
        "x86" => (0x014c, 0x0007),     // IMAGE_FILE_MACHINE_I386, IMAGE_REL_I386_DIR32NB
        "aarch64" => (0xaa64, 0x0002), // IMAGE_FILE_MACHINE_ARM64, IMAGE_REL_ARM64_ADDR32NB
        other => return Err(format!("Unsupported target arch for COFF resource: {other}")),
    };

    // Assemble COFF object:
    // Header (20) + 2 Section headers (80) = 100
    let rsrc01_ptr = 100u32;
    let relocs_ptr = rsrc01_ptr + rsrc01.len() as u32;
    let rsrc02_ptr = relocs_ptr + (relocs.len() as u32) * 10;
    let symtab_ptr = rsrc02_ptr + rsrc02.len() as u32;
    let num_syms = (2 + payload_offsets.len()) as u32;

    let mut coff = Vec::new();
    // IMAGE_FILE_HEADER
    coff.extend_from_slice(&machine.to_le_bytes());
    coff.extend_from_slice(&2u16.to_le_bytes()); // NumberOfSections
    coff.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    coff.extend_from_slice(&symtab_ptr.to_le_bytes());
    coff.extend_from_slice(&num_syms.to_le_bytes());
    coff.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    coff.extend_from_slice(&0x0104u16.to_le_bytes()); // LINE_NUMS_STRIPPED | 32BIT_MACHINE (standard cvtres flags)

    // Section 1: .rsrc$01
    // Characteristics: CNT_INITIALIZED_DATA (0x40) | MEM_READ (0x40000000) | ALIGN_4BYTES (0x00300000)
    push_section_header(
        &mut coff,
        b".rsrc$01",
        rsrc01.len() as u32,
        rsrc01_ptr,
        relocs_ptr,
        relocs.len() as u16,
        0x4030_0040,
    );
    // Section 2: .rsrc$02
    push_section_header(
        &mut coff,
        b".rsrc$02",
        rsrc02.len() as u32,
        rsrc02_ptr,
        0,
        0,
        0x4030_0040,
    );

    // Raw data + relocations
    coff.extend_from_slice(&rsrc01);
    for (va_off, sym_idx) in &relocs {
        coff.extend_from_slice(&va_off.to_le_bytes());
        coff.extend_from_slice(&sym_idx.to_le_bytes());
        coff.extend_from_slice(&reloc_type.to_le_bytes());
    }
    coff.extend_from_slice(&rsrc02);

    // Symbol table (18 bytes per symbol)
    // Sym 0: .rsrc$01 (section 1, STATIC)
    push_symbol(&mut coff, b".rsrc$01", 0, 1, 3);
    // Sym 1: .rsrc$02 (section 2, STATIC)
    push_symbol(&mut coff, b".rsrc$02", 0, 2, 3);
    // Payload symbols in section 2
    for (idx, (off, _)) in payload_offsets.iter().enumerate() {
        let name_str = format!("$R{idx:06}");
        let mut name8 = [0u8; 8];
        let bytes = name_str.as_bytes();
        let n = bytes.len().min(8);
        name8[..n].copy_from_slice(&bytes[..n]);
        push_symbol(&mut coff, &name8, *off, 2, 3);
    }

    // Empty string table (4-byte length = 4)
    coff.extend_from_slice(&4u32.to_le_bytes());

    fs::write(out_path, &coff).map_err(|e| format!("write {}: {e}", out_path.display()))?;
    Ok(())
}

fn push_dir_header(buf: &mut Vec<u8>, named: u16, ids: u16) {
    buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    buf.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    buf.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
    buf.extend_from_slice(&named.to_le_bytes());
    buf.extend_from_slice(&ids.to_le_bytes());
}

fn push_dir_entry(buf: &mut Vec<u8>, name_or_id: u32, offset_to_data: u32) {
    buf.extend_from_slice(&name_or_id.to_le_bytes());
    buf.extend_from_slice(&offset_to_data.to_le_bytes());
}

fn push_section_header(
    buf: &mut Vec<u8>,
    name: &[u8; 8],
    size: u32,
    raw_ptr: u32,
    reloc_ptr: u32,
    num_relocs: u16,
    characteristics: u32,
) {
    buf.extend_from_slice(name);
    buf.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize
    buf.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    buf.extend_from_slice(&size.to_le_bytes());
    buf.extend_from_slice(&raw_ptr.to_le_bytes());
    buf.extend_from_slice(&reloc_ptr.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    buf.extend_from_slice(&num_relocs.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    buf.extend_from_slice(&characteristics.to_le_bytes());
}

fn push_symbol(buf: &mut Vec<u8>, name: &[u8; 8], value: u32, section_num: i16, storage_class: u8) {
    buf.extend_from_slice(name);
    buf.extend_from_slice(&value.to_le_bytes());
    buf.extend_from_slice(&section_num.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // Type
    buf.push(storage_class);
    buf.push(0); // NumberOfAuxSymbols
}
