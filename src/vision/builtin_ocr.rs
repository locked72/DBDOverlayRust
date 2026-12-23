use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rten::{Model, RunOptions, ThreadPool};
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use windows::Win32::Security::Cryptography::{
    BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData, BCRYPT_HASH_HANDLE,
    BCRYPT_SHA256_ALG_HANDLE,
};

use crate::capture::Frame;
use super::{resize_bgra, OcrLine};

/// Verified Apache-2.0 PaddleOCR ONNX model manifest (`det_v3` + PP-OCRv5 East Slavic RU/EN `rec`).
/// Total download size: ~9.82 MB (downloaded ONCE only when native Windows OCR is unavailable
/// or explicitly requested by the user).
struct ModelFileSpec {
    filename: &'static str,
    size: u64,
    sha256: &'static str,
    urls: &'static [&'static str],
}

const MODEL_FILES: &[ModelFileSpec] = &[
    ModelFileSpec {
        filename: "det_v3.onnx",
        size: 2_429_873,
        sha256: "ee40e80071ba3a320d4efda75f3e22047a7d049e9bf7bcaaf9daea23fc21b935",
        urls: &[
            "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/detection/v3/det.onnx",
            "https://hf-mirror.com/monkt/paddleocr-onnx/resolve/main/detection/v3/det.onnx",
        ],
    },
    ModelFileSpec {
        filename: "eslav_rec.onnx",
        size: 7_870_092,
        sha256: "dc6bf0e855247decce214ba6dae5bc135fa0ad725a5918a7fcfb59fad6c9cdee",
        urls: &[
            "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/eslav/rec.onnx",
            "https://hf-mirror.com/monkt/paddleocr-onnx/resolve/main/languages/eslav/rec.onnx",
        ],
    },
    ModelFileSpec {
        filename: "eslav_dict.txt",
        size: 1_663,
        sha256: "3e95f1581557162870cacdba5af91a4c6be2890710d395b0c3c7578e7ee5e6eb",
        urls: &[
            "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/eslav/dict.txt",
            "https://hf-mirror.com/monkt/paddleocr-onnx/resolve/main/languages/eslav/dict.txt",
        ],
    },
];

pub const BUILTIN_OCR_TOTAL_BYTES: u64 = 2_429_873 + 7_870_092 + 1_663;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuiltinOcrStatus {
    Idle,
    Downloading { done_bytes: u64, total_bytes: u64 },
    Ready,
    Failed(String),
}

enum BuiltinSlot {
    Idle,
    Downloading { done_bytes: u64, total_bytes: u64 },
    Ready(Arc<BuiltinOcrEngine>),
    Failed(String),
}

static BUILTIN_SLOT: Mutex<BuiltinSlot> = Mutex::new(BuiltinSlot::Idle);
static BUILTIN_LOAD_LOCK: Mutex<()> = Mutex::new(());

fn models_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("DBD_OCR_MODELS_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    crate::config::Config::app_dir().join("ocr_models").join("v1")
}

fn all_cached_sizes_match(dir: &Path) -> bool {
    MODEL_FILES.iter().all(|spec| {
        fs::metadata(dir.join(spec.filename))
            .map(|m| m.is_file() && m.len() == spec.size)
            .unwrap_or(false)
    })
}

pub fn builtin_ocr_status() -> BuiltinOcrStatus {
    let guard = BUILTIN_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    match &*guard {
        BuiltinSlot::Idle => BuiltinOcrStatus::Idle,
        BuiltinSlot::Downloading { done_bytes, total_bytes } => BuiltinOcrStatus::Downloading {
            done_bytes: *done_bytes,
            total_bytes: *total_bytes,
        },
        BuiltinSlot::Ready(_) => BuiltinOcrStatus::Ready,
        BuiltinSlot::Failed(err) => BuiltinOcrStatus::Failed(err.clone()),
    }
}

/// Fast non-blocking lookup of an already-loaded shared `BuiltinOcrEngine`.
pub fn try_get_ready() -> Option<Arc<BuiltinOcrEngine>> {
    let guard = BUILTIN_SLOT.lock().unwrap_or_else(|e| e.into_inner());
    match &*guard {
        BuiltinSlot::Ready(eng) => Some(Arc::clone(eng)),
        _ => None,
    }
}

