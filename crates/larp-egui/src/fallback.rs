//! Letters the menu's own faces lack (Chinese, Japanese, Korean, Thai, Devanagari and so on), from the installed font
//! Windows itself would use for them: DirectWrite's system font fallback (`IDWriteFontFallback::MapCharacters`), asked
//! once per letter and family by egui's font provider hook, for the language the menu shows ([`set_locale`]). The
//! font's file is mapped, not read (a Chinese font is some 20 MB), and kept for the process.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use egui::epaint::text::{FallbackRequest, FontInsert, FontPriority, FontProvider, InsertFontFamily};
use egui::{FontData, FontFamily};
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{Interface, PCWSTR, implement};

/// The menu's language tag (as `zh-CN`), and whether it changed since the provider was last installed.
static LOCALE: Mutex<(String, bool)> = Mutex::new((String::new(), false));

/// The language the menu shows from now on (its tag, as `zh-CN`): the fallback picks the forms of that language.
pub fn set_locale(tag: &str) {
    let mut l = LOCALE.lock().unwrap_or_else(|e| e.into_inner());
    if l.0 != tag {
        l.0 = tag.to_owned();
        l.1 = true;
    }
}

/// Whether the language changed since this was last asked (the provider is then installed again, so the letters
/// found for the old language are forgotten).
pub(crate) fn take_changed() -> bool {
    std::mem::take(&mut LOCALE.lock().unwrap_or_else(|e| e.into_inner()).1)
}

fn locale() -> String {
    let l = LOCALE.lock().unwrap_or_else(|e| e.into_inner()).0.clone();
    if l.is_empty() { "en-US".to_owned() } else { l }
}

/// The provider for egui: for a letter no face of `family` has, the system's fallback face (its weight by the family).
pub(crate) fn provider() -> Arc<dyn FontProvider> {
    Arc::new(|r: &FallbackRequest<'_>| -> Option<FontInsert> {
        let weight = match r.family {
            FontFamily::Name(n) if n.as_ref() == crate::theme::ICONS => return None,
            FontFamily::Name(n) if n.as_ref() == crate::theme::SEMIBOLD => 600,
            _ => 400,
        };
        let (path, index) = map_first(r.cluster, &locale(), weight)?;
        let blob = mapped(&path)?;
        Some(FontInsert::new(
            &format!("system:{path}#{index}"),
            FontData::from_blob(blob, index),
            vec![InsertFontFamily { family: r.family.clone(), priority: FontPriority::Lowest }],
        ))
    })
}

/// The text DirectWrite's fallback reads: the letters, one language, left to right.
#[implement(IDWriteTextAnalysisSource)]
struct Source {
    text: Vec<u16>,
    locale: Vec<u16>,
}

impl IDWriteTextAnalysisSource_Impl for Source_Impl {
    fn GetTextAtPosition(&self, pos: u32, text: *mut *mut u16, len: *mut u32) -> windows::core::Result<()> {
        // SAFETY: DirectWrite's out pointers; the text lives as long as this object.
        unsafe {
            if (pos as usize) < self.text.len() {
                *text = self.text.as_ptr().add(pos as usize).cast_mut();
                *len = self.text.len() as u32 - pos;
            } else {
                *text = std::ptr::null_mut();
                *len = 0;
            }
        }
        Ok(())
    }

    fn GetTextBeforePosition(&self, pos: u32, text: *mut *mut u16, len: *mut u32) -> windows::core::Result<()> {
        // SAFETY: as above.
        unsafe {
            if pos > 0 && (pos as usize) <= self.text.len() {
                *text = self.text.as_ptr().cast_mut();
                *len = pos;
            } else {
                *text = std::ptr::null_mut();
                *len = 0;
            }
        }
        Ok(())
    }

    fn GetParagraphReadingDirection(&self) -> DWRITE_READING_DIRECTION {
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
    }

    fn GetLocaleName(&self, pos: u32, len: *mut u32, name: *mut *mut u16) -> windows::core::Result<()> {
        // SAFETY: as above; the tag is NUL-terminated.
        unsafe {
            *len = (self.text.len() as u32).saturating_sub(pos);
            *name = self.locale.as_ptr().cast_mut();
        }
        Ok(())
    }

