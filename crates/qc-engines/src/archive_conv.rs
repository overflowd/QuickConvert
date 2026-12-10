//! Tier 1 pure-Rust archive converters (`ZIP`, `7Z`, `TAR`, `TAR.GZ`, plus plain `.gz` sniffing).

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use qc_core::converter::{ConversionError, ConversionJob, Converter, EngineId};
use qc_core::format::Format;
use qc_core::output::{AtomicOutputFile, ConversionOutput};
use sevenz_rust::{Password, SevenZArchiveEntry, SevenZReader, SevenZWriter};
use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tar::{Archive as TarArchive, Builder as TarBuilder, EntryType, Header};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const IN_MEMORY_THRESHOLD_BYTES: usize = 256 * 1024;
const COPY_BUF_SIZE: usize = 64 * 1024;

/// Pure-Rust converter across `ZIP`, `7Z`, `TAR`, and `TAR.GZ` (including plain `.gz` sniffing).
#[derive(Debug, Default, Clone, Copy)]
pub struct Tier1ArchiveConverter;

impl Converter for Tier1ArchiveConverter {
    fn requirement(&self, src: Format, dst: Format) -> Option<EngineId> {
        if src == dst || dst.is_input_only() {
            return None;
        }
        (is_archive(src) && is_archive(dst)).then_some(EngineId::Builtin)
    }

    fn convert(
        &self,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_progress: &dyn Fn(f32),
    ) -> Result<ConversionOutput, ConversionError> {
        check_cancelled(cancel)?;
        let src = Format::from_path(&job.source).ok_or_else(|| {
            ConversionError::InvalidInput(format!(
                "unrecognized archive format for {}",
                job.source.display()
            ))
        })?;
        if self.requirement(src, job.target).is_none() {
            return Err(ConversionError::UnsupportedConversion {
                src,
                dst: job.target,
            });
        }

        on_progress(0.05);
        let mut store = MemberStore::new()?;
        let members = read_archive_members(src, &job.source, &mut store, cancel, on_progress)?;
        check_cancelled(cancel)?;
        on_progress(0.5);

        let staged = AtomicOutputFile::new_near(&job.source, job.target.extension())?;
        write_archive_members(
            job.target,
            &members,
            staged.temp_path(),
            cancel,
            on_progress,
        )?;
        check_cancelled(cancel)?;

        let path = staged.commit()?;
        on_progress(1.0);
        Ok(ConversionOutput::SingleFile(path))
    }
}

fn is_archive(fmt: Format) -> bool {
    matches!(
        fmt,
        Format::Zip | Format::SevenZ | Format::Tar | Format::TarGz
    )
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), ConversionError> {
    if cancel.load(Ordering::Relaxed) {
        Err(ConversionError::Cancelled)
    } else {
        Ok(())
    }
}

enum MemberPayload {
    Dir,
    Bytes(Vec<u8>),
    SpoolFile { path: PathBuf, len: u64 },
}

struct ArchiveMember {
    path: String,
    is_dir: bool,
    payload: MemberPayload,
}

impl ArchiveMember {
    fn len(&self) -> u64 {
        match &self.payload {
            MemberPayload::Dir => 0,
            MemberPayload::Bytes(buf) => buf.len() as u64,
            MemberPayload::SpoolFile { len, .. } => *len,
        }
    }

    fn open_reader(&self) -> Result<Box<dyn Read>, ConversionError> {
        match &self.payload {
            MemberPayload::Dir => Ok(Box::new(std::io::empty())),
            MemberPayload::Bytes(buf) => Ok(Box::new(Cursor::new(buf.clone()))),
            MemberPayload::SpoolFile { path, .. } => {
                Ok(Box::new(BufReader::new(File::open(path)?)))
            }
        }
    }
}

struct MemberStore {
    spool_dir: TempDir,
    next_id: usize,
}

impl MemberStore {
    fn new() -> Result<Self, ConversionError> {
        Ok(Self {
            spool_dir: tempfile::tempdir()?,
            next_id: 0,
        })
    }