/// Returns the shared `BuiltinOcrEngine` if already loaded OR loads it immediately from the
/// local on-disk cache (~15 ms, zero network!) if all 3 model files are already cached.
pub fn get_or_load_cached() -> Option<Arc<BuiltinOcrEngine>> {
    {
        let guard = BUILTIN_SLOT.lock().unwrap_or_else(|e| e.into_inner());
        match &*guard {
            BuiltinSlot::Ready(eng) => return Some(Arc::clone(eng)),
            BuiltinSlot::Downloading { .. } => return None,
            BuiltinSlot::Idle | BuiltinSlot::Failed(_) => {}
        }
    }
    let _load_guard = BUILTIN_LOAD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    {
        let guard = BUILTIN_SLOT.lock().unwrap_or_else(|e| e.into_inner());
        match &*guard {
            BuiltinSlot::Ready(eng) => return Some(Arc::clone(eng)),
            BuiltinSlot::Downloading { .. } => return None,
            BuiltinSlot::Idle | BuiltinSlot::Failed(_) => {}
        }
    }
    let dir = models_dir();
    if !all_cached_sizes_match(&dir) {
        return None;
    }
    match BuiltinOcrEngine::load_from_dir(&dir) {
        Ok(engine) => {
            let arc = Arc::new(engine);
            let mut guard = BUILTIN_SLOT.lock().unwrap_or_else(|e| e.into_inner());
            if let BuiltinSlot::Ready(existing) = &*guard {
                return Some(Arc::clone(existing));
            }
            *guard = BuiltinSlot::Ready(Arc::clone(&arc));
            Some(arc)
        }
        Err(_) => {
            // Re-check BUILTIN_SLOT before deleting so a concurrent download is never clobbered.
            let guard = BUILTIN_SLOT.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(&*guard, BuiltinSlot::Idle | BuiltinSlot::Failed(_)) {
                for spec in MODEL_FILES {
                    let _ = fs::remove_file(dir.join(spec.filename));
                }
            }
            None
        }
    }
}

/// Starts a single deduplicated low-priority EcoQoS background download of the ~9.8 MB RU+EN
/// PaddleOCR ONNX models if they are not already loaded or downloading.
/// `on_update` is called on progress milestones, completion (`Ready`), or error (`Failed`).
pub fn start_download_if_needed<F>(force_retry: bool, on_update: F)
where
    F: Fn(BuiltinOcrStatus) + Send + Sync + 'static,
{
    {
        let mut guard = BUILTIN_SLOT.lock().unwrap_or_else(|e| e.into_inner());
        match &*guard {
            BuiltinSlot::Ready(_) | BuiltinSlot::Downloading { .. } => return,
            BuiltinSlot::Failed(_) if !force_retry => return,
            BuiltinSlot::Idle | BuiltinSlot::Failed(_) => {
                *guard = BuiltinSlot::Downloading {
                    done_bytes: 0,
                    total_bytes: BUILTIN_OCR_TOTAL_BYTES,
                };
            }
        }
    }
    on_update(BuiltinOcrStatus::Downloading {
        done_bytes: 0,
        total_bytes: BUILTIN_OCR_TOTAL_BYTES,
    });
    std::thread::spawn(move || {
        crate::set_background_thread_priority(true);
        let dir = models_dir();
        let res = download_and_load_all(&dir, |done| {
            {
                let mut guard = BUILTIN_SLOT.lock().unwrap_or_else(|e| e.into_inner());
                if let BuiltinSlot::Downloading { done_bytes, .. } = &mut *guard {
                    *done_bytes = done.min(BUILTIN_OCR_TOTAL_BYTES);
                }
            }
            on_update(BuiltinOcrStatus::Downloading {
                done_bytes: done.min(BUILTIN_OCR_TOTAL_BYTES),
                total_bytes: BUILTIN_OCR_TOTAL_BYTES,
            });
        });
        match res {
            Ok(engine) => {
                let mut guard = BUILTIN_SLOT.lock().unwrap_or_else(|e| e.into_inner());
                *guard = BuiltinSlot::Ready(Arc::new(engine));
                drop(guard);
                on_update(BuiltinOcrStatus::Ready);
            }
            Err(err) => {
                let mut guard = BUILTIN_SLOT.lock().unwrap_or_else(|e| e.into_inner());
                *guard = BuiltinSlot::Failed(err.clone());
                drop(guard);
                on_update(BuiltinOcrStatus::Failed(err));
            }
        }
    });
}