    fn GetNumberSubstitution(
        &self,
        _pos: u32,
        len: *mut u32,
        substitution: windows::core::OutRef<IDWriteNumberSubstitution>,
    ) -> windows::core::Result<()> {
        // SAFETY: as above.
        unsafe { *len = 0 };
        let _ = substitution.write(None);
        Ok(())
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The installed face Windows draws the first letter of `cluster` with, in `locale` at `weight`: its file's path
/// and the face's index in it.
fn map_first(cluster: &str, locale: &str, weight: i32) -> Option<(String, u32)> {
    // SAFETY: plain DirectWrite calls on objects made here; the out buffers are sized from DirectWrite's own lengths.
    unsafe {
        let factory: IDWriteFactory2 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        let fallback = factory.GetSystemFontFallback().ok()?;
        let mut collection: Option<IDWriteFontCollection> = None;
        factory.GetSystemFontCollection(&mut collection, false).ok()?;
        let text: Vec<u16> = cluster.encode_utf16().collect();
        let n = text.len() as u32;
        if n == 0 {
            return None;
        }
        let source: IDWriteTextAnalysisSource = Source { text, locale: wide(locale) }.into();
        let (mut mapped_len, mut font, mut scale) = (0u32, None::<IDWriteFont>, 0f32);
        let base = wide("Segoe UI");
        fallback
            .MapCharacters(
                &source,
                0,
                n,
                collection.as_ref(),
                PCWSTR(base.as_ptr()),
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                &mut mapped_len,
                &mut font,
                &mut scale,
            )
            .ok()?;
        let face = font?.CreateFontFace().ok()?;
        let mut files = 0u32;
        face.GetFiles(&mut files, None).ok()?;
        let mut list: Vec<Option<IDWriteFontFile>> = vec![None; files as usize];
        face.GetFiles(&mut files, Some(list.as_mut_ptr())).ok()?;
        let file = list.first()?.as_ref()?;
        let mut key: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut key_size = 0u32;
        file.GetReferenceKey(&mut key as *mut _ as *mut *mut core::ffi::c_void, &mut key_size).ok()?;
        let local: IDWriteLocalFontFileLoader = file.GetLoader().ok()?.cast().ok()?;
        let len = local.GetFilePathLengthFromKey(key, key_size).ok()?;
        let mut path = vec![0u16; len as usize + 1];
        local.GetFilePathFromKey(key, key_size, &mut path).ok()?;
        Some((String::from_utf16_lossy(&path[..len as usize]), face.GetIndex()))
    }
}

/// A font file mapped read-only for the process (egui's font data borrows its bytes).
struct Mapped {
    at: *const u8,
    len: usize,
}

// SAFETY: a read-only view that is never unmapped.
unsafe impl Send for Mapped {}
// SAFETY: as above.
unsafe impl Sync for Mapped {}

impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: the view's own bytes, mapped for the process.
        unsafe { std::slice::from_raw_parts(self.at, self.len) }
    }
}

/// The font file at `path`, mapped once for the process.
fn mapped(path: &str) -> Option<Arc<dyn AsRef<[u8]> + Send + Sync>> {
    static FILES: OnceLock<Mutex<HashMap<String, Arc<Mapped>>>> = OnceLock::new();
    let files = FILES.get_or_init(Default::default);
    if let Some(m) = files.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
        return Some(m.clone());
    }
    let m = Arc::new(map_file(path)?);
    files.lock().unwrap_or_else(|e| e.into_inner()).insert(path.to_owned(), m.clone());
    Some(m)
}

fn map_file(path: &str) -> Option<Mapped> {
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ};
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Memory::*;
    let p = wide(path);
    // SAFETY: plain file and mapping calls on a path of ours; the handles are closed, the view stays.
    unsafe {
        let file = CreateFileW(PCWSTR(p.as_ptr()), GENERIC_READ.0, FILE_SHARE_READ, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None).ok()?;
        let mut size = 0i64;
        let sized = GetFileSizeEx(file, &mut size);
        let map = CreateFileMappingW(file, None, PAGE_READONLY, 0, 0, PCWSTR::null());
        let _ = CloseHandle(file);
        sized.ok()?;
        let map = map.ok()?;
        let view = MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0);
        let _ = CloseHandle(map);
        if view.Value.is_null() || size <= 0 {
            return None;
        }
        Some(Mapped { at: view.Value as *const u8, len: size as usize })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_letters_map_to_an_installed_face() {
        let Some((path, _)) = map_first("显示", "zh-CN", 400) else {
            eprintln!("no system fallback here: skipped");
            return;
        };
        assert!(std::path::Path::new(&path).exists(), "{path}");
        let m = mapped(&path).expect("the face's file maps");
        assert!((*m).as_ref().len() > 1 << 20);
    }
}
