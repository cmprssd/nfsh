//! Heat's UI fonts: a `RimeTtfAsset` ebx (`UI/Fonts/<family>/<family>-TTF`) names, in
//! its `FontResource`, a res holding the TrueType file itself, unchanged.

use crate::ebx::Partition;
use crate::store::Store;
use crate::{Result, bail};

/// The font Heat's HUD numbers and labels are set in: DIN Pro, condensed black.
pub const HUD: &str = "UI/Fonts/DINPro-Cond-Black/DINPro-Cond-Black-TTF";

/// The TrueType file the font asset `name` holds.
pub fn ttf(store: &Store, name: &str) -> Result<Vec<u8>> {
    let Some(asset) = store.ebx(name) else {
        bail!("no ebx named {name} in the store");
    };
    let mut entries = store.entries()?;
    let data = entries.read(asset.location)?;
    let id = Partition::parse(&data)?.resource("FontResource")?;
    let found = store
        .superbundles
        .iter()
        .flat_map(|sb| &sb.bundles)
        .flat_map(|b| &b.bundle.res)
        .find(|r| r.id == id);
    let Some(res) = found else {
        bail!("{name}: its res {id:016x} is not in the store");
    };
    let font = entries.read(res.asset.location)?;
    // TrueType outlines (1.0) or `true`; CFF (`OTTO`) isn't expected here.
    if !matches!(font.get(..4), Some([0, 1, 0, 0] | b"true")) {
        bail!("{name}: its res is not a TrueType file");
    }
    Ok(font)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_hud_font_is_a_truetype_file() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(Path::new(&dir)).unwrap();
        let font = ttf(&store, HUD).unwrap();
        assert_eq!(font.len(), 106_088);
        assert!(ttf(&store, "UI/Fonts/None").is_err());
    }
}
