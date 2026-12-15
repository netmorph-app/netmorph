// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Icons of the application: the default icons of the components and the
//! few more the main window uses, so that the full catalog is not embedded,
//! and the wordmark of the title bar.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(
    ExtraIcons,
    [
        Circle,
        Download,
        EthernetPort,
        ListTree,
        Lock,
        LockOpen,
        PanelBottomClose,
        RefreshCw,
        Save,
        Timer,
        Wifi,
        Wrench,
        Zap,
    ]
);

/// Wordmark for light backgrounds.
pub const WORDMARK: &str = "netmorph-wordmark.svg";

/// Wordmark for dark backgrounds.
pub const WORDMARK_DARK: &str = "netmorph-wordmark-dark.svg";

/// The default icons, [`ExtraIcons`] and the wordmark.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            WORDMARK => {
                return Ok(Some(Cow::Borrowed(include_bytes!(
                    "../../../../assets/netmorph-wordmark.svg"
                ))));
            }
            WORDMARK_DARK => {
                return Ok(Some(Cow::Borrowed(include_bytes!(
                    "../../../../assets/netmorph-wordmark-dark.svg"
                ))));
            }
            _ => {}
        }
        match ExtraIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        Ok(paths)
    }
}
