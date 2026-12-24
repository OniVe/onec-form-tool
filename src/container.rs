//! Контейнер 1С (32-битный, формат EPF/CF): блоки, оглавление, сжатие записей.
//!
//! Внешний файл EPF — контейнер, каждая запись которого является отдельным
//! raw-deflate потоком. Записи-каталоги (например модуль объекта `{uuid}.0`)
//! после распаковки сами являются вложенным контейнером без сжатия.

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use std::collections::HashSet;
use std::io::Read;
use std::io::Write;

const END32: u32 = 0x7fff_ffff;
const PAGE: usize = 0x200;
const BLOCK_HEADER: usize = 31;
/// Лимит размера документа/записи контейнера после распаковки (256 MiB).
pub const MAX_DOCUMENT_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub data: Vec<u8>,
}

/// Прочитать контейнер и вернуть записи в порядке оглавления.
/// `data` записи — содержимое после распаковки raw-deflate.
pub fn read_container(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    read_container_impl(bytes, true)
}

pub fn read_raw_container(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    read_container_impl(bytes, false)
}

fn read_container_impl(bytes: &[u8], decompress: bool) -> Result<Vec<Entry>, String> {
    if bytes.len() < 16 {
        return Err("контейнер: слишком короткий заголовок".into());
    }
    let first = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    if first != END32 {
        return Err(format!(
            "контейнер: неожиданная сигнатура {:08x} (ожидался 32-битный контейнер)",
            first
        ));
    }
    let toc = read_document(bytes, 16)?;
    // Число файлов в заголовке 1С пишет не всегда корректно (например, во
    // вложенном контейнере модуля оно равно 1 при двух записях), поэтому
    // читаем оглавление до маркера END32.
    let mut result = Vec::new();
    for base in (0..toc.len()).step_by(12) {
        let Some(rec) = toc.get(base..base + 12) else {
            return Err(format!(
                "контейнер: оглавление {} байт не кратно 12",
                toc.len()
            ));
        };
        let marker = u32::from_le_bytes(rec[8..12].try_into().unwrap());
        if marker != END32 {
            return Err(format!(
                "контейнер: неожиданный маркер оглавления {marker:08x}"
            ));
        }
        let attr_off = u32::from_le_bytes(toc[base..base + 4].try_into().unwrap()) as usize;
        let data_off = u32::from_le_bytes(toc[base + 4..base + 8].try_into().unwrap()) as usize;
        let desc = read_document(bytes, attr_off)?;
        if desc.len() < 24 {
            return Err("контейнер: короткое описание файла".into());
        }
        let name_bytes = &desc[20..];
        let mut units = Vec::with_capacity(name_bytes.len() / 2);
        for pair in name_bytes.as_chunks::<2>().0 {
            let u = u16::from_le_bytes([pair[0], pair[1]]);
            if u == 0 {
                break;
            }
            units.push(u);
        }
        let name = String::from_utf16(&units)
            .map_err(|e| format!("контейнер: имя файла не UTF-16: {e}"))?;
        let packed = read_document(bytes, data_off)?;
        let data = if decompress {
            inflate(&packed)?
        } else {
            packed
        };
        result.push(Entry { name, data });
    }
    Ok(result)
}

/// Собрать внешний контейнер: каждое содержимое сжимается отдельным raw-deflate
/// потоком и пишется в обычный (несжатый на уровне блоков) контейнер.
pub fn write_epf(entries: &mut [Entry]) -> Result<Vec<u8>, String> {
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let mut packed_entries = Vec::with_capacity(entries.len());
    for e in entries.iter() {
        packed_entries.push(Entry {
            name: e.name.clone(),
            data: deflate(&e.data)?,
        });
    }
    Ok(write_container_impl(
        &packed_entries,
        packed_entries.len() as u32,
        true,
    ))
}

/// Вложенный контейнер модуля (`{uuid}.0`): `info` и `text`. 1С пишет для
/// него компактное оглавление без выравнивания до страницы и count_files=1.
pub fn write_module_container(entries: &[Entry]) -> Vec<u8> {
    write_container_impl(entries, 1, false)
}