struct Sha256Hasher(BCRYPT_HASH_HANDLE);

impl Sha256Hasher {
    fn new() -> Result<Self, String> {
        let mut h = BCRYPT_HASH_HANDLE::default();
        let status = unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, None, None, 0) };
        if status.is_err() {
            return Err("Не удалось инициализировать SHA-256.".into());
        }
        Ok(Self(h))
    }

    fn update(&mut self, data: &[u8]) -> Result<(), String> {
        if data.is_empty() {
            return Ok(());
        }
        let status = unsafe { BCryptHashData(self.0, data, 0) };
        if status.is_err() {
            return Err("Ошибка расчёта SHA-256.".into());
        }
        Ok(())
    }

    fn finish(mut self) -> Result<String, String> {
        let mut digest = [0u8; 32];
        let status = unsafe { BCryptFinishHash(self.0, &mut digest, 0) };
        let _ = unsafe { BCryptDestroyHash(self.0) };
        self.0 = BCRYPT_HASH_HANDLE::default();
        if status.is_err() {
            return Err("Ошибка завершения SHA-256.".into());
        }
        Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
    }
}

impl Drop for Sha256Hasher {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            let _ = unsafe { BCryptDestroyHash(self.0) };
        }
    }
}

fn verify_file_sha256(path: &Path, expected_size: u64, expected_sha256: &str) -> bool {
    let Ok(meta) = fs::metadata(path) else { return false };
    if !meta.is_file() || meta.len() != expected_size {
        return false;
    }
    let Ok(mut file) = File::open(path) else { return false };
    let Ok(mut hasher) = Sha256Hasher::new() else { return false };
    let mut buf = [0u8; 65_536];
    loop {
        let Ok(n) = file.read(&mut buf) else { return false };
        if n == 0 {
            break;
        }
        if hasher.update(&buf[..n]).is_err() {
            return false;
        }
    }
    hasher.finish().is_ok_and(|hex| hex == expected_sha256)
}

fn download_and_load_all<F>(dir: &Path, mut on_bytes: F) -> Result<BuiltinOcrEngine, String>
where
    F: FnMut(u64),
{
    fs::create_dir_all(dir).map_err(|e| format!("Не удалось создать папку моделей OCR: {e}"))?;
    let tls = native_tls::TlsConnector::new()
        .map_err(|e| format!("Не удалось инициализировать TLS для загрузки OCR: {e}"))?;
    let agent = ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .redirects(10)
        .timeout_connect(Duration::from_secs(12))
        .timeout_read(Duration::from_secs(45))
        .user_agent(concat!("DBDOverlaySuite/", env!("CARGO_PKG_VERSION")))
        .build();

    let mut completed_before = 0u64;
    for spec in MODEL_FILES {
        let final_path = dir.join(spec.filename);
        if verify_file_sha256(&final_path, spec.size, spec.sha256) {
            completed_before += spec.size;
            on_bytes(completed_before);
            continue;
        }
        let part_path = dir.join(format!("{}.part", spec.filename));
        let mut last_err = String::new();
        let mut ok = false;
        for &url in spec.urls {
            let _ = fs::remove_file(&part_path);
            let resp = match agent.get(url).call() {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("Сеть недоступна ({e})");
                    continue;
                }
            };
            let mut reader = resp.into_reader();
            let mut file = match File::create(&part_path) {
                Ok(f) => f,
                Err(e) => {
                    last_err = format!("Ошибка записи {}: {e}", spec.filename);
                    continue;
                }
            };
            let mut hasher = match Sha256Hasher::new() {
                Ok(h) => h,
                Err(e) => {
                    last_err = e;
                    continue;
                }
            };
            let mut buf = [0u8; 65_536];
            let mut file_bytes = 0u64;
            let mut last_reported = 0u64;
            let mut io_err: Option<String> = None;
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if let Err(e) = file.write_all(&buf[..n]) {
                            io_err = Some(format!("Ошибка записи {}: {e}", spec.filename));
                            break;
                        }
                        if let Err(e) = hasher.update(&buf[..n]) {
                            io_err = Some(e);
                            break;
                        }
                        file_bytes += n as u64;
                        if file_bytes > spec.size + 4096 {
                            io_err = Some(format!("Неожиданный размер файла {}", spec.filename));
                            break;
                        }
                        if file_bytes - last_reported >= 262_144 {
                            last_reported = file_bytes;
                            on_bytes(completed_before + file_bytes);
                        }
                    }
                    Err(e) => {
                        io_err = Some(format!("Обрыв загрузки {}: {e}", spec.filename));
                        break;
                    }
                }
            }
            drop(file);
            if let Some(e) = io_err {
                let _ = fs::remove_file(&part_path);
                last_err = e;
                continue;
            }
            let hash_ok = file_bytes == spec.size
                && hasher.finish().is_ok_and(|hex| hex == spec.sha256);
            if !hash_ok {
                let _ = fs::remove_file(&part_path);
                last_err = format!("Повреждённая контрольная сумма {}", spec.filename);
                continue;
            }
            let _ = fs::remove_file(&final_path);
            if let Err(e) = fs::rename(&part_path, &final_path) {
                let _ = fs::remove_file(&part_path);
                last_err = format!("Не удалось сохранить {}: {e}", spec.filename);
                continue;
            }
            ok = true;
            break;
        }
        if !ok {
            return Err(if last_err.is_empty() {
                format!("Не удалось скачать {}", spec.filename)
            } else {
                last_err
            });
        }
        completed_before += spec.size;
        on_bytes(completed_before);
    }

    BuiltinOcrEngine::load_from_dir(dir)
}

