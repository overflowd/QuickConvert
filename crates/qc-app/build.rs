use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ICON_REL_PATH: &str = "assets/quickconvert.ico";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON_REL_PATH}");
    println!("cargo:rerun-if-env-changed=QC_FORCE_PURE_RUST_RSRC");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let ico_path = manifest_dir.join(ICON_REL_PATH);
    let obj_path = out_dir.join("quickconvert_icon.o");

    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "x86_64".to_string());
    let is_64bit = arch != "x86";

    let compiled_with_windres = env::var_os("QC_FORCE_PURE_RUST_RSRC").is_none()
        && try_compile_with_windres(&ico_path, &out_dir, &obj_path, is_64bit);

    if !compiled_with_windres {
        let ico_bytes = fs::read(&ico_path).expect("failed to read assets/quickconvert.ico");
        let coff = build_ico_coff_object(&ico_bytes, is_64bit)
            .expect("failed to build pure-Rust COFF icon resource object");
        fs::write(&obj_path, coff).expect("failed to write COFF icon resource object");
    }

    println!("cargo:rustc-link-arg={}", obj_path.display());
}

fn try_compile_with_windres(ico_path: &Path, out_dir: &Path, obj_path: &Path, is_64bit: bool) -> bool {
    let pkg_version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let (major, minor, patch) = parse_version_triple(&pkg_version);

    let rc_path = out_dir.join("quickconvert.rc");
    let escaped_ico = ico_path.to_string_lossy().replace('\\', "/");
    let rc_contents = format!(
        r#"#pragma code_page(65001)
1 ICON "{escaped_ico}"

1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Atalay Çelik\0"
            VALUE "FileDescription", "QuickConvert - Right-Click File Converter\0"
            VALUE "FileVersion", "{pkg_version}\0"
            VALUE "InternalName", "quickconvert\0"
            VALUE "LegalCopyright", "Copyright (c) 2026 Atalay Çelik (MIT License)\0"
            VALUE "OriginalFilename", "quickconvert.exe\0"
            VALUE "ProductName", "QuickConvert\0"
            VALUE "ProductVersion", "{pkg_version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );
    if fs::write(&rc_path, rc_contents).is_err() {
        return false;
    }

    let target_flag = if is_64bit { "pe-x86-64" } else { "pe-i386" };
    let candidates = if is_64bit {
        ["x86_64-w64-mingw32-windres", "windres"]
    } else {
        ["i686-w64-mingw32-windres", "windres"]
    };

    for tool in candidates {
        let status = Command::new(tool)
            .arg("-F")
            .arg(target_flag)
            .arg("-O")
            .arg("coff")
            .arg("-i")
            .arg(&rc_path)
            .arg("-o")
            .arg(obj_path)
            .status();
        if matches!(status, Ok(s) if s.success()) && obj_path.is_file() {
            return true;
        }
    }
    false
}

fn parse_version_triple(version: &str) -> (u16, u16, u16) {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

/// Builds a standalone Win32 COFF `.o` object containing a `.rsrc` section with
/// `RT_ICON` (type 3) entries and `RT_GROUP_ICON` ID `1` (type 14, resolved as `"exe,0"`).
fn build_ico_coff_object(ico: &[u8], is_64bit: bool) -> Result<Vec<u8>, String> {
    if ico.len() < 6 {
        return Err("ICO file too short".to_string());
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let icon_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || icon_type != 1 || count == 0 {
        return Err("invalid ICO header".to_string());
    }
    let dir_end = 6 + count * 16;
    if ico.len() < dir_end {
        return Err("truncated ICO directory".to_string());
    }

    let mut entries: Vec<([u8; 12], &[u8])> = Vec::with_capacity(count);
    for i in 0..count {
        let base = 6 + i * 16;
        let mut prefix = [0u8; 12];
        prefix.copy_from_slice(&ico[base..base + 12]);
        let bytes_in_res = u32::from_le_bytes(ico[base + 8..base + 12].try_into().unwrap()) as usize;
        let img_off = u32::from_le_bytes(ico[base + 12..base + 16].try_into().unwrap()) as usize;
        let img_end = img_off
            .checked_add(bytes_in_res)
            .ok_or_else(|| "ICO image offset overflow".to_string())?;
        if img_end > ico.len() {
            return Err("ICO image payload out of bounds".to_string());
        }
        entries.push((prefix, &ico[img_off..img_end]));
    }

    let mut group_payload = Vec::with_capacity(6 + count * 14);
    group_payload.extend_from_slice(&0u16.to_le_bytes());
    group_payload.extend_from_slice(&1u16.to_le_bytes());
    group_payload.extend_from_slice(&(count as u16).to_le_bytes());
    for (idx, (prefix, _)) in entries.iter().enumerate() {
        group_payload.extend_from_slice(prefix);
        group_payload.extend_from_slice(&((idx + 1) as u16).to_le_bytes());
    }

    let rsrc_root_len = 16 + 2 * 8; // 32 bytes
    let type3_dir_off = rsrc_root_len;
    let type3_dir_len = 16 + count * 8;
    let icon_lang_dirs_off = type3_dir_off + type3_dir_len;
    let icon_lang_dir_len = 16 + 8; // 24 bytes each
    let type14_dir_off = icon_lang_dirs_off + count * icon_lang_dir_len;
    let type14_dir_len = 16 + 8; // 24 bytes
    let grp_lang_dir_off = type14_dir_off + type14_dir_len;
    let grp_lang_dir_len = 16 + 8; // 24 bytes
    let data_entries_off = grp_lang_dir_off + grp_lang_dir_len;
    let data_entries_len = (count + 1) * 16;
    let payloads_start = align4(data_entries_off + data_entries_len);

    let mut payload_offsets = Vec::with_capacity(count + 1);
    let mut cursor = payloads_start;
    for (_, payload) in &entries {
        payload_offsets.push((cursor, payload.len()));
        cursor = align4(cursor + payload.len());
    }
    let grp_payload_off = cursor;
    payload_offsets.push((grp_payload_off, group_payload.len()));
    let rsrc_total_len = align4(grp_payload_off + group_payload.len());

    let mut rsrc = vec![0u8; rsrc_total_len];

    // Root directory: Type 3 (RT_ICON) and Type 14 (RT_GROUP_ICON)
    write_dir_header(&mut rsrc[0..16], 0, 2);
    write_dir_entry(&mut rsrc[16..24], 3, 0x8000_0000 | type3_dir_off as u32);
    write_dir_entry(&mut rsrc[24..32], 14, 0x8000_0000 | type14_dir_off as u32);

    // Type 3 directory
    write_dir_header(&mut rsrc[type3_dir_off..type3_dir_off + 16], 0, count as u16);
    for i in 0..count {
        let entry_off = type3_dir_off + 16 + i * 8;
        let lang_off = icon_lang_dirs_off + i * icon_lang_dir_len;
        write_dir_entry(
            &mut rsrc[entry_off..entry_off + 8],
            (i + 1) as u32,
            0x8000_0000 | lang_off as u32,
        );

        let data_off = data_entries_off + i * 16;
        write_dir_header(&mut rsrc[lang_off..lang_off + 16], 0, 1);
        write_dir_entry(&mut rsrc[lang_off + 16..lang_off + 24], 0x0409, data_off as u32);
    }

    // Type 14 directory (group ID = 1)
    write_dir_header(&mut rsrc[type14_dir_off..type14_dir_off + 16], 0, 1);
    write_dir_entry(
        &mut rsrc[type14_dir_off + 16..type14_dir_off + 24],
        1,
        0x8000_0000 | grp_lang_dir_off as u32,
    );
    let grp_data_off = data_entries_off + count * 16;
    write_dir_header(&mut rsrc[grp_lang_dir_off..grp_lang_dir_off + 16], 0, 1);
    write_dir_entry(
        &mut rsrc[grp_lang_dir_off + 16..grp_lang_dir_off + 24],
        0x0409,
        grp_data_off as u32,
    );

    // Leaf IMAGE_RESOURCE_DATA_ENTRY entries + relocation targets
    let mut reloc_offsets = Vec::with_capacity(count + 1);
    for (i, &(p_off, p_len)) in payload_offsets.iter().enumerate() {
        let d_off = data_entries_off + i * 16;
        rsrc[d_off..d_off + 4].copy_from_slice(&(p_off as u32).to_le_bytes());
        rsrc[d_off + 4..d_off + 8].copy_from_slice(&(p_len as u32).to_le_bytes());
        reloc_offsets.push(d_off as u32);
    }

    // Payloads
    for (i, (_, payload)) in entries.iter().enumerate() {
        let (p_off, p_len) = payload_offsets[i];
        rsrc[p_off..p_off + p_len].copy_from_slice(payload);
    }
    rsrc[grp_payload_off..grp_payload_off + group_payload.len()].copy_from_slice(&group_payload);

    // Assemble COFF object
    let machine: u16 = if is_64bit { 0x8664 } else { 0x014c };
    let reloc_type: u16 = if is_64bit { 0x0003 } else { 0x0007 }; // ADDR32NB / DIR32NB
    let ptr_raw_data: u32 = 20 + 40;
    let ptr_relocs: u32 = ptr_raw_data + rsrc.len() as u32;
    let ptr_symtab: u32 = ptr_relocs + (reloc_offsets.len() * 10) as u32;

    let mut coff = Vec::with_capacity(ptr_symtab as usize + 18 + 4);
    // IMAGE_FILE_HEADER (20 bytes)
    coff.extend_from_slice(&machine.to_le_bytes());
    coff.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    coff.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    coff.extend_from_slice(&ptr_symtab.to_le_bytes());
    coff.extend_from_slice(&1u32.to_le_bytes()); // NumberOfSymbols
    coff.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    coff.extend_from_slice(&0u16.to_le_bytes()); // Characteristics

    // IMAGE_SECTION_HEADER ".rsrc" (40 bytes)
    coff.extend_from_slice(b".rsrc\0\0\0");
    coff.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize
    coff.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    coff.extend_from_slice(&(rsrc.len() as u32).to_le_bytes());
    coff.extend_from_slice(&ptr_raw_data.to_le_bytes());
    coff.extend_from_slice(&ptr_relocs.to_le_bytes());
    coff.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    coff.extend_from_slice(&(reloc_offsets.len() as u16).to_le_bytes());
    coff.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    // IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_ALIGN_4BYTES | IMAGE_SCN_MEM_READ
    coff.extend_from_slice(&0x4030_0040u32.to_le_bytes());

    coff.extend_from_slice(&rsrc);

    // IMAGE_RELOCATION records (10 bytes each)
    for rel_off in reloc_offsets {
        coff.extend_from_slice(&rel_off.to_le_bytes());
        coff.extend_from_slice(&0u32.to_le_bytes()); // SymbolTableIndex 0 (".rsrc")
        coff.extend_from_slice(&reloc_type.to_le_bytes());
    }

    // IMAGE_SYMBOL for ".rsrc" (18 bytes)
    coff.extend_from_slice(b".rsrc\0\0\0");
    coff.extend_from_slice(&0u32.to_le_bytes()); // Value
    coff.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber (1-based)
    coff.extend_from_slice(&0u16.to_le_bytes()); // Type
    coff.push(3); // IMAGE_SYM_CLASS_STATIC
    coff.push(0); // NumberOfAuxSymbols

    // Empty COFF string table (4-byte length = 4)
    coff.extend_from_slice(&4u32.to_le_bytes());

    Ok(coff)
}

fn write_dir_header(buf: &mut [u8], named_entries: u16, id_entries: u16) {
    buf[12..14].copy_from_slice(&named_entries.to_le_bytes());
    buf[14..16].copy_from_slice(&id_entries.to_le_bytes());
}

fn write_dir_entry(buf: &mut [u8], id: u32, offset_to_data: u32) {
    buf[0..4].copy_from_slice(&id.to_le_bytes());
    buf[4..8].copy_from_slice(&offset_to_data.to_le_bytes());
}

fn align4(val: usize) -> usize {
    (val + 3) & !3
}