    fn store_stream(
        &mut self,
        reader: &mut dyn Read,
        map_read_to_invalid_input: bool,
        cancel: &AtomicBool,
    ) -> Result<MemberPayload, ConversionError> {
        let mut buf = [0u8; COPY_BUF_SIZE];
        let mut mem = Vec::new();
        let mut file_writer: Option<(PathBuf, BufWriter<File>, u64)> = None;

        loop {
            check_cancelled(cancel)?;
            let read_len = match reader.read(&mut buf) {
                Ok(n) => n,
                Err(e) if map_read_to_invalid_input => {
                    return Err(ConversionError::InvalidInput(format!(
                        "corrupt archive entry stream: {e}"
                    )));
                }
                Err(e) => return Err(ConversionError::Io(e)),
            };
            if read_len == 0 {
                break;
            }
            if let Some((_, writer, total)) = file_writer.as_mut() {
                writer.write_all(&buf[..read_len])?;
                *total += read_len as u64;
            } else if mem.len() + read_len <= IN_MEMORY_THRESHOLD_BYTES {
                mem.extend_from_slice(&buf[..read_len]);
            } else {
                let id = self.next_id;
                self.next_id += 1;
                let path = self.spool_dir.path().join(format!("entry-{id}.bin"));
                let mut writer = BufWriter::new(File::create(&path)?);
                writer.write_all(&mem)?;
                writer.write_all(&buf[..read_len])?;
                let total = (mem.len() + read_len) as u64;
                mem.clear();
                mem.shrink_to_fit();
                file_writer = Some((path, writer, total));
            }
        }

        if let Some((path, mut writer, len)) = file_writer {
            writer.flush()?;
            Ok(MemberPayload::SpoolFile { path, len })
        } else {
            Ok(MemberPayload::Bytes(mem))
        }
    }
}

/// Sanitizes an archive member path against Zip-Slip traversal and platform-specific prefixes.
fn sanitize_member_path(raw: &str) -> Result<Option<String>, ConversionError> {
    let mut normalized = raw.replace('\\', "/");

    let bytes = normalized.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/' {
        normalized = normalized[3..].to_string();
    }

    let trimmed = normalized.trim_start_matches('/');
    let mut segments = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ConversionError::InvalidInput(format!(
                "unsafe archive member path traversal: {raw}"
            )));
        }
        if seg
            .chars()
            .any(|c| matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*') || c.is_control())
        {
            return Err(ConversionError::InvalidInput(format!(
                "unsafe characters in archive member path: {raw}"
            )));
        }
        segments.push(seg);
    }

    if segments.is_empty() {
        Ok(None)
    } else {
        Ok(Some(segments.join("/")))
    }
}

