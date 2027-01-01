mod catalog;
mod ocr;
mod pins_render;
mod render;
mod tactical_window;

#[cfg(test)]
mod tests;

pub use catalog::{MapCatalog, MapEntry};
#[cfg(test)]
pub use catalog::url_encode_path;
#[cfg(test)]
pub(self) use catalog::{
    hens_full_res_url, image_md5, load_cached_image, load_cached_url_image,
    parse_hens_callouts_html, ImagesIndexItem, EMBEDDED_IMAGES_INDEX,
};
pub use ocr::{
    boost_map_text, boosted_frame_has_ink, dim_map_intro_frame, fold, is_endgame_ocr,
    map_intro_region, may_contain_intro_title, tab_map_footer_frame,
};
#[cfg(test)]
pub(self) use ocr::split_tab_realm_and_title;
#[cfg(test)]
pub(crate) use render::apply_transparent_cutout;
pub(crate) use render::prepare_map_image;
pub use render::{
    composite_map_overlay_pins, diagram_key_for_loaded_map, render_map_base_overlay,
    LoadedMapImage, MiniMapBaseFrame,
};
#[cfg(test)]
pub use render::{render_map_overlay, render_map_overlay_ex, render_map_overlay_with_pins};
#[cfg(test)]
pub(crate) use render::{decode_map, MapPicture};
pub use tactical_window::{TacticalMapAction, TacticalMapHost, TacticalMapState};