fn write_container_impl(entries: &[Entry], count_files: u32, padded_index: bool) -> Vec<u8> {
    let toc_len = entries.len() * 12;
    let first_chunk_len = toc_len.min(PAGE);
    let mut toc_bytes = Vec::with_capacity(toc_len);
    let first_block_payload = if padded_index {
        PAGE.max(first_chunk_len)
    } else {
        first_chunk_len
    };
    let reserve = 16 + BLOCK_HEADER + first_block_payload;
    let mut out = Vec::new();
    out.extend_from_slice(&END32.to_le_bytes());
    out.extend_from_slice(&(PAGE as u32).to_le_bytes());
    out.extend_from_slice(&count_files.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.resize(reserve, 0);

    let mut toc: Vec<(u32, u32)> = Vec::with_capacity(entries.len());
    for e in entries {
        let attr_off = out.len() as u32;
        let mut desc = Vec::with_capacity(20 + e.name.len() * 2 + 4);
        let now = now_100us();
        desc.extend_from_slice(&now.to_le_bytes());
        desc.extend_from_slice(&now.to_le_bytes());
        desc.extend_from_slice(&0i32.to_le_bytes());
        for u in e.name.encode_utf16() {
            desc.extend_from_slice(&u.to_le_bytes());
        }
        desc.extend_from_slice(&[0, 0, 0, 0]);
        write_block(&mut out, &desc, desc.len() as u32, 0, END32);

        let data_off = out.len() as u32;
        write_block(&mut out, &e.data, e.data.len() as u32, PAGE, END32);
        toc.push((attr_off, data_off));
    }

    for (attr, data) in toc {
        toc_bytes.extend_from_slice(&attr.to_le_bytes());
        toc_bytes.extend_from_slice(&data.to_le_bytes());
        toc_bytes.extend_from_slice(&END32.to_le_bytes());
    }
    // Оглавление: первый блок лежит с offset 16, продолжение (если Toc больше
    // страницы) дописывается в конец файла цепочкой блоков по PAGE байт.
    let (first_chunk, rest) = toc_bytes.split_at(first_chunk_len);
    let extra_start = if rest.is_empty() {
        END32
    } else {
        out.len() as u32
    };
    let mut first_block = Vec::new();
    write_block(
        &mut first_block,
        first_chunk,
        toc_bytes.len() as u32,
        first_block_payload,
        extra_start,
    );
    out[16..16 + first_block.len()].copy_from_slice(&first_block);

    let extra_blocks = rest.len().div_ceil(PAGE);
    for i in 0..extra_blocks {
        let chunk = &rest[i * PAGE..((i + 1) * PAGE).min(rest.len())];
        let next = if i + 1 == extra_blocks {
            END32
        } else {
            (out.len() + BLOCK_HEADER + PAGE) as u32
        };
        write_block(&mut out, chunk, 0, PAGE, next);
    }
    out
}

fn write_block(out: &mut Vec<u8>, data: &[u8], doc_size: u32, min_block_size: usize, next: u32) {
    let block_size = data.len().max(min_block_size);
    let header = format!("\r\n{:08x} {:08x} {:08x} \r\n", doc_size, block_size, next);
    debug_assert_eq!(header.len(), BLOCK_HEADER);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(data);
    if data.len() < block_size {
        out.resize(out.len() + block_size - data.len(), 0);
    }
}

struct Block {
    doc_size: usize,
    block_size: usize,
    next: u32,
    data_start: usize,
}

fn read_block_header(bytes: &[u8], offset: usize) -> Result<Block, String> {
    let end = offset
        .checked_add(BLOCK_HEADER)
        .ok_or_else(|| "контейнер: переполнение смещения".to_string())?;
    let h = bytes
        .get(offset..end)
        .ok_or_else(|| format!("контейнер: блок вне файла ({offset})"))?;
    if h[0] != b'\r' || h[1] != b'\n' || h[29] != b'\r' || h[30] != b'\n' {
        return Err(format!("контейнер: плохой заголовок блока ({offset})"));
    }
    let hex = |range: std::ops::Range<usize>| -> Result<u32, String> {
        let s = std::str::from_utf8(&h[range]).map_err(|e| format!("контейнер: {e}"))?;
        u32::from_str_radix(s.trim(), 16)
            .map_err(|e| format!("контейнер: шестнадцатеричный размер блока: {e}"))
    };
    Ok(Block {
        doc_size: hex(2..10)? as usize,
        block_size: hex(11..19)? as usize,
        next: hex(20..28)?,
        data_start: end,
    })
}

fn read_document(bytes: &[u8], offset: usize) -> Result<Vec<u8>, String> {
    let first = read_block_header(bytes, offset)?;
    if first.doc_size > MAX_DOCUMENT_BYTES {
        return Err(format!(
            "контейнер: документ слишком большой ({} байт, лимит {MAX_DOCUMENT_BYTES})",
            first.doc_size
        ));
    }
    let mut left = first.doc_size;
    let mut want = first.block_size.min(left);
    if left > 0 && want == 0 {
        return Err(format!(
            "контейнер: нулевой размер блока в документе (смещение {offset})"
        ));
    }
    // Ёмкость ограничена и лимитом, и фактическим размером входных данных:
    // враждебный doc_size не приводит к огромной аллокации до чтения.
    let mut out = Vec::with_capacity(first.doc_size.min(bytes.len()).min(MAX_DOCUMENT_BYTES));
    let end = first
        .data_start
        .checked_add(want)
        .ok_or_else(|| "контейнер: переполнение данных".to_string())?;
    let data = bytes
        .get(first.data_start..end)
        .ok_or_else(|| "контейнер: данные блока вне файла".to_string())?;
    out.extend_from_slice(data);
    left -= want;
    let mut next = first.next;
    let mut visited = HashSet::new();
    visited.insert(offset);
    while left > 0 {
        if next == END32 {
            return Err(format!(
                "контейнер: документ оборван (осталось {left} байт)"
            ));
        }
        let next_offset = next as usize;
        if !visited.insert(next_offset) {
            return Err(format!(
                "контейнер: цикл в цепочке блоков документа (смещение {next_offset})"
            ));
        }
        let block = read_block_header(bytes, next_offset)?;
        if block.block_size == 0 {
            return Err(format!(
                "контейнер: нулевой размер блока в цепочке (смещение {next_offset})"
            ));
        }
        want = block.block_size.min(left);
        let end = block
            .data_start
            .checked_add(want)
            .ok_or_else(|| "контейнер: переполнение данных".to_string())?;
        let data = bytes
            .get(block.data_start..end)
            .ok_or_else(|| "контейнер: данные блока вне файла".to_string())?;
        out.extend_from_slice(data);
        left -= want;
        next = block.next;
    }
    Ok(out)
}

fn inflate_limited(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let mut dec = DeflateDecoder::new(data).take(limit as u64 + 1);
    let mut out = Vec::new();
    dec.read_to_end(&mut out)
        .map_err(|e| format!("deflate: {e}"))?;
    if out.len() > limit {
        return Err(format!(
            "deflate: распакованный размер превышает лимит {limit} байт"
        ));
    }
    Ok(out)
}

pub fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    inflate_limited(data, MAX_DOCUMENT_BYTES)
}

