use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use onec_form_tool::bundle::CompiledBundle;

struct CountingAlloc;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let now = CURRENT.fetch_add(layout.size(), Ordering::SeqCst) + layout.size();
            PEAK.fetch_max(now, Ordering::SeqCst);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        CURRENT.fetch_sub(layout.size(), Ordering::SeqCst);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
        let new_ptr = unsafe { self.alloc(new_layout) };
        if !new_ptr.is_null() {
            unsafe {
                std::ptr::copy_nonoverlapping(ptr, new_ptr, layout.size().min(new_size));
                self.dealloc(ptr, layout);
            }
        }
        new_ptr
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

fn measure<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = CURRENT.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let result = f();
    let peak = PEAK.load(Ordering::SeqCst);
    (result, peak.saturating_sub(before))
}

fn sha32(data: &[u8]) -> [u8; 32] {
    let hex = onec_form_tool::bundle::sha256_hex(data);
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
    }
    out
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_i64(out: &mut Vec<u8>, v: i64) {
    put_u64(out, v as u64);
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

fn minimal_bundle(templates: Vec<u8>, attrs_settings: Vec<u8>) -> Vec<u8> {
    let profile_id = "platform-8.3.20";
    let mut layout = Vec::new();
    put_str(&mut layout, "80320");
    put_str(&mut layout, "0");
    put_i64(&mut layout, 216);
    put_i64(&mut layout, 0);
    put_u32(&mut layout, 4);
    put_u32(&mut layout, 49);

    let empty_map = 0u32.to_le_bytes().to_vec();
    let sections_data: Vec<(&str, Vec<u8>)> = vec![
        ("templates", templates),
        ("item_meta", empty_map.clone()),
        ("contexts", empty_map.clone()),
        ("oracle_props", empty_map.clone()),
        ("color_maps", empty_map.clone()),
        ("events", empty_map.clone()),
        ("std_pictures", empty_map.clone()),
        ("std_commands", empty_map.clone()),
        ("attrs_settings", attrs_settings),
        ("profile_layout", layout),
    ];
    let mut payload = Vec::new();
    let mut sections = Vec::new();
    for (name, data) in &sections_data {
        let offset = payload.len() as u32;
        let len = data.len() as u32;
        let sha = sha32(data);
        payload.extend_from_slice(data);
        sections.push((*name, offset, len, sha));
    }

    let mut manifest_body = Vec::new();
    put_u16(&mut manifest_body, 1); // MANIFEST_VERSION
    put_str(&mut manifest_body, "hostile");
    put_str(&mut manifest_body, ">=8.3.20,<8.3.21");
    put_u32(&mut manifest_body, 1); // profiles count
    put_str(&mut manifest_body, profile_id);
    put_str(&mut manifest_body, "8.3.20");
    put_str(&mut manifest_body, ">=8.3.20,<8.3.21");
    put_str(&mut manifest_body, "4/49");
    put_str(&mut manifest_body, "2.13");
    put_u32(&mut manifest_body, 1); // compat count
    put_str(&mut manifest_body, "8.3.20");
    put_u32(&mut manifest_body, 0); // overlays of profile
    put_u32(&mut manifest_body, 0); // overlays count
    put_u32(&mut manifest_body, sections.len() as u32);
    for (name, offset, len, sha) in &sections {
        put_str(&mut manifest_body, profile_id);
        put_str(&mut manifest_body, name);
        put_u32(&mut manifest_body, *offset);
        put_u32(&mut manifest_body, *len);
        manifest_body.extend_from_slice(sha);
    }
    let mut manifest = manifest_body.clone();
    manifest.extend_from_slice(&sha32(&manifest_body));

    let mut out = Vec::new();
    out.extend_from_slice(b"V8FB");
    put_u16(&mut out, 1);
    put_u32(&mut out, manifest.len() as u32);
    put_u32(&mut out, payload.len() as u32);
    out.extend_from_slice(&sha32(&payload));
    out.extend_from_slice(&manifest);
    out.extend_from_slice(&payload);
    out
}

fn hostile_nested_node() -> Vec<u8> {
    let depth = 400usize;
    let mut data = Vec::new();
    for _ in 0..depth {
        data.push(0u8);
        data.extend_from_slice(&0u32.to_le_bytes());
    }
    data.push(1);
    data.extend_from_slice(&0u32.to_le_bytes());
    for i in 0..depth {
        let pos = i * 5 + 1;
        let remaining_after = data.len() - (i * 5 + 5);
        data[pos..pos + 4].copy_from_slice(&(remaining_after as u32).to_le_bytes());
    }
    data
}

#[test]
fn hostile_counts_are_rejected_without_large_preallocation() {
    // Глубоко вложенные списки с большим count на каждом уровне.
    let bundle = minimal_bundle(0u32.to_le_bytes().to_vec(), hostile_nested_node());
    let (result, peak) = measure(|| CompiledBundle::from_bytes(&bundle));
    let err = result.expect_err("hostile AST должен отвергаться");
    assert!(err.contains("конец данных"), "{err}");
    assert!(
        peak < 2_000_000,
        "пик аллокаций {peak} байт: count не должен преаллоцироваться"
    );

    // Большой count в map-секции (templates) при малом фактическом содержимом.
    let mut templates = Vec::new();
    put_u32(&mut templates, 200_000);
    templates.extend(std::iter::repeat_n(0u8, 200_000));
    let empty_node = vec![0u8, 0, 0, 0, 0];
    let bundle = minimal_bundle(templates, empty_node);
    let (result, peak) = measure(|| CompiledBundle::from_bytes(&bundle));
    let err = result.expect_err("hostile map count должен отвергаться");
    assert!(err.contains("дублирующийся ключ"), "{err}");
    assert!(
        peak < 2_000_000,
        "пик аллокаций {peak} байт: count map не должен преаллоцироваться"
    );
}