/// Self-contained Pure-Rust PaddleOCR engine (`rten` + `det_v3` + `eslav_PP-OCRv5_mobile_rec`).
/// Runs on ONE dedicated EcoQoS low-priority thread so DBD FPS and mouse input are never disturbed.
pub struct BuiltinOcrEngine {
    det: Model,
    rec: Model,
    dict: Vec<String>,
    opts: RunOptions,
}

impl BuiltinOcrEngine {
    pub fn load_from_dir(dir: &Path) -> Result<Self, String> {
        let det = Model::load_file(dir.join("det_v3.onnx"))
            .map_err(|e| format!("Не удалось загрузить det_v3.onnx: {e}"))?;
        let rec = Model::load_file(dir.join("eslav_rec.onnx"))
            .map_err(|e| format!("Не удалось загрузить eslav_rec.onnx: {e}"))?;
        let raw_dict = fs::read_to_string(dir.join("eslav_dict.txt"))
            .map_err(|e| format!("Не удалось прочитать eslav_dict.txt: {e}"))?;
        let mut dict: Vec<String> = raw_dict
            .lines()
            .map(|l| l.trim_end_matches('\r').to_string())
            .collect();
        // PaddleOCR CTC layout: index 0 = blank, 1..=dict.len() = chars, dict.len()+1 = space.
        dict.push(" ".to_string());
        if dict.len() < 100 {
            return Err("Некорректный словарь OCR (eslav_dict.txt)".into());
        }
        // Pin RTen inference to 2 lightweight background EcoQoS threads so OCR finishes quickly
        // (~70-120 ms) while EVERY `rten-*` worker thread (`rten-0` AND `rten-1`) runs strictly
        // at THREAD_PRIORITY_LOWEST + EcoQoS without ever disturbing DBD's P-cores!
        let pool = Arc::new(ThreadPool::with_num_threads(2));
        pool.run(|| crate::set_background_thread_priority(true));
        let _ = crate::set_named_threads_eco_qos("rten-");
        let opts = RunOptions::default().with_thread_pool(Some(pool));
        Ok(Self { det, rec, dict, opts })
    }

