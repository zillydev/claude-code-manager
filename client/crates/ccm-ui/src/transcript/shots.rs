//! Re-exports the shared transcript image-path extractor from `ccm-core`.

pub use ccm_core::shots::{
    Named, ask_paths, block_named, code_path, inline_at, is_image, link_path, local, named, resolve, saved, text_paths,
};
