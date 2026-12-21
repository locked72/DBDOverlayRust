mod builtin_ocr;
mod image_ops;
mod ocr;

#[cfg(test)]
mod tests;

pub use builtin_ocr::{
    builtin_ocr_status, start_download_if_needed as start_builtin_ocr_download, BuiltinOcrStatus,
};
pub use image_ops::{
    bgr_to_hsv_cv, bgr_to_lab, connected_components, connected_components_into, match_template_ncc,
    match_template_ncc_roi, match_template_ncc_top_k, match_template_ncc_with_scratch, resize_bgra,
    resize_bgra_into, ConnectedComp, GrayImage, GrayIntegral, NccTemplate,
};
pub use ocr::{OcrLine, WinOcr};
pub(crate) use ocr::ensure_process_mta;