    /// Detects and recognizes all text lines with frame-space bounding boxes, merging adjacent
    /// boxes on the same horizontal line to match WinRT OCR's line-level output.
    pub fn recognize_positioned(&self, frame: &Frame) -> Vec<OcrLine> {
        if !frame.is_valid() || frame.width < 8 || frame.height < 8 {
            return Vec::new();
        }
        // Area-budgeted `max_side` (~360k px) preserves crisp text height on wide Tab footers
        // (`1536×280` -> `1280×256` instead of crushing to `768×128`) and 1440p/4K Map Intros
        // while staying cheaper than a square `640×640` DBNet pass!
        let aspect = (frame.width as f32 / frame.height.max(1) as f32).clamp(0.5, 6.0);
        let max_side = ((360_000.0 * aspect).sqrt().round() as u32).clamp(512, 1280);
        let boxes = self.detect_boxes(frame, max_side);
        let mut raw_lines: Vec<OcrLine> = Vec::new();
        for (x0, y0, x1, y1) in boxes {
            let (text, conf) = self.recognize_crop(frame, x0, y0, x1, y1);
            if !text.is_empty() && conf >= 0.42 {
                raw_lines.push(OcrLine {
                    text,
                    bounds: (x0 as f32, y0 as f32, x1 as f32, y1 as f32),
                });
            }
        }
        // Single-line compact strip fallback (e.g. cropped Tab map footer or single-row nickname strip
        // whose tiny height < 96px might produce 0 DBNet boxes after 32px rounding).
        if raw_lines.is_empty() && frame.height <= 96 && frame.width >= frame.height.saturating_mul(2) {
            let (text, conf) = self.recognize_crop(frame, 0, 0, frame.width, frame.height);
            if !text.is_empty() && conf >= 0.48 {
                raw_lines.push(OcrLine {
                    text,
                    bounds: (0.0, 0.0, frame.width as f32, frame.height as f32),
                });
            }
        }
        merge_horizontal_lines(raw_lines)
    }

    pub fn recognize_frame(&self, frame: &Frame) -> Vec<String> {
        let mut out = Vec::new();
        for line in self.recognize_positioned(frame) {
            let t = line.text.trim();
            if t.chars().count() >= 2 && !out.iter().any(|s: &String| s == t) {
                out.push(t.to_string());
            }
        }
        out
    }

    /// Runs recognition on a pre-binarized high-contrast strip (black ink on white paper, e.g. `nick_ocr`).
    /// Falls back to ink-tight whole-strip recognition if DBNet yields 0 boxes on a compact row.
    pub fn recognize_prepared(&self, frame: &Frame) -> Vec<String> {
        let mut out = self.recognize_frame(frame);
        if out.is_empty() && frame.is_valid() && frame.width >= 16 && frame.height >= 12 {
            if let Some((x0, y0, x1, y1)) = dark_ink_bounds(frame) {
                let bh = y1.saturating_sub(y0);
                let bw = x1.saturating_sub(x0);
                if bw >= 8 && (8..=140).contains(&bh) {
                    let (text, conf) = self.recognize_crop(frame, x0, y0, x1, y1);
                    let t = text.trim();
                    if t.chars().count() >= 2 && conf >= 0.45 {
                        out.push(t.to_string());
                    }
                }
            }
        }
        out
    }

