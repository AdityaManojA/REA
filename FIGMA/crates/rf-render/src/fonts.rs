//! Fonts bundled into the binary (see `assets/fonts/README.md` for sources and licences) and
//! the family list for font pickers. The font files are embedded unmodified.

use parley::fontique::{Blob, Collection, FontStyle};
use parley::FontContext;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

/// Family used for text whose `family` is empty, and for unknown family names.
pub const DEFAULT_FAMILY: &str = "Inter";
/// Tried after the requested and default families, for scripts they do not cover.
pub(crate) const FALLBACK_FAMILY: &str = "Noto Sans";

macro_rules! font {
    ($path:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/", $path))
    };
}

/// Every bundled font file, in the order families are listed.
static FONT_FILES: &[&[u8]] = &[
    font!("inter/Inter[opsz,wght].ttf"),
    font!("inter/Inter-Italic[opsz,wght].ttf"),
    font!("roboto/Roboto[wdth,wght].ttf"),
    font!("roboto/Roboto-Italic[wdth,wght].ttf"),
    font!("ibmplexsans/IBMPlexSans[wdth,wght].ttf"),
    font!("ibmplexsans/IBMPlexSans-Italic[wdth,wght].ttf"),
    font!("notosans/NotoSans[wdth,wght].ttf"),
    font!("notosans/NotoSans-Italic[wdth,wght].ttf"),
    font!("sourceserif4/SourceSerif4[opsz,wght].ttf"),
    font!("sourceserif4/SourceSerif4-Italic[opsz,wght].ttf"),
    font!("playfairdisplay/PlayfairDisplay[wght].ttf"),
    font!("playfairdisplay/PlayfairDisplay-Italic[wght].ttf"),
    font!("bebasneue/BebasNeue-Regular.ttf"),
    font!("jetbrainsmono/JetBrainsMono[wght].ttf"),
    font!("jetbrainsmono/JetBrainsMono-Italic[wght].ttf"),
    font!("ibmplexmono/IBMPlexMono-Thin.ttf"),
    font!("ibmplexmono/IBMPlexMono-ThinItalic.ttf"),
    font!("ibmplexmono/IBMPlexMono-ExtraLight.ttf"),
    font!("ibmplexmono/IBMPlexMono-ExtraLightItalic.ttf"),
    font!("ibmplexmono/IBMPlexMono-Light.ttf"),
    font!("ibmplexmono/IBMPlexMono-LightItalic.ttf"),
    font!("ibmplexmono/IBMPlexMono-Regular.ttf"),
    font!("ibmplexmono/IBMPlexMono-Italic.ttf"),
    font!("ibmplexmono/IBMPlexMono-Medium.ttf"),
    font!("ibmplexmono/IBMPlexMono-MediumItalic.ttf"),
    font!("ibmplexmono/IBMPlexMono-SemiBold.ttf"),
    font!("ibmplexmono/IBMPlexMono-SemiBoldItalic.ttf"),
    font!("ibmplexmono/IBMPlexMono-Bold.ttf"),
    font!("ibmplexmono/IBMPlexMono-BoldItalic.ttf"),
];

/// One blob per file, shared by every collection so renderers see the same font data ids.
fn blobs() -> &'static [Blob<u8>] {
    static BLOBS: OnceLock<Vec<Blob<u8>>> = OnceLock::new();
    BLOBS.get_or_init(|| FONT_FILES.iter().map(|b| Blob::new(Arc::new(*b))).collect())
}

/// Registers every bundled font into `collection` (which keeps its system fonts) and returns
/// the bundled family names in first-registered order, without duplicates.
pub(crate) fn register_bundled(collection: &mut Collection) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for blob in blobs() {
        for (id, _) in collection.register_fonts(blob.clone(), None) {
            if let Some(name) = collection.family_name(id) {
                if !names.iter().any(|n| n == name) {
                    names.push(name.to_owned());
                }
            }
        }
    }
    names
}

/// A font family a text node can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFamilyInfo {
    pub name: String,
    /// Embedded in the app (same on every machine), as opposed to installed on this one.
    pub bundled: bool,
    /// Has an italic or oblique face (or an italic/slant axis).
    pub has_italic: bool,
    /// Named weight steps (100, 200, … 900) the family provides: every step inside a
    /// variable font's `wght` range, and each static face's weight rounded to a step.
    /// Never empty.
    pub weights: Vec<u16>,
}

