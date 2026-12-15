mod image_ops;
mod ocr;

#[cfg(test)]
mod tests;

pub use image_ops::{
    bgr_to_hsv_cv, bgr_to_lab, connected_components, match_template_ncc, match_template_ncc_roi,
    match_template_ncc_top_k, resize_bgra, ConnectedComp, GrayImage, GrayIntegral, NccTemplate,
};
pub use ocr::{OcrLine, WinOcr};
pub(crate) use ocr::ensure_process_mta;