fn read_archive_members(
    src: Format,
    source_path: &Path,
    store: &mut MemberStore,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<Vec<ArchiveMember>, ConversionError> {
    match src {
        Format::Zip => read_zip_members(source_path, store, cancel, on_progress),
        Format::SevenZ => read_sevenz_members(source_path, store, cancel, on_progress),
        Format::Tar => {
            let file = File::open(source_path)?;
            if file.metadata()?.len() == 0 {
                return Err(ConversionError::InvalidInput("TAR archive is empty".into()));
            }
            read_tar_members(BufReader::new(file), store, cancel)
        }
        Format::TarGz => read_gz_or_tar_gz_members(source_path, store, cancel, on_progress),
        other => Err(ConversionError::UnsupportedConversion {
            src: other,
            dst: Format::Zip,
        }),
    }
}

fn read_zip_members(
    source_path: &Path,
    store: &mut MemberStore,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<Vec<ArchiveMember>, ConversionError> {
    let file = File::open(source_path)?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .map_err(|e| ConversionError::InvalidInput(format!("invalid ZIP archive: {e}")))?;

    let total = archive.len();
    let mut members = Vec::with_capacity(total);
    for idx in 0..total {
        check_cancelled(cancel)?;
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| ConversionError::InvalidInput(format!("invalid ZIP entry: {e}")))?;
        if entry
            .unix_mode()
            .is_some_and(|mode| (mode & 0o170000) == 0o120000)
        {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|e| ConversionError::InvalidInput(format!("invalid ZIP entry name: {e}")))?
            .into_owned();
        let Some(clean_path) = sanitize_member_path(&raw_name)? else {
            continue;
        };

        if entry.is_dir() {
            members.push(ArchiveMember {
                path: clean_path,
                is_dir: true,
                payload: MemberPayload::Dir,
            });
        } else {
            let payload = store.store_stream(&mut entry, true, cancel)?;
            members.push(ArchiveMember {
                path: clean_path,
                is_dir: false,
                payload,
            });
        }
        if total > 0 {
            on_progress(0.05 + 0.45 * ((idx + 1) as f32 / total as f32));
        }
    }

    Ok(members)
}

fn read_sevenz_members(
    source_path: &Path,
    store: &mut MemberStore,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<Vec<ArchiveMember>, ConversionError> {
    let file = File::open(source_path)?;
    let len = file.metadata()?.len();
    let mut reader = SevenZReader::new(BufReader::new(file), len, Password::empty())
        .map_err(|e| ConversionError::InvalidInput(format!("invalid 7Z archive: {e}")))?;

    let total = reader.archive().files.len();
    let mut processed = 0usize;
    let mut members = Vec::with_capacity(total);
    let mut stored_err: Option<ConversionError> = None;

    let res = reader.for_each_entries(|entry: &SevenZArchiveEntry, entry_reader| {
        processed += 1;
        if cancel.load(Ordering::Relaxed) {
            stored_err = Some(ConversionError::Cancelled);
            return Ok(false);
        }
        if entry.is_anti_item() {
            return Ok(true);
        }
        let clean_path = match sanitize_member_path(entry.name()) {
            Ok(Some(p)) => p,
            Ok(None) => return Ok(true),
            Err(e) => {
                stored_err = Some(e);
                return Ok(false);
            }
        };

        if entry.is_directory() {
            members.push(ArchiveMember {
                path: clean_path,
                is_dir: true,
                payload: MemberPayload::Dir,
            });
        } else {
            match store.store_stream(entry_reader, true, cancel) {
                Ok(payload) => members.push(ArchiveMember {
                    path: clean_path,
                    is_dir: false,
                    payload,
                }),
                Err(e) => {
                    stored_err = Some(e);
                    return Ok(false);
                }
            }
        }
        if total > 0 {
            on_progress(0.05 + 0.45 * (processed.min(total) as f32 / total as f32));
        }
        Ok(true)
    });

    if let Some(err) = stored_err {
        return Err(err);
    }
    res.map_err(|e| ConversionError::InvalidInput(format!("corrupt 7Z archive: {e}")))?;

    Ok(members)
}

fn read_tar_members<R: Read>(
    reader: R,
    store: &mut MemberStore,
    cancel: &AtomicBool,
) -> Result<Vec<ArchiveMember>, ConversionError> {
    let mut archive = TarArchive::new(reader);
    let entries = archive
        .entries()
        .map_err(|e| ConversionError::InvalidInput(format!("invalid TAR archive: {e}")))?;

    let mut members = Vec::new();
    for entry_res in entries {
        check_cancelled(cancel)?;
        let mut entry = entry_res
            .map_err(|e| ConversionError::InvalidInput(format!("corrupt TAR entry: {e}")))?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            continue;
        }
        if !(entry_type.is_dir() || entry_type.is_file() || entry_type == EntryType::Continuous) {
            continue;
        }

        let raw_name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let Some(clean_path) = sanitize_member_path(&raw_name)? else {
            continue;
        };

        if entry_type.is_dir() {
            members.push(ArchiveMember {
                path: clean_path,
                is_dir: true,
                payload: MemberPayload::Dir,
            });
        } else {
            let payload = store.store_stream(&mut entry, true, cancel)?;
            members.push(ArchiveMember {
                path: clean_path,
                is_dir: false,
                payload,
            });
        }
    }

    Ok(members)
}

fn read_gz_or_tar_gz_members(
    source_path: &Path,
    store: &mut MemberStore,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<Vec<ArchiveMember>, ConversionError> {
    let file = File::open(source_path)?;
    let compressed_len = file.metadata()?.len().max(1);
    let mut decoder = GzDecoder::new(BufReader::new(file));
    let mut spooled = tempfile::tempfile()?;

    let mut buf = [0u8; COPY_BUF_SIZE];
    let mut total_len = 0u64;
    loop {
        check_cancelled(cancel)?;
        let n = decoder
            .read(&mut buf)
            .map_err(|e| ConversionError::InvalidInput(format!("invalid gzip stream: {e}")))?;
        if n == 0 {
            break;
        }
        spooled.write_all(&buf[..n])?;
        total_len += n as u64;
        if let Ok(pos) = decoder.get_mut().stream_position() {
            let ratio = (pos as f32 / compressed_len as f32).clamp(0.0, 1.0);
            on_progress(0.05 + 0.35 * ratio);
        }
    }
    spooled.flush()?;
    spooled.seek(SeekFrom::Start(0))?;

    let mut header_buf = [0u8; 512];
    let header_len = if total_len >= 512 {
        spooled.read_exact(&mut header_buf)?;
        512
    } else {
        spooled.read(&mut header_buf)?
    };
    spooled.seek(SeekFrom::Start(0))?;

    if header_len == 512 && looks_like_tar_header(&header_buf, total_len, source_path) {
        return read_tar_members(BufReader::new(spooled), store, cancel);
    }

    let entry_name = derive_plain_gz_entry_name(source_path)?;
    let payload = store.store_stream(&mut spooled, false, cancel)?;
    Ok(vec![ArchiveMember {
        path: entry_name,
        is_dir: false,
        payload,
    }])
}

fn looks_like_tar_header(block: &[u8; 512], total_len: u64, source_path: &Path) -> bool {
    if block.iter().all(|&b| b == 0) {
        let lower = source_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        return (lower.ends_with(".tar.gz") || lower.ends_with(".tgz"))
            && total_len >= 1024
            && total_len.is_multiple_of(512);
    }
    if &block[257..262] == b"ustar" {
        return true;
    }
    verify_tar_checksum(block)
}

fn verify_tar_checksum(block: &[u8; 512]) -> bool {
    let raw_cksum = &block[148..156];
    let cksum_str = std::str::from_utf8(raw_cksum)
        .unwrap_or_default()
        .trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    let Ok(expected) = u32::from_str_radix(cksum_str, 8) else {
        return false;
    };

    let mut sum: u32 = 0;
    for (idx, &byte) in block.iter().enumerate() {
        sum += if (148..156).contains(&idx) {
            u32::from(b' ')
        } else {
            u32::from(byte)
        };
    }
    sum == expected
}

fn derive_plain_gz_entry_name(source_path: &Path) -> Result<String, ConversionError> {
    let raw_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("payload.gz");
    let lower = raw_name.to_ascii_lowercase();
    let stripped = if lower.ends_with(".tar.gz") && raw_name.len() > ".tar.gz".len() {
        &raw_name[..raw_name.len() - ".tar.gz".len()]
    } else if lower.ends_with(".tgz") && raw_name.len() > ".tgz".len() {
        &raw_name[..raw_name.len() - ".tgz".len()]
    } else if lower.ends_with(".gz") && raw_name.len() > ".gz".len() {
        &raw_name[..raw_name.len() - ".gz".len()]
    } else {
        raw_name
    };

    Ok(sanitize_member_path(stripped)?
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "payload".to_string()))
}

fn write_archive_members(
    dst: Format,
    members: &[ArchiveMember],
    dest_path: &Path,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<(), ConversionError> {
    match dst {
        Format::Zip => write_zip_members(members, dest_path, cancel, on_progress),
        Format::SevenZ => write_sevenz_members(members, dest_path, cancel, on_progress),
        Format::Tar => write_tar_members(members, dest_path, cancel, on_progress),
        Format::TarGz => write_targz_members(members, dest_path, cancel, on_progress),
        other => Err(ConversionError::UnsupportedConversion {
            src: Format::Zip,
            dst: other,
        }),
    }
}

fn write_zip_members(
    members: &[ArchiveMember],
    dest_path: &Path,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<(), ConversionError> {
    let file = File::create(dest_path)?;
    let mut writer = ZipWriter::new(BufWriter::new(file));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let total = members.len().max(1);
    for (idx, member) in members.iter().enumerate() {
        check_cancelled(cancel)?;
        if member.is_dir {
            writer
                .add_directory(&member.path, opts)
                .map_err(|e| ConversionError::InvalidInput(format!("ZIP write error: {e}")))?;
        } else {
            writer
                .start_file(&member.path, opts)
                .map_err(|e| ConversionError::InvalidInput(format!("ZIP write error: {e}")))?;
            let mut reader = member.open_reader()?;
            copy_with_cancel(&mut reader, &mut writer, cancel)?;
        }
        on_progress(0.5 + 0.45 * ((idx + 1) as f32 / total as f32));
    }

    let mut inner = writer
        .finish()
        .map_err(|e| ConversionError::InvalidInput(format!("ZIP finish error: {e}")))?;
    inner.flush()?;
    Ok(())
}

fn write_sevenz_members(
    members: &[ArchiveMember],
    dest_path: &Path,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<(), ConversionError> {
    let mut writer = SevenZWriter::create(dest_path)
        .map_err(|e| ConversionError::InvalidInput(format!("7Z create error: {e}")))?;

    let total = members.len().max(1);
    for (idx, member) in members.iter().enumerate() {
        check_cancelled(cancel)?;
        let len = member.len();
        let mut entry = SevenZArchiveEntry::new();
        entry.name = member.path.clone();
        entry.is_directory = member.is_dir;
        entry.has_stream = !member.is_dir && len > 0;
        entry.size = len;

        if member.is_dir || len == 0 {
            writer
                .push_archive_entry::<std::io::Empty>(entry, None)
                .map_err(|e| ConversionError::InvalidInput(format!("7Z write error: {e}")))?;
        } else {
            let reader = member.open_reader()?;
            writer
                .push_archive_entry(entry, Some(reader))
                .map_err(|e| ConversionError::InvalidInput(format!("7Z write error: {e}")))?;
        }
        on_progress(0.5 + 0.45 * ((idx + 1) as f32 / total as f32));
    }

    writer
        .finish()
        .map_err(|e| ConversionError::InvalidInput(format!("7Z finish error: {e}")))?;
    Ok(())
}

fn write_tar_members(
    members: &[ArchiveMember],
    dest_path: &Path,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<(), ConversionError> {
    let file = File::create(dest_path)?;
    let mut builder = TarBuilder::new(BufWriter::new(file));
    append_tar_entries(&mut builder, members, cancel, on_progress)?;
    let mut buf_writer = builder.into_inner()?;
    buf_writer.flush()?;
    Ok(())
}

fn write_targz_members(
    members: &[ArchiveMember],
    dest_path: &Path,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<(), ConversionError> {
    let file = File::create(dest_path)?;
    let gz = GzEncoder::new(BufWriter::new(file), Compression::default());
    let mut builder = TarBuilder::new(gz);
    append_tar_entries(&mut builder, members, cancel, on_progress)?;
    let gz_finished = builder.into_inner()?;
    let mut buf_writer = gz_finished.finish()?;
    buf_writer.flush()?;
    Ok(())
}

fn append_tar_entries<W: Write>(
    builder: &mut TarBuilder<W>,
    members: &[ArchiveMember],
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<(), ConversionError> {
    let total = members.len().max(1);
    for (idx, member) in members.iter().enumerate() {
        check_cancelled(cancel)?;
        let mut header = Header::new_gnu();
        if member.is_dir {
            header.set_entry_type(EntryType::Directory);
            header.set_mode(0o755);
            header.set_size(0);
            builder.append_data(&mut header, &member.path, std::io::empty())?;
        } else {
            header.set_entry_type(EntryType::Regular);
            header.set_mode(0o644);
            header.set_size(member.len());
            let mut reader = member.open_reader()?;
            builder.append_data(&mut header, &member.path, &mut reader)?;
        }
        on_progress(0.5 + 0.45 * ((idx + 1) as f32 / total as f32));
    }
    Ok(())
}

fn copy_with_cancel(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    cancel: &AtomicBool,
) -> Result<(), ConversionError> {
    let mut buf = [0u8; COPY_BUF_SIZE];
    loop {
        check_cancelled(cancel)?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::sanitize_member_path;
    use qc_core::converter::ConversionError;

    #[test]
    fn sanitize_member_path_rejects_ads_and_nested_drive_letters() {
        assert_eq!(
            sanitize_member_path(r"C:\win\ok.txt").unwrap().as_deref(),
            Some("win/ok.txt")
        );
        assert_eq!(
            sanitize_member_path("/leading/ok.txt").unwrap().as_deref(),
            Some("leading/ok.txt")
        );

        for evil in [
            "file.txt:ads",
            "sub/file.txt:Zone.Identifier",
            "C:/D:/evil.txt",
            r"C:C:\foo",
            "C:relative.txt",
            "../../etc/passwd",
            "bad<name>|?*.txt",
            "bad\0name.txt",
        ] {
            let err = sanitize_member_path(evil).unwrap_err();
            assert!(
                matches!(err, ConversionError::InvalidInput(_)),
                "expected InvalidInput for {evil:?}, got {err:?}"
            );
        }
    }
}
