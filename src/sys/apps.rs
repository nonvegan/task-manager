//! Names and icons of Store apps.

use std::sync::Arc;

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::Shell::{
    IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SHLoadIndirectString, SIGDN_NORMALDISPLAY,
    SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT,
};
use windows::core::{HSTRING, Interface, PCWSTR};

use super::files::bitmap_picture;
use super::registry::Key;
use super::{wide, wide_at};
use crate::model::{FileInfo, Picture};

/// `app` is what the Start menu calls it: family name, `!`, and the app.
pub fn read(app: &str, size: u32) -> FileInfo {
    let mut info = FileInfo::default();
    let path = HSTRING::from(format!(r"shell:AppsFolder\{app}"));
    if let Ok(item) = unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&path, None::<&IBindCtx>) } {
        if let Ok(name) = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) } {
            info.description = Some(unsafe { wide_at(name.0) }.into());
            unsafe { CoTaskMemFree(Some(name.0.cast())) };
        }
        info.icon = item.cast().ok().and_then(|item| picture(&item, size)).map(Arc::new);
    }
    if let Some(package) = app.split('!').next().and_then(Package::of_family) {
        info.description = info.description.or(package.name.map(Into::into));
        info.publisher = package.publisher.map(Into::into);
    }
    info
}

fn picture(item: &IShellItemImageFactory, size: u32) -> Option<Picture> {
    let size = SIZE { cx: size as i32, cy: size as i32 };
    let bitmap = unsafe { item.GetImage(size, SIIGBF_ICONONLY | SIIGBF_RESIZETOFIT) }.ok()?;
    let picture = bitmap_picture(bitmap, None);
    let _ = unsafe { DeleteObject(bitmap.into()) };
    picture
}

/// What Windows notes about an installed package.
#[derive(Default)]
pub struct Package {
    pub name: Option<String>,
    pub publisher: Option<String>,
    pub folder: Option<String>,
    /// Its first app.
    pub app: Option<String>,
}

const PACKAGES: &str =
    r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

impl Package {
    pub fn of_family(family: &str) -> Option<Self> {
        let (name, publisher) = family.rsplit_once('_')?;
        let packages = Key::open(HKEY_CURRENT_USER, PACKAGES)?;
        let full = packages.keys().into_iter().find(|full| {
            // Parts with languages or sizes belong to the same family, but have no app.
            full.split('_').next().is_some_and(|start| start.eq_ignore_ascii_case(name))
                && full.rsplit('_').next().is_some_and(|end| end.eq_ignore_ascii_case(publisher))
                && !full.contains("_split.")
                && !full.contains("_neutral_~_")
        })?;
        let key = packages.key(&full)?;
        let text = |value: &str| key.text(value).map(|text| indirect(&text)).filter(|text| !text.is_empty());
        Some(Self {
            name: text("DisplayName"),
            publisher: text("PublisherDisplayName"),
            folder: key.text("PackageRootFolder"),
            app: key.keys().into_iter().next().map(|app| format!("{family}!{app}")),
        })
    }
}

/// Looks up texts such as `@{Package?ms-resource://...}`.
pub fn indirect(text: &str) -> String {
    if !text.starts_with('@') {
        return text.to_string();
    }
    let text = HSTRING::from(text);
    let mut found = [0u16; 512];
    match unsafe { SHLoadIndirectString(PCWSTR(text.as_ptr()), &mut found, None) } {
        Ok(()) => wide(&found),
        Err(_) => String::new(),
    }
}