    fn detect_boxes(&self, frame: &Frame, max_side: u32) -> Vec<(u32, u32, u32, u32)> {
        let (ow, oh) = (frame.width, frame.height);
        if ow < 4 || oh < 4 {
            return Vec::new();
        }
        let scale = if ow.max(oh) > max_side {
            max_side as f32 / ow.max(oh) as f32
        } else if ow.min(oh) < 64 {
            (64.0 / ow.min(oh) as f32).min(2.0)
        } else {
            1.0
        };
        let rw = (((ow as f32 * scale) / 32.0).ceil().max(1.0) as u32) * 32;
        let rh = (((oh as f32 * scale) / 32.0).ceil().max(1.0) as u32) * 32;
        let resized_owned;
        let src: &Frame = if rw == ow && rh == oh {
            frame
        } else {
            resized_owned = resize_bgra(frame, rw, rh);
            &resized_owned
        };

        const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
        const INV_STD: [f32; 3] = [1.0 / (255.0 * 0.229), 1.0 / (255.0 * 0.224), 1.0 / (255.0 * 0.225)];
        const OFF: [f32; 3] = [MEAN[0] / 0.229, MEAN[1] / 0.224, MEAN[2] / 0.225];

        let w = rw as usize;
        let h = rh as usize;
        let hw = w * h;
        let mut data = vec![0.0f32; 3 * hw];
        for y in 0..h {
            let row = src.row_bytes(y as u32);
            let row_off = y * w;
            for x in 0..w {
                let si = x * 4;
                let idx = row_off + x;
                // Frame pixels are BGRA -> PaddleOCR DBNet expects BGR order directly!
                data[idx] = f32::from(row[si]) * INV_STD[0] - OFF[0];
                data[hw + idx] = f32::from(row[si + 1]) * INV_STD[1] - OFF[1];
                data[2 * hw + idx] = f32::from(row[si + 2]) * INV_STD[2] - OFF[2];
            }
        }
        let input = NdTensor::from_data([1, 3, h, w], data);
        let Ok(out) = self.det.run_one(input.view().into(), Some(self.opts.clone())) else {
            return Vec::new();
        };
        let Ok(out_f) = NdTensor::<f32, 4>::try_from(out) else {
            return Vec::new();
        };
        let Some(prob) = out_f.data() else {
            return Vec::new();
        };
        if prob.len() < hw {
            return Vec::new();
        }

        let mut visited = vec![false; hw];
        let mut stack: Vec<(usize, usize)> = Vec::with_capacity(256);
        let mut boxes: Vec<(u32, u32, u32, u32, f32)> = Vec::new();
        let sx = ow as f32 / rw as f32;
        let sy = oh as f32 / rh as f32;

        for y in 0..h {
            let row_off = y * w;
            for x in 0..w {
                let start = row_off + x;
                if visited[start] || prob[start] < 0.30 {
                    continue;
                }
                visited[start] = true;
                stack.push((x, y));
                let (mut x0, mut y0, mut x1, mut y1) = (x, y, x, y);
                let mut sum_p = 0.0f32;
                let mut area = 0u32;
                while let Some((cx, cy)) = stack.pop() {
                    sum_p += prob[cy * w + cx];
                    area += 1;
                    x0 = x0.min(cx);
                    y0 = y0.min(cy);
                    x1 = x1.max(cx);
                    y1 = y1.max(cy);
                    if cx > 0 {
                        let ni = cy * w + (cx - 1);
                        if !visited[ni] && prob[ni] >= 0.30 {
                            visited[ni] = true;
                            stack.push((cx - 1, cy));
                        }
                    }
                    if cx + 1 < w {
                        let ni = cy * w + (cx + 1);
                        if !visited[ni] && prob[ni] >= 0.30 {
                            visited[ni] = true;
                            stack.push((cx + 1, cy));
                        }
                    }
                    if cy > 0 {
                        let ni = (cy - 1) * w + cx;
                        if !visited[ni] && prob[ni] >= 0.30 {
                            visited[ni] = true;
                            stack.push((cx, cy - 1));
                        }
                    }
                    if cy + 1 < h {
                        let ni = (cy + 1) * w + cx;
                        if !visited[ni] && prob[ni] >= 0.30 {
                            visited[ni] = true;
                            stack.push((cx, cy + 1));
                        }
                    }
                }
                let bw = (x1 - x0 + 1) as f32;
                let bh = (y1 - y0 + 1) as f32;
                let score = sum_p / area.max(1) as f32;
                // Allow 2px probability ridges on small 70–75% UI scale Tab footers while rejecting noise specks.
                if area < 6 || bw < 3.0 || bh < 2.0 || (bh < 3.0 && bw < 4.0) || score < 0.45 {
                    continue;
                }
                // Standard DBNet unclip expansion for axis-aligned horizontal text boxes.
                let perim = 2.0 * (bw + bh);
                let d = (bw * bh) * 1.55 / perim.max(1.0);
                let pad_x = (d * 1.15).max(2.0);
                let pad_y = (d * 1.05).max(2.0);
                let ox0 = ((x0 as f32 - pad_x) * sx).floor().max(0.0) as u32;
                let oy0 = ((y0 as f32 - pad_y) * sy).floor().max(0.0) as u32;
                let ox1 = ((x1 as f32 + 1.0 + pad_x) * sx).ceil().min(ow as f32) as u32;
                let oy1 = ((y1 as f32 + 1.0 + pad_y) * sy).ceil().min(oh as f32) as u32;
                if ox1 > ox0 + 2 && oy1 > oy0 + 2 {
                    boxes.push((ox0, oy0, ox1, oy1, score));
                }
            }
        }
        // Cap pathological noisy frames to top 32 highest-confidence text boxes so worker stays snappy.
        if boxes.len() > 32 {
            boxes.sort_by(|a, b| b.4.total_cmp(&a.4));
            boxes.truncate(32);
        }
        boxes.sort_by_key(|b| (b.1, b.0));
        boxes.into_iter().map(|(x0, y0, x1, y1, _)| (x0, y0, x1, y1)).collect()
    }