/// Bundled families first (in bundle order), then system families sorted case-insensitively,
/// without duplicates. Computed once per process.
pub fn font_families() -> &'static [FontFamilyInfo] {
    static LIST: OnceLock<Vec<FontFamilyInfo>> = OnceLock::new();
    LIST.get_or_init(|| {
        let mut fonts = FontContext::new();
        let bundled = register_bundled(&mut fonts.collection);
        families_of(&mut fonts.collection, &bundled)
    })
}

/// The listing for `font_families`, from a collection with the bundled fonts registered.
pub(crate) fn families_of(collection: &mut Collection, bundled: &[String]) -> Vec<FontFamilyInfo> {
    let names: Vec<String> = collection.family_names().filter(|n| !bundled.iter().any(|b| b.eq_ignore_ascii_case(n))).map(str::to_owned).collect();
    let named = names.into_iter().filter_map(|n| collection.family_id(&n).map(|id| (id, n))).collect();
    let system: BTreeMap<String, String> = one_name_per_family(named).into_iter().map(|n| (n.to_lowercase(), n)).collect();
    let mut out = Vec::new();
    for (name, is_bundled) in bundled.iter().map(|n| (n, true)).chain(system.values().map(|n| (n, false))) {
        let Some(family) = collection.family_by_name(name) else { continue };
        let mut weights = Vec::new();
        let mut has_italic = false;
        for font in family.fonts() {
            has_italic |= font.style() != FontStyle::Normal || font.has_italic_axis() || font.has_slant_axis();
            match font.axes().iter().find(|a| a.tag == *b"wght") {
                Some(axis) => weights.extend((1..=9).map(|s| s * 100).filter(|w| (axis.min..=axis.max).contains(&f32::from(*w)))),
                None => weights.push(weight_step(font.weight().value())),
            }
        }
        weights.sort_unstable();
        weights.dedup();
        if weights.is_empty() {
            weights.push(400);
        }
        out.push(FontFamilyInfo { name: name.clone(), bundled: is_bundled, has_italic, weights });
    }
    out
}

/// One name for each family. The system lists a family under every name it has (often an
/// English one and one in the font's own script); a plain-ASCII name wins because the
/// interface font can always show it.
fn one_name_per_family<I: PartialEq>(named: Vec<(I, String)>) -> Vec<String> {
    let mut kept: Vec<(I, String)> = Vec::new();
    for (id, name) in named {
        match kept.iter_mut().find(|(k, _)| *k == id) {
            Some((_, have)) if !have.is_ascii() && name.is_ascii() => *have = name,
            Some(_) => {}
            None => kept.push((id, name)),
        }
    }
    kept.into_iter().map(|(_, n)| n).collect()
}

/// `w` rounded to the nearest of 100, 200, … 900.
fn weight_step(w: f32) -> u16 {
    if !w.is_finite() {
        return 400;
    }
    ((w / 100.0).round().clamp(1.0, 9.0) as u16) * 100
}