pub fn deflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).map_err(|e| format!("deflate: {e}"))?;
    enc.finish().map_err(|e| format!("deflate: {e}"))
}

fn now_100us() -> u64 {
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (unix + 62_135_596_800) * 10_000_000
}

/// Прочитать EPF: вернуть записи внешнего контейнера с распакованным содержимым.
pub fn read_epf(path: &std::path::Path) -> Result<Vec<Entry>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    read_container(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    #[test]
    fn container_roundtrip_synthetic() {
        let entries = read_epf(&fixture("Oracle449Nested.epf")).unwrap();
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        for required in ["copyinfo", "root", "version", "versions"] {
            assert!(
                names.contains(&required),
                "нет контейнерной записи {required}"
            );
        }
        assert!(entries.len() >= 7);
        let mut again = entries.clone();
        let built = write_epf(&mut again).unwrap();
        let back = read_container(&built).unwrap();
        assert_eq!(back.len(), entries.len());
        for (a, b) in entries.iter().zip(back.iter()) {
            assert_eq!(a.name, b.name);
            assert_eq!(a.data, b.data);
        }
    }

    fn header(doc_size: u32, block_size: u32, next: u32) -> Vec<u8> {
        format!("\r\n{doc_size:08x} {block_size:08x} {next:08x} \r\n").into_bytes()
    }

    #[test]
    fn document_cycle_and_no_progress_are_rejected_fast() {
        // block_size=0: нет прогресса (цикл по next не нужен).
        let mut bytes = header(100, 0, 0);
        bytes.extend_from_slice(&[0u8; 8]);
        let err = read_document(&bytes, 0).unwrap_err();
        assert!(err.contains("нулевой размер блока"), "{err}");

        // next на себя при block_size > 0.
        let mut bytes = header(100, 4, 0);
        bytes.extend_from_slice(b"abcd");
        let started = std::time::Instant::now();
        let err = read_document(&bytes, 0).unwrap_err();
        assert!(err.contains("цикл"), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(1));

        // Цикл A -> B -> A.
        let off_b = BLOCK_HEADER + 1;
        let mut bytes = header(100, 1, off_b as u32);
        bytes.push(b'a');
        bytes.extend_from_slice(&header(100, 1, 0));
        bytes.push(b'b');
        let err = read_document(&bytes, 0).unwrap_err();
        assert!(err.contains("цикл"), "{err}");
    }

    #[test]
    fn huge_document_size_is_rejected_without_allocation() {
        let mut bytes = header(u32::MAX, 0, END32);
        bytes.extend_from_slice(b"data");
        let err = read_document(&bytes, 0).unwrap_err();
        assert!(err.contains("слишком большой"), "{err}");
        assert!(err.contains(&MAX_DOCUMENT_BYTES.to_string()), "{err}");
    }

    #[test]
    fn inflate_is_bounded_and_roundtrips() {
        let payload = b"hello deflate".to_vec();
        let packed = deflate(&payload).unwrap();
        assert_eq!(inflate(&packed).unwrap(), payload);

        let big = vec![0u8; 4096];
        let packed_big = deflate(&big).unwrap();
        assert!(inflate_limited(&packed_big, big.len()).is_ok());
        let err = inflate_limited(&packed_big, 1024).unwrap_err();
        assert!(err.contains("превышает лимит"), "{err}");
        assert!(err.contains("1024"), "{err}");
    }
}