    fn recognize_crop(&self, frame: &Frame, x0: u32, y0: u32, x1: u32, y1: u32) -> (String, f32) {
        let cw = x1.saturating_sub(x0);
        let ch = y1.saturating_sub(y0);
        if cw < 2 || ch < 2 {
            return (String::new(), 0.0);
        }
        let crop = frame.crop(x0 as i32, y0 as i32, cw as i32, ch as i32);
        if !crop.is_valid() {
            return (String::new(), 0.0);
        }
        const TH: u32 = 48;
        let tw = ((cw as f32 * TH as f32 / ch as f32).round() as u32).clamp(16, 1440);
        let resized = resize_bgra(&crop, tw, TH);
        let w = tw as usize;
        let h = TH as usize;
        let hw = w * h;
        let mut data = vec![0.0f32; 3 * hw];
        const INV_127_5: f32 = 1.0 / 127.5;
        for y in 0..h {
            let row = resized.row_bytes(y as u32);
            let row_off = y * w;
            for x in 0..w {
                let si = x * 4;
                let idx = row_off + x;
                // BGR normalized to [-1.0, 1.0]
                data[idx] = f32::from(row[si]) * INV_127_5 - 1.0;
                data[hw + idx] = f32::from(row[si + 1]) * INV_127_5 - 1.0;
                data[2 * hw + idx] = f32::from(row[si + 2]) * INV_127_5 - 1.0;
            }
        }
        let input = NdTensor::from_data([1, 3, h, w], data);
        let Ok(out) = self.rec.run_one(input.view().into(), Some(self.opts.clone())) else {
            return (String::new(), 0.0);
        };
        let Ok(out_f) = NdTensor::<f32, 3>::try_from(out) else {
            return (String::new(), 0.0);
        };
        let steps = out_f.size(1);
        let classes = out_f.size(2);
        let Some(slice) = out_f.data() else {
            return (String::new(), 0.0);
        };
        if classes == 0 || slice.len() < steps * classes {
            return (String::new(), 0.0);
        }

        let mut text = String::new();
        let mut prev_idx = 0usize;
        let mut conf_sum = 0.0f32;
        let mut conf_cnt = 0u32;
        for t in 0..steps {
            let row = &slice[t * classes..(t + 1) * classes];
            let mut best_i = 0usize;
            let mut best_v = f32::NEG_INFINITY;
            for (i, &v) in row.iter().enumerate() {
                if v > best_v {
                    best_v = v;
                    best_i = i;
                }
            }
            if best_i != 0 && best_i != prev_idx {
                if let Some(ch_s) = self.dict.get(best_i - 1) {
                    text.push_str(ch_s);
                    conf_sum += best_v;
                    conf_cnt += 1;
                }
            }
            prev_idx = best_i;
        }
        let avg = if conf_cnt > 0 {
            conf_sum / conf_cnt as f32
        } else {
            0.0
        };
        (fix_sandwiched_i_glyphs(text.trim()), avg)
    }
}

