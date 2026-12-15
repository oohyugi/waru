//! Icons bundled into the binary, served to gpui as `icons/<name>.svg`.

use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

const ICONS: &[(&str, &[u8])] = &[
    ("icons/back.svg", include_bytes!("../assets/icons/back.svg")),
    ("icons/home.svg", include_bytes!("../assets/icons/home.svg")),
    (
        "icons/assert.svg",
        include_bytes!("../assets/icons/assert.svg"),
    ),
    (
        "icons/popup.svg",
        include_bytes!("../assets/icons/popup.svg"),
    ),
    ("icons/send.svg", include_bytes!("../assets/icons/send.svg")),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}
