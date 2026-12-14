//! In-process PDF generation with Typst (`typst-pdf`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use typst::diag::{FileError, FileResult, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, Source};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_kit::fonts::FontStore;
use typst_layout::PagedDocument;

/// System fonts first (so CJK, emoji, the user's chosen font... are found),
/// then the fonts bundled with Typst as a fallback.
///
/// Scanning only reads font metadata; a font file is loaded the first time a
/// document uses it. Built once per process, on the first export.
static FONTS: LazyLock<FontStore> = LazyLock::new(|| {
    let mut store = FontStore::new();
    store.extend(typst_kit::fonts::system());
    store.extend(typst_kit::fonts::embedded());
    store
});

static LIBRARY: LazyLock<LazyHash<Library>> =
    LazyLock::new(|| LazyHash::new(Library::builder().build()));

struct ExportWorld {
    source: Source,
    /// Virtual absolute path (e.g. "/__assets/0.png") -> file contents
    files: HashMap<String, Bytes>,
}

impl World for ExportWorld {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }

    fn book(&self) -> &LazyHash<FontBook> {
        FONTS.book()
    }

    fn main(&self) -> FileId {
        self.source.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.source.id() {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(PathBuf::from("<embedded>")))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let key = id.vpath().get_with_slash();
        self.files
            .get(key)
            .cloned()
            .ok_or_else(|| FileError::NotFound(PathBuf::from(key)))
    }

    fn font(&self, index: usize) -> Option<Font> {
        FONTS.font(index)
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

fn format_errors(errors: &[SourceDiagnostic]) -> String {
    errors
        .iter()
        .map(|e| e.message.to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Compiles a Typst document to PDF bytes.
///
/// `files` maps the absolute virtual paths used in `source`
/// (e.g. `image("/__assets/0.png")`) to their contents.
pub fn render_typst_pdf(
    source: String,
    files: HashMap<String, Vec<u8>>,
) -> Result<Vec<u8>, String> {
    let world = ExportWorld {
        source: Source::detached(source),
        files: files.into_iter().map(|(k, v)| (k, Bytes::new(v))).collect(),
    };

    let document: PagedDocument = typst::compile(&world)
        .output
        .map_err(|e| format_errors(&e))?;

    typst_pdf::pdf(&document, &typst_pdf::PdfOptions::default()).map_err(|e| format_errors(&e))
}

/// Returns true if `source` compiles on its own as a Typst document.
/// Used to check user-written ```typst blocks before splicing them into the export,
/// so that a broken block falls back gracefully instead of failing the whole PDF.
pub fn typst_compiles(source: &str) -> bool {
    let world = ExportWorld {
        source: Source::detached(source),
        files: HashMap::new(),
    };
    typst::compile::<PagedDocument>(&world).output.is_ok()
}