#[cfg(test)]
pub(crate) fn bundled_file_count() -> usize {
    FONT_FILES.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextLayouter;
    use rf_model::TextProps;

    const BUNDLED: [&str; 9] = [
        "Inter",
        "Roboto",
        "IBM Plex Sans",
        "Noto Sans",
        "Source Serif 4",
        "Playfair Display",
        "Bebas Neue",
        "JetBrains Mono",
        "IBM Plex Mono",
    ];

    fn styled(family: &str, weight: u16, italic: bool) -> TextProps {
        TextProps { family: family.into(), weight, italic, ..TextProps::new("Hamburgefonstiv", 40.0) }
    }

    /// Font data id of the first run of `p` (None without glyphs).
    fn font_id(l: &mut TextLayouter, p: &TextProps) -> Option<(u64, u32)> {
        l.layout(p, f64::INFINITY).run_fonts().first().map(|r| (r.0, r.1))
    }

    fn blob_of(file: usize) -> (u64, u32) {
        (blobs()[file].id(), 0)
    }

    #[test]
    fn a_family_listed_under_two_names_keeps_its_ascii_one() {
        let named = vec![(1, "ＭＳ ゴシック".to_string()), (2, "Arial".to_string()), (1, "MS Gothic".to_string()), (3, "宋体".to_string()), (2, "Arial Alt".to_string())];
        assert_eq!(one_name_per_family(named), ["MS Gothic", "Arial", "宋体"]);
    }

    #[test]
    fn every_bundled_file_registers_and_every_family_is_listed_as_bundled() {
        let mut alone = Collection::new(parley::fontique::CollectionOptions { shared: false, system_fonts: false });
        for blob in blobs() {
            assert!(!alone.register_fonts(blob.clone(), None).is_empty(), "a bundled file registered no font");
        }
        assert_eq!(register_bundled(&mut alone), BUNDLED, "re-registering is harmless");
        assert_eq!(bundled_file_count(), 29);
        let list = font_families();
        let bundled: Vec<&str> = list.iter().take_while(|f| f.bundled).map(|f| f.name.as_str()).collect();
        assert_eq!(bundled, BUNDLED, "bundled families come first, in bundle order");
        assert_eq!(list.iter().filter(|f| f.bundled).count(), BUNDLED.len());
        let get = |n: &str| list.iter().find(|f| f.name == n).unwrap();
        let all: Vec<u16> = (1..=9).map(|s| s * 100).collect();
        assert_eq!(get("Inter").weights, all);
        assert!(get("Inter").has_italic && get("IBM Plex Mono").has_italic);
        assert_eq!(get("IBM Plex Mono").weights, [100, 200, 300, 400, 500, 600, 700]);
        assert_eq!(get("Bebas Neue").weights, [400]);
        assert!(!get("Bebas Neue").has_italic);
        assert_eq!(get("Playfair Display").weights, [400, 500, 600, 700, 800, 900]);
        // System families: sorted case-insensitively, no duplicates, none repeats a bundled name.
        let system: Vec<String> = list.iter().filter(|f| !f.bundled).map(|f| f.name.to_lowercase()).collect();
        let mut sorted = system.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(system, sorted);
        assert!(system.iter().all(|s| !BUNDLED.iter().any(|b| b.eq_ignore_ascii_case(s))));
        assert!(list.iter().all(|f| !f.weights.is_empty()));
        println!("{} families ({} system)", list.len(), system.len());
    }

    #[test]
    fn default_and_unknown_families_resolve_to_bundled_inter() {
        let mut l = TextLayouter::new();
        let inter = Some(blob_of(0));
        assert_eq!(font_id(&mut l, &styled("", 400, false)), inter);
        assert_eq!(font_id(&mut l, &styled("Inter", 400, false)), inter);
        assert_eq!(font_id(&mut l, &styled("No Such Family 123", 400, false)), inter);
        assert_eq!(font_id(&mut l, &styled("", 400, true)), Some(blob_of(1)), "italic face");
        assert_eq!(font_id(&mut l, &styled("Playfair Display", 400, false)), Some(blob_of(10)));
        assert_eq!(font_id(&mut l, &styled("Bebas Neue", 400, false)), Some(blob_of(12)));
        // Static faces: weight picks the file.
        assert_eq!(font_id(&mut l, &styled("IBM Plex Mono", 700, true)), Some(blob_of(28)));
        // The blob ids above are the embedded files: a system font of the same name (this test
        // machine has Inter installed) does not take over.
        // Odd inputs do not panic.
        for w in [0, 1, 99, 950, u16::MAX] {
            assert!(l.layout(&styled("Nope", w, true), 50.0).has_glyphs());
        }
        assert!(l.layout(&styled(&"x".repeat(500), 400, false), 50.0).has_glyphs());
    }

    #[test]
    fn weight_moves_the_variable_axis_and_changes_advances() {
        let mut l = TextLayouter::new();
        for family in ["", "Roboto", "Source Serif 4", "JetBrains Mono"] {
            let regular = l.layout(&styled(family, 400, false), f64::INFINITY);
            let bold = l.layout(&styled(family, 700, false), f64::INFINITY);
            let (r, b) = (&regular.run_fonts()[0], &bold.run_fonts()[0]);
            assert_eq!((r.0, r.1), (b.0, b.1), "{family}: same variable font file");
            assert_ne!(r.2, b.2, "{family}: different wght coordinates");
            if family != "JetBrains Mono" {
                assert!(bold.width() > regular.width(), "{family}: {} vs {}", bold.width(), regular.width());
            }
        }
    }

    #[test]
    fn italic_uses_the_italic_face() {
        let mut l = TextLayouter::new();
        for (family, upright, italic) in [("", 0, 1), ("Roboto", 2, 3), ("Source Serif 4", 8, 9), ("Playfair Display", 10, 11)] {
            let (up, it) = (l.layout(&styled(family, 400, false), f64::INFINITY), l.layout(&styled(family, 400, true), f64::INFINITY));
            let (a, b) = (up.run_fonts(), it.run_fonts());
            assert_eq!((a[0].0, a[0].1), blob_of(upright), "{family}");
            assert_eq!((b[0].0, b[0].1), blob_of(italic), "{family}");
            assert_ne!(up.glyph_xs(), it.glyph_xs(), "{family}: different advances");
        }
    }

    #[test]
    fn layout_cache_distinguishes_family_weight_and_italic() {
        use rf_model::{Color, Document, NewNode, NodeKind, NodeProps, Paint};
        let mut doc = Document::new(1);
        let variants = [styled("", 400, false), styled("Roboto", 400, false), styled("", 700, false), styled("", 400, true)];
        for (i, p) in variants.iter().enumerate() {
            let mut n = NewNode::new(NodeKind::Text, "t", kurbo::Size::new(500.0, 60.0));
            n.props = NodeProps::Text(p.clone());
            n.fills = vec![Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })];
            doc.insert(doc.first_page(), i, n).unwrap();
        }
        let mut l = TextLayouter::new();
        let mut scene = vello::Scene::new();
        let view = rf_scene::Viewport { pan: kurbo::Vec2::ZERO, zoom: 1.0 };
        crate::build_scene_with(&doc, &view, &mut l, &mut scene);
        assert_eq!(l.cache_len(), 4);
        let fonts: Vec<_> = variants.iter().map(|p| l.layout_cached(p, 500.0).run_fonts()[0].clone()).collect();
        for i in 0..4 {
            for j in i + 1..4 {
                assert_ne!(fonts[i], fonts[j], "{i} vs {j}");
            }
        }
    }

    #[test]
    fn faux_italic_for_a_family_without_italic_does_not_panic() {
        let mut l = TextLayouter::new();
        let p = styled("Bebas Neue", 400, true);
        let layout = l.layout(&p, f64::INFINITY);
        assert_eq!(layout.run_fonts()[0].0, blobs()[12].id());
        let mut scene = vello::Scene::new();
        layout.draw(&mut scene, kurbo::Affine::IDENTITY, vello::peniko::Color::BLACK, vello::peniko::Fill::NonZero);
    }

    #[test]
    fn weight_steps_round_and_clamp() {
        assert_eq!(weight_step(400.0), 400);
        assert_eq!(weight_step(449.0), 400);
        assert_eq!(weight_step(450.0), 500);
        assert_eq!(weight_step(10.0), 100);
        assert_eq!(weight_step(1000.0), 900);
        assert_eq!(weight_step(f32::NAN), 400);
    }

    /// Every bundled family directory ships its licence (the installer copies these too), and
    /// every bundled font file sits in such a directory.
    #[test]
    fn every_font_directory_has_a_licence_file() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
        let mut dirs = 0;
        for entry in std::fs::read_dir(&root).unwrap() {
            let path = entry.unwrap().path();
            if !path.is_dir() {
                continue;
            }
            dirs += 1;
            let names: Vec<String> =
                std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            let licence = names.iter().find(|n| matches!(n.as_str(), "OFL.txt" | "LICENSE.txt" | "LICENSE"));
            let licence = licence.unwrap_or_else(|| panic!("{} has no licence file", path.display()));
            let text = std::fs::read_to_string(path.join(licence)).unwrap();
            assert!(
                text.contains("SIL Open Font License, Version 1.1") || text.contains("Apache License"),
                "{}: unexpected licence",
                path.display()
            );
            assert!(names.iter().any(|n| n.ends_with(".ttf") || n.ends_with(".otf")), "{} has no font", path.display());
        }
        assert_eq!(dirs, BUNDLED.len());
        let src = include_str!("fonts.rs");
        for line in src.lines().filter(|l| l.trim_start().starts_with("font!(\"")) {
            let rel = line.split('"').nth(1).unwrap();
            let dir = rel.split('/').next().unwrap();
            assert!(root.join(dir).join("OFL.txt").exists(), "{rel}");
        }
    }
}