/// Repairs single-stroke `I`/`i` letters broken by DBD's horizontal dissolve lines into `!` or `|`
/// ONLY when immediately sandwiched between two ASCII letters (e.g. `"SILENT H!LL"` -> `"SILENT HILL"`).
fn fix_sandwiched_i_glyphs(s: &str) -> String {
    if !s.contains('!') && !s.contains('|') {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for i in 0..chars.len() {
        let c = chars[i];
        if (c == '!' || c == '|')
            && i > 0
            && i + 1 < chars.len()
            && chars[i - 1].is_ascii_alphabetic()
            && chars[i + 1].is_ascii_alphabetic()
        {
            if chars[i - 1].is_ascii_uppercase() || chars[i + 1].is_ascii_uppercase() {
                out.push('I');
            } else {
                out.push('i');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Finds the tight bounding box of dark ink pixels (`luma < 120`) inside a pre-binarized
/// black-on-white frame, padded slightly so CTC recognition sees clean stroke edges.
fn dark_ink_bounds(frame: &Frame) -> Option<(u32, u32, u32, u32)> {
    let mut x0 = frame.width;
    let mut y0 = frame.height;
    let mut x1 = 0u32;
    let mut y1 = 0u32;
    let mut count = 0u32;
    for y in 0..frame.height {
        let row = frame.row_bytes(y);
        for x in 0..frame.width {
            let off = (x as usize) * 4;
            let luma = (u16::from(row[off]) * 29 + u16::from(row[off + 1]) * 150 + u16::from(row[off + 2]) * 77) >> 8;
            if luma < 120 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
                count += 1;
            }
        }
    }
    if count < 12 || x1 <= x0 || y1 <= y0 {
        return None;
    }
    let bh = (y1 - y0 + 1).max(8);
    let pad = (bh / 4).clamp(4, 16);
    Some((
        x0.saturating_sub(pad),
        y0.saturating_sub(pad),
        (x1 + 1 + pad).min(frame.width),
        (y1 + 1 + pad).min(frame.height),
    ))
}

/// Merges adjacent horizontal boxes belonging to the same visual text line (e.g. `"no comp"` + `"today"`
/// or `"HEX:"` + `"PENTIMENTO"`) into a single `OcrLine`, preserving top-to-bottom line separation.
pub(super) fn merge_horizontal_lines(mut lines: Vec<OcrLine>) -> Vec<OcrLine> {
    if lines.len() <= 1 {
        return lines;
    }
    // Strict total order (required by Rust 1.81+ driftsort — non-transitive epsilon checks panic!).
    // Row clustering below groups lines by vertical overlap and sorts each row left-to-right.
    lines.sort_by(|a, b| {
        let ay = (a.bounds.1 + a.bounds.3) * 0.5;
        let by = (b.bounds.1 + b.bounds.3) * 0.5;
        ay.total_cmp(&by).then_with(|| a.bounds.0.total_cmp(&b.bounds.0))
    });

    let mut rows: Vec<Vec<OcrLine>> = Vec::new();
    for line in lines {
        let ly1 = line.bounds.1;
        let ly2 = line.bounds.3;
        let lh = (ly2 - ly1).max(1.0);
        let placed = rows.iter_mut().find(|row| {
            let ry1 = row.iter().map(|r| r.bounds.1).fold(f32::INFINITY, f32::min);
            let ry2 = row.iter().map(|r| r.bounds.3).fold(0.0_f32, f32::max);
            let rh = (ry2 - ry1).max(1.0);
            let overlap = (ly2.min(ry2) - ly1.max(ry1)).max(0.0);
            overlap >= lh.min(rh) * 0.45
        });
        if let Some(row) = placed {
            row.push(line);
        } else {
            rows.push(vec![line]);
        }
    }

    let mut out = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| a.bounds.0.total_cmp(&b.bounds.0));
        let mut iter = row.into_iter();
        let Some(mut cur) = iter.next() else { continue };
        for next in iter {
            let line_h = ((cur.bounds.3 - cur.bounds.1) + (next.bounds.3 - next.bounds.1)) * 0.5;
            let gap = next.bounds.0 - cur.bounds.2;
            let close_or_unclip_overlap = gap >= -line_h * 0.35
                || (gap >= -line_h * 0.85 && next.bounds.2 > cur.bounds.2 + line_h * 0.2);
            if close_or_unclip_overlap && gap <= line_h.max(8.0) * 1.6 {
                if !cur.text.ends_with(' ') && !next.text.starts_with(' ') {
                    cur.text.push(' ');
                }
                cur.text.push_str(&next.text);
                cur.bounds.0 = cur.bounds.0.min(next.bounds.0);
                cur.bounds.1 = cur.bounds.1.min(next.bounds.1);
                cur.bounds.2 = cur.bounds.2.max(next.bounds.2);
                cur.bounds.3 = cur.bounds.3.max(next.bounds.3);
            } else {
                out.push(cur);
                cur = next;
            }
        }
        out.push(cur);
    }
    out.sort_by(|a, b| {
        a.bounds
            .1
            .total_cmp(&b.bounds.1)
            .then_with(|| a.bounds.0.total_cmp(&b.bounds.0))
    });
    out
}
