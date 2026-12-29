use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use pop_sim::types::{LevelRecord, WorldParams};

use crate::amiga::{
    self, match_world_index, AmigaLandFile, HanlonBank, IntroBinaryData, PopsamBank,
};
use crate::dos::{self, KeyBindings};
use crate::ofs::AdfImage;
use crate::planar::{clean_room_fallback_font, Palette, Surface};

const CLIFF_SKIRT_SW_IDX: usize = 0x4c;
const CLIFF_SKIRT_SE_IDX: usize = 0x4d;
const POINTER_ARROW_IDX: usize = 0x81;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetMode {
    Hybrid,
    AmigaOnly,
    DosOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TilePref {
    #[default]
    Amiga,
    Dos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldVisualSource {
    Amiga,
    Dos,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AssetLoadConfig {
    pub amiga_paths: Vec<PathBuf>,
    pub dos_path: Option<PathBuf>,
    pub tile_pref: TilePref,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AssetDiagnostics {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub searched_paths: Vec<PathBuf>,
    pub missing_items: Vec<String>,
}

impl AssetDiagnostics {
    pub fn summary(&self) -> String {
        let mut out = String::from("Asset diagnostics:");
        for err in &self.errors {
            out.push_str("\n  error: ");
            out.push_str(err);
        }
        for item in &self.missing_items {
            out.push_str("\n  missing: ");
            out.push_str(item);
        }
        for path in &self.searched_paths {
            out.push_str("\n  searched: ");
            out.push_str(&path.display().to_string());
        }
        for warn in &self.warnings {
            out.push_str("\n  warning: ");
            out.push_str(warn);
        }
        out.push_str(
            "\n  hint: supply --dos <DATA_DIR> and/or --amiga <POPULOUS.ADF|DIR> (multiple --amiga flags merge disks).",
        );
        out
    }
}

impl fmt::Display for AssetDiagnostics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.summary())
    }
}

impl std::error::Error for AssetDiagnostics {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldAssets {
    pub params: WorldParams,
    pub tiles: Vec<Surface>,
    pub tiles_source: WorldVisualSource,
    pub sprites: Vec<Surface>,
    pub cliff_skirt_sw: Option<Surface>,
    pub cliff_skirt_se: Option<Surface>,
    pub monsters: Vec<Surface>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioAssets {
    pub popsam: Option<PopsamBank>,
    pub gmusic1: Option<HanlonBank>,
    pub gwords: Option<HanlonBank>,
    pub gwords_stubbed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PresentationAssets {
    pub qaz: Option<Surface>,
    pub demo: Option<Surface>,
    pub lord: Option<Surface>,
    pub lord_palette: Option<Palette>,
    pub load_pic: Option<Surface>,
    pub load_palette: Option<Palette>,
    pub mouths: Vec<Surface>,
    pub intro: Option<IntroBinaryData>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetPack {
    pub mode: AssetMode,
    pub worlds: Vec<WorldAssets>,
    pub gameplay_palette: Palette,
    pub icons: Vec<Surface>,
    pub font: Vec<Surface>,
    pub font_is_fallback: bool,
    pub levels_original: Vec<LevelRecord>,
    pub levels_promised: Vec<LevelRecord>,
    pub keys: KeyBindings,
    pub keys_from_file: bool,
    pub audio: AudioAssets,
    pub presentation: PresentationAssets,
    pub diagnostics: AssetDiagnostics,
}

enum AmigaSource {
    Adf { label: String, image: AdfImage },
    Dir { path: PathBuf, files: BTreeMap<String, PathBuf> },
}

impl AmigaSource {
    fn label(&self) -> String {
        match self {
            Self::Adf { label, .. } => label.clone(),
            Self::Dir { path, .. } => path.display().to_string(),
        }
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        match self {
            Self::Adf { image, .. } => image.read_file(name),
            Self::Dir { files, .. } => {
                let key = name.trim_start_matches('/').to_ascii_lowercase();
                let path = files.get(&key)?;
                fs::read(path).ok()
            }
        }
    }
}

struct AmigaBundle {
    sources: Vec<AmigaSource>,
    lands: Vec<(String, AmigaLandFile)>,
    sprites_by_id: BTreeMap<usize, Vec<Surface>>,
    monsters: Vec<Surface>,
    icons: Vec<Surface>,
    prg_font: Vec<Surface>,
    font_dat: Vec<Surface>,
    levels: Vec<LevelRecord>,
    audio: AudioAssets,
    presentation: PresentationAssets,
}

impl AmigaBundle {
    fn has_usable_data(&self) -> bool {
        !self.lands.is_empty() && self.sprites_by_id.contains_key(&0)
    }

    fn sprites_for(&self, spr_id: i16) -> Option<&Vec<Surface>> {
        if spr_id >= 0 {
            if let Some(s) = self.sprites_by_id.get(&(spr_id as usize)) {
                return Some(s);
            }
        }
        self.sprites_by_id.get(&0)
    }

    fn read_first(&self, name: &str) -> Option<Vec<u8>> {
        self.sources.iter().find_map(|s| s.read(name))
    }
}

struct DosBundle {
    worlds: Vec<WorldParams>,
    lands: BTreeMap<usize, Vec<Surface>>,
    sprites: BTreeMap<usize, (Vec<Surface>, Vec<Surface>)>,
    icons: Vec<Surface>,
    font: Vec<Surface>,
    levels_original: Vec<LevelRecord>,
    levels_promised: Vec<LevelRecord>,
    keys: Option<KeyBindings>,
    qaz: Option<Surface>,
    lord: Option<Surface>,
    lord_palette: Option<Palette>,
    load_pic: Option<Surface>,
    load_palette: Option<Palette>,
}

fn index_dir_ci(dir: &Path) -> Option<BTreeMap<String, PathBuf>> {
    let entries = fs::read_dir(dir).ok()?;
    let mut map = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                map.insert(name.to_ascii_lowercase(), path);
            }
        }
    }
    Some(map)
}

fn read_ci_file(files: &BTreeMap<String, PathBuf>, name: &str) -> Option<Vec<u8>> {
    let path = files.get(&name.to_ascii_lowercase())?;
    fs::read(path).ok()
}

fn load_amiga_sources(paths: &[PathBuf], diag: &mut AssetDiagnostics) -> Vec<AmigaSource> {
    let mut sources = Vec::new();
    for path in paths {
        diag.searched_paths.push(path.clone());
        if !path.exists() {
            diag.errors
                .push(format!("Amiga path not found: {}", path.display()));
            continue;
        }
        if path.is_dir() {
            if let Some(files) = index_dir_ci(path) {
                // If a directory contains ADF files directly rather than extracted files,
                // parse them in sorted order so callers can pass either an ADF or its folder.
                let mut adf_files: Vec<PathBuf> = files
                    .iter()
                    .filter(|(k, _)| k.ends_with(".adf"))
                    .map(|(_, p)| p.clone())
                    .collect();
                adf_files.sort();
                if !adf_files.is_empty() && !files.contains_key("land0") {
                    for adf_path in adf_files {
                        load_single_adf(&adf_path, &mut sources, diag);
                    }
                } else {
                    sources.push(AmigaSource::Dir {
                        path: path.clone(),
                        files,
                    });
                }
            } else {
                diag.errors
                    .push(format!("unreadable Amiga directory: {}", path.display()));
            }
        } else {
            load_single_adf(path, &mut sources, diag);
        }
    }
    sources
}

fn load_single_adf(path: &Path, sources: &mut Vec<AmigaSource>, diag: &mut AssetDiagnostics) {
    match fs::read(path) {
        Ok(bytes) => match AdfImage::parse(&bytes) {
            Ok(image) => sources.push(AmigaSource::Adf {
                label: path.display().to_string(),
                image,
            }),
            Err(err) => diag
                .errors
                .push(format!("failed to parse ADF {}: {err}", path.display())),
        },
        Err(err) => diag
            .errors
            .push(format!("failed to read ADF {}: {err}", path.display())),
    }
}

fn load_amiga_bundle(paths: &[PathBuf], diag: &mut AssetDiagnostics) -> Option<AmigaBundle> {
    if paths.is_empty() {
        return None;
    }
    let sources = load_amiga_sources(paths, diag);
    if sources.is_empty() {
        return None;
    }

    let mut bundle = AmigaBundle {
        sources,
        lands: Vec::new(),
        sprites_by_id: BTreeMap::new(),
        monsters: Vec::new(),
        icons: Vec::new(),
        prg_font: Vec::new(),
        font_dat: Vec::new(),
        levels: Vec::new(),
        audio: AudioAssets::default(),
        presentation: PresentationAssets::default(),
    };

    for src in &bundle.sources {
        let src_label = src.label();
        for n in 0..=8usize {
            let fname = format!("land{n}");
            if let Some(raw) = src.read(&fname) {
                match amiga::parse_land_file(&raw) {
                    Ok(land) => {
                        if land.had_editor_footer {
                            diag.warnings.push(format!(
                                "{src_label}:{fname} had 160-byte Graphics Editor footer (ignored)"
                            ));
                        }
                        bundle.lands.push((format!("{src_label}:{fname}"), land));
                    }
                    Err(err) => diag
                        .warnings
                        .push(format!("failed parsing {src_label}:{fname}: {err}")),
                }
            }
            let sname = format!("sprites{n}.dat");
            if let std::collections::btree_map::Entry::Vacant(e) = bundle.sprites_by_id.entry(n) {
                if let Some(raw) = src.read(&sname) {
                    match amiga::parse_sprites_file(&raw) {
                        Ok(sprs) => {
                            e.insert(sprs);
                        }
                        Err(err) => diag
                            .warnings
                            .push(format!("failed parsing {src_label}:{sname}: {err}")),
                    }
                }
            }
        }
    }

    if let Some(raw) = bundle.read_first("spr_320.dat") {
        match amiga::parse_spr320_file(&raw) {
            Ok(m) => bundle.monsters = m,
            Err(err) => diag.warnings.push(format!("failed parsing spr_320.dat: {err}")),
        }
    }
    if let Some(raw) = bundle.read_first("font.dat") {
        match amiga::parse_font_dat(&raw) {
            Ok(f) => bundle.font_dat = f,
            Err(err) => diag.warnings.push(format!("failed parsing font.dat: {err}")),
        }
    }
    if let Some(raw) = bundle.read_first("populous.prg") {
        match amiga::parse_embedded_prg_media(&raw) {
            Ok((_layout, icons, font)) => {
                bundle.icons = icons;
                bundle.prg_font = font;
            }
            Err(err) => diag.warnings.push(format!(
                "populous.prg embedded icons/font unavailable ({err}); falling back cleanly"
            )),
        }
    } else {
        diag.warnings
            .push("Amiga populous.prg not found; using fallback icons/font".into());
    }
    if let Some(raw) = bundle.read_first("level.dat") {
        match amiga::parse_level_dat_be(&raw) {
            Ok(lv) => bundle.levels = lv,
            Err(err) => diag.warnings.push(format!("failed parsing Amiga level.dat: {err}")),
        }
    }

    if let Some(raw) = bundle.read_first("popsam") {
        match amiga::parse_popsam(&raw) {
            Ok(bank) => bundle.audio.popsam = Some(bank),
            Err(err) => diag.warnings.push(format!("failed parsing popsam: {err}")),
        }
    }
    if let Some(raw) = bundle.read_first("gmusic1") {
        match amiga::parse_hanlon_bank(&raw) {
            Ok(bank) => bundle.audio.gmusic1 = Some(bank),
            Err(err) => diag.warnings.push(format!("failed parsing gmusic1: {err}")),
        }
    }
    if let Some(raw) = bundle.read_first("gwords") {
        match amiga::parse_hanlon_bank(&raw) {
            Ok(bank) => {
                bundle.audio.gwords_stubbed = bank.has_stubbed_speech();
                if bundle.audio.gwords_stubbed {
                    diag.warnings
                        .push("gwords contains stubbed (<=4B) speech notes".into());
                }
                bundle.audio.gwords = Some(bank);
            }
            Err(err) => diag.warnings.push(format!("failed parsing gwords: {err}")),
        }
    }

    if let Some(raw) = bundle.read_first("qaz.pic") {
        match amiga::parse_pic_4plane(&raw) {
            Ok((surf, _)) => bundle.presentation.qaz = Some(surf),
            Err(err) => diag.warnings.push(format!("failed parsing qaz.pic: {err}")),
        }
    }
    if let Some(raw) = bundle.read_first("demo.pic") {
        match amiga::parse_pic_4plane(&raw) {
            Ok((surf, _)) => bundle.presentation.demo = Some(surf),
            Err(err) => diag.warnings.push(format!("failed parsing demo.pic: {err}")),
        }
    }
    if let Some(raw) = bundle.read_first("lord.pic") {
        match amiga::parse_pic_4plane(&raw) {
            Ok((surf, pal)) => {
                bundle.presentation.lord = Some(surf);
                bundle.presentation.lord_palette = pal;
            }
            Err(err) => diag.warnings.push(format!("failed parsing lord.pic: {err}")),
        }
    }
    if let Some(raw) = bundle.read_first("load.pic") {
        match amiga::parse_load_pic(&raw) {
            Ok((surf, pal)) => {
                bundle.presentation.load_pic = Some(surf);
                bundle.presentation.load_palette = Some(pal);
            }
            Err(err) => diag.warnings.push(format!("failed parsing load.pic: {err}")),
        }
    }
    if let Some(raw) = bundle.read_first("mouths.pic") {
        match amiga::parse_mouths_pic(&raw) {
            Ok(frames) => bundle.presentation.mouths = frames,
            Err(err) => diag.warnings.push(format!("failed parsing mouths.pic: {err}")),
        }
    }
    if let Some(raw) = bundle.read_first("populous") {
        match amiga::parse_intro_hunk(&raw) {
            Ok(intro) => bundle.presentation.intro = Some(intro),
            Err(err) => diag
                .warnings
                .push(format!("failed parsing populous intro executable: {err}")),
        }
    }

    if !bundle.has_usable_data() {
        diag.missing_items
            .push("Amiga land0..N and sprites0.dat".into());
        return None;
    }
    Some(bundle)
}

fn load_dos_bundle(path: &Path, diag: &mut AssetDiagnostics) -> Option<DosBundle> {
    diag.searched_paths.push(path.to_path_buf());
    if !path.exists() {
        diag.errors
            .push(format!("DOS data path not found: {}", path.display()));
        return None;
    }
    let Some(files) = index_dir_ci(path) else {
        diag.errors
            .push(format!("unreadable DOS data directory: {}", path.display()));
        return None;
    };

    let Some(world_raw) = read_ci_file(&files, "WORLD.DAT") else {
        diag.missing_items.push("DOS WORLD.DAT".into());
        return None;
    };
    let worlds = match dos::parse_world_dat(&world_raw) {
        Ok(w) => w,
        Err(err) => {
            diag.errors.push(format!("failed parsing WORLD.DAT: {err}"));
            return None;
        }
    };

    let mut lands = BTreeMap::new();
    for i in 0..=8usize {
        if let Some(raw) = read_ci_file(&files, &format!("VGALAND{i}.DAT")) {
            match dos::parse_vgaland(&raw) {
                Ok(tiles) => {
                    lands.insert(i, tiles);
                }
                Err(err) => diag
                    .warnings
                    .push(format!("failed parsing VGALAND{i}.DAT: {err}")),
            }
        }
    }
    if !lands.contains_key(&0) {
        diag.missing_items.push("DOS VGALAND0.DAT".into());
        return None;
    }

    let mut sprites = BTreeMap::new();
    for i in 0..=8usize {
        if let Some(raw) = read_ci_file(&files, &format!("VGASPR{i}.DAT")) {
            match dos::parse_vgaspr(&raw) {
                Ok(pair) => {
                    sprites.insert(i, pair);
                }
                Err(err) => diag
                    .warnings
                    .push(format!("failed parsing VGASPR{i}.DAT: {err}")),
            }
        }
    }
    if !sprites.contains_key(&0) {
        diag.missing_items.push("DOS VGASPR0.DAT".into());
        return None;
    }

    let icons = read_ci_file(&files, "VGAICON.DAT")
        .and_then(|b| match dos::parse_vgaicon(&b) {
            Ok(v) => Some(v),
            Err(err) => {
                diag.warnings.push(format!("failed parsing VGAICON.DAT: {err}"));
                None
            }
        })
        .unwrap_or_default();
    let font = read_ci_file(&files, "VGAFONT.DAT")
        .and_then(|b| match dos::parse_vgafont(&b) {
            Ok(v) => Some(v),
            Err(err) => {
                diag.warnings.push(format!("failed parsing VGAFONT.DAT: {err}"));
                None
            }
        })
        .unwrap_or_default();
    let levels_original = read_ci_file(&files, "LEVEL0.DAT")
        .and_then(|b| match dos::parse_level_dat_le(&b) {
            Ok(v) => Some(v),
            Err(err) => {
                diag.warnings.push(format!("failed parsing LEVEL0.DAT: {err}"));
                None
            }
        })
        .unwrap_or_default();
    let levels_promised = read_ci_file(&files, "LEVEL1.DAT")
        .and_then(|b| match dos::parse_level_dat_le(&b) {
            Ok(v) => Some(v),
            Err(err) => {
                diag.warnings.push(format!("failed parsing LEVEL1.DAT: {err}"));
                None
            }
        })
        .unwrap_or_default();
    let keys = read_ci_file(&files, "KEYS.DAT").and_then(|b| match dos::parse_keys_dat(&b) {
        Ok(k) => Some(k),
        Err(err) => {
            diag.warnings.push(format!("failed parsing KEYS.DAT: {err}"));
            None
        }
    });
    let qaz = read_ci_file(&files, "VGAQAZ.DAT").and_then(|b| {
        dos::parse_pic_4plane(&b)
            .map(|(s, _)| s)
            .map_err(|err| diag.warnings.push(format!("failed parsing VGAQAZ.DAT: {err}")))
            .ok()
    });
    let (lord, lord_palette) = read_ci_file(&files, "VGALORD.DAT")
        .and_then(|b| {
            dos::parse_pic_4plane(&b)
                .map_err(|err| diag.warnings.push(format!("failed parsing VGALORD.DAT: {err}")))
                .ok()
        })
        .map_or((None, None), |(s, p)| (Some(s), p));
    let (load_pic, load_palette) = read_ci_file(&files, "EGALOAD.DAT")
        .and_then(|b| {
            dos::parse_pic_4plane(&b)
                .map_err(|err| diag.warnings.push(format!("failed parsing EGALOAD.DAT: {err}")))
                .ok()
        })
        .map_or((None, None), |(s, p)| (Some(s), p));

    Some(DosBundle {
        worlds,
        lands,
        sprites,
        icons,
        font,
        levels_original,
        levels_promised,
        keys,
        qaz,
        lord,
        lord_palette,
        load_pic,
        load_palette,
    })
}

fn overlay_amiga_cliff_skirts(
    sprites: &mut [Surface],
    amiga: &AmigaBundle,
    spr_id: i16,
) -> (Option<Surface>, Option<Surface>) {
    let pick_sprite = |idx: usize| -> Option<Surface> {
        amiga
            .sprites_for(spr_id)
            .and_then(|s| s.get(idx))
            .filter(|sf| sf.has_opaque_pixel())
            .or_else(|| {
                amiga
                    .sprites_by_id
                    .get(&0)
                    .and_then(|s| s.get(idx))
                    .filter(|sf| sf.has_opaque_pixel())
            })
            .cloned()
    };

    let sw = pick_sprite(CLIFF_SKIRT_SW_IDX);
    let se = pick_sprite(CLIFF_SKIRT_SE_IDX);
    if let Some(ref s) = sw {
        if let Some(slot) = sprites.get_mut(CLIFF_SKIRT_SW_IDX) {
            *slot = s.clone();
        }
    }
    if let Some(ref s) = se {
        if let Some(slot) = sprites.get_mut(CLIFF_SKIRT_SE_IDX) {
            *slot = s.clone();
        }
    }
    if let Some(arrow) = pick_sprite(POINTER_ARROW_IDX) {
        if let Some(slot) = sprites.get_mut(POINTER_ARROW_IDX) {
            if !slot.has_opaque_pixel() {
                *slot = arrow;
            }
        }
    }
    (sw, se)
}

fn pick_font(
    dos_font: Option<&[Surface]>,
    amiga: Option<&AmigaBundle>,
    diag: &mut AssetDiagnostics,
) -> (Vec<Surface>, bool) {
    if let Some(f) = dos_font.filter(|f| !f.is_empty()) {
        return (f.to_vec(), false);
    }
    if let Some(a) = amiga {
        if !a.prg_font.is_empty() {
            return (a.prg_font.clone(), false);
        }
        if !a.font_dat.is_empty() {
            return (a.font_dat.clone(), false);
        }
    }
    diag.warnings
        .push("using clean-room built-in fallback 8x8 UI bitmap font".into());
    (clean_room_fallback_font(), true)
}

impl AssetPack {
    pub fn load(config: &AssetLoadConfig) -> Result<Self, AssetDiagnostics> {
        let mut diag = AssetDiagnostics::default();
        let amiga = load_amiga_bundle(&config.amiga_paths, &mut diag);
        let dos = config
            .dos_path
            .as_deref()
            .and_then(|p| load_dos_bundle(p, &mut diag));

        match (amiga, dos) {
            (Some(a), Some(d)) => Ok(Self::assemble_hybrid(a, d, config.tile_pref, diag)),
            (Some(a), None) => Ok(Self::assemble_amiga_only(a, diag)),
            (None, Some(d)) => Ok(Self::assemble_dos_only(d, diag)),
            (None, None) => {
                if diag.missing_items.is_empty() && diag.errors.is_empty() {
                    diag.missing_items
                        .push("DOS DATA directory (WORLD.DAT) and/or Amiga ADF/directory (land0, sprites0.dat)".into());
                }
                Err(diag)
            }
        }
    }

    fn assemble_hybrid(
        a: AmigaBundle,
        d: DosBundle,
        tile_pref: TilePref,
        mut diag: AssetDiagnostics,
    ) -> Self {
        // Match Amiga land files against the 10 DOS worlds using their 114-byte headers.
        // Track match quality so exact (params + spr_id) beats clone matches (e.g., land1 > land4).
        let mut matched_amiga_lands: BTreeMap<usize, (bool, &AmigaLandFile)> = BTreeMap::new();
        for (label, land) in &a.lands {
            let Some(world_idx) = match_world_index(&land.params, &d.worlds) else {
                diag.warnings.push(format!(
                    "{label} header did not match any DOS WORLD.DAT entry"
                ));
                continue;
            };
            let is_exact = land.params.spr_id == d.worlds[world_idx].spr_id;
            match matched_amiga_lands.get(&world_idx) {
                Some(&(true, _)) => {
                    diag.warnings.push(format!(
                        "{label} matches world {world_idx} ({}), keeping earlier exact match",
                        d.worlds[world_idx].name
                    ));
                }
                Some(&(false, _)) if !is_exact => {
                    diag.warnings.push(format!(
                        "{label} duplicates param-only match for world {world_idx} ({}), keeping earlier",
                        d.worlds[world_idx].name
                    ));
                }
                _ => {
                    matched_amiga_lands.insert(world_idx, (is_exact, land));
                }
            }
        }

        let mut worlds = Vec::with_capacity(d.worlds.len());
        for (idx, params) in d.worlds.iter().enumerate() {
            let dos_tiles = d
                .lands
                .get(&idx)
                .or_else(|| (params.spr_id >= 0).then(|| d.lands.get(&(params.spr_id as usize))).flatten())
                .or_else(|| d.lands.get(&0))
                .expect("VGALAND0 verified present")
                .clone();

            let (tiles, tiles_source) = match (tile_pref, matched_amiga_lands.get(&idx)) {
                (TilePref::Amiga, Some(&(_, land))) => (land.tiles.clone(), WorldVisualSource::Amiga),
                _ => (dos_tiles, WorldVisualSource::Dos),
            };

            let (mut sprites, dos_monsters) = d
                .sprites
                .get(&(params.spr_id.max(0) as usize))
                .or_else(|| d.sprites.get(&0))
                .expect("VGASPR0 verified present")
                .clone();

            let (cliff_skirt_sw, cliff_skirt_se) =
                overlay_amiga_cliff_skirts(&mut sprites, &a, params.spr_id);
            let monsters = if a.monsters.len() == 13 {
                a.monsters.clone()
            } else {
                dos_monsters
            };

            worlds.push(WorldAssets {
                params: params.clone(),
                tiles,
                tiles_source,
                sprites,
                cliff_skirt_sw,
                cliff_skirt_se,
                monsters,
            });
        }

        let icons = if !d.icons.is_empty() {
            d.icons
        } else {
            a.icons.clone()
        };
        let (font, font_is_fallback) = pick_font(Some(&d.font), Some(&a), &mut diag);
        let levels_original = if !d.levels_original.is_empty() {
            d.levels_original
        } else {
            a.levels.clone()
        };
        let (keys, keys_from_file) = match d.keys {
            Some(k) => (k, true),
            None => (KeyBindings::default(), false),
        };
        let presentation = PresentationAssets {
            qaz: a.presentation.qaz.or(d.qaz),
            demo: a.presentation.demo,
            lord: a.presentation.lord.or(d.lord),
            lord_palette: a.presentation.lord_palette.or(d.lord_palette),
            load_pic: a.presentation.load_pic.or(d.load_pic),
            load_palette: a.presentation.load_palette.or(d.load_palette),
            mouths: a.presentation.mouths,
            intro: a.presentation.intro,
        };

        Self {
            mode: AssetMode::Hybrid,
            worlds,
            gameplay_palette: Palette::amiga_gameplay(),
            icons,
            font,
            font_is_fallback,
            levels_original,
            levels_promised: d.levels_promised,
            keys,
            keys_from_file,
            audio: a.audio,
            presentation,
            diagnostics: diag,
        }
    }

    fn assemble_amiga_only(a: AmigaBundle, mut diag: AssetDiagnostics) -> Self {
        let mut worlds = Vec::with_capacity(a.lands.len());
        for (label, land) in &a.lands {
            let sprites = a
                .sprites_for(land.params.spr_id)
                .expect("sprites0.dat verified present")
                .clone();
            let cliff_skirt_sw = sprites
                .get(CLIFF_SKIRT_SW_IDX)
                .filter(|s| s.has_opaque_pixel())
                .cloned();
            let cliff_skirt_se = sprites
                .get(CLIFF_SKIRT_SE_IDX)
                .filter(|s| s.has_opaque_pixel())
                .cloned();
            let mut params = land.params.clone();
            params.name = format!(
                "LAND {} ({})",
                worlds.len(),
                label.rsplit(':').next().unwrap_or(label)
            )
            .to_ascii_uppercase();
            worlds.push(WorldAssets {
                params,
                tiles: land.tiles.clone(),
                tiles_source: WorldVisualSource::Amiga,
                sprites,
                cliff_skirt_sw,
                cliff_skirt_se,
                monsters: a.monsters.clone(),
            });
        }

        let (font, font_is_fallback) = pick_font(None, Some(&a), &mut diag);
        Self {
            mode: AssetMode::AmigaOnly,
            worlds,
            gameplay_palette: Palette::amiga_gameplay(),
            icons: a.icons,
            font,
            font_is_fallback,
            levels_original: a.levels,
            levels_promised: Vec::new(),
            keys: KeyBindings::default(),
            keys_from_file: false,
            audio: a.audio,
            presentation: a.presentation,
            diagnostics: diag,
        }
    }

    fn assemble_dos_only(d: DosBundle, mut diag: AssetDiagnostics) -> Self {
        let mut worlds = Vec::with_capacity(d.worlds.len());
        for (idx, params) in d.worlds.iter().enumerate() {
            let tiles = d
                .lands
                .get(&idx)
                .or_else(|| (params.spr_id >= 0).then(|| d.lands.get(&(params.spr_id as usize))).flatten())
                .or_else(|| d.lands.get(&0))
                .expect("VGALAND0 verified present")
                .clone();
            let (sprites, monsters) = d
                .sprites
                .get(&(params.spr_id.max(0) as usize))
                .or_else(|| d.sprites.get(&0))
                .expect("VGASPR0 verified present")
                .clone();
            worlds.push(WorldAssets {
                params: params.clone(),
                tiles,
                tiles_source: WorldVisualSource::Dos,
                sprites,
                cliff_skirt_sw: None,
                cliff_skirt_se: None,
                monsters,
            });
        }

        let (font, font_is_fallback) = pick_font(Some(&d.font), None, &mut diag);
        let (keys, keys_from_file) = match d.keys {
            Some(k) => (k, true),
            None => (KeyBindings::default(), false),
        };
        let presentation = PresentationAssets {
            qaz: d.qaz,
            demo: None,
            lord: d.lord,
            lord_palette: d.lord_palette,
            load_pic: d.load_pic,
            load_palette: d.load_palette,
            mouths: Vec::new(),
            intro: None,
        };

        Self {
            mode: AssetMode::DosOnly,
            worlds,
            gameplay_palette: Palette::dos_gameplay(),
            icons: d.icons,
            font,
            font_is_fallback,
            levels_original: d.levels_original,
            levels_promised: d.levels_promised,
            keys,
            keys_from_file,
            audio: AudioAssets::default(),
            presentation,
            diagnostics: diag,
        }
    }

    pub fn auto_discover(cwd: &Path) -> AssetLoadConfig {
        let canon = fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
        let mut roots = vec![canon.clone()];
        if let Some(parent) = canon.parent() {
            roots.push(parent.to_path_buf());
        }

        let mut dos_path = None;
        for root in &roots {
            if let Ok(entries) = fs::read_dir(root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        let name = p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if name == "data" {
                            if let Some(files) = index_dir_ci(&p) {
                                if files.contains_key("world.dat") {
                                    dos_path = Some(p);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if dos_path.is_some() {
                break;
            }
        }

        let mut amiga_paths = Vec::new();
        for root in &roots {
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            let mut candidates: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            candidates.sort();
            for p in candidates {
                let lower = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if p.is_file() && lower.ends_with(".adf") && !amiga_paths.contains(&p) {
                    amiga_paths.push(p);
                } else if p.is_dir() && lower.contains("populous") {
                    if let Ok(sub_entries) = fs::read_dir(&p) {
                        let mut subs: Vec<PathBuf> = sub_entries.flatten().map(|e| e.path()).collect();
                        subs.sort();
                        for sp in subs {
                            let sl = sp
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            if sp.is_file() && sl.ends_with(".adf") && !amiga_paths.contains(&sp) {
                                amiga_paths.push(sp);
                            }
                        }
                    }
                }
            }
            if !amiga_paths.is_empty() {
                break;
            }
        }

        AssetLoadConfig {
            amiga_paths,
            dos_path,
            tile_pref: TilePref::Amiga,
        }
    }

    pub fn summary(&self) -> String {
        let amiga_worlds = self
            .worlds
            .iter()
            .filter(|w| w.tiles_source == WorldVisualSource::Amiga)
            .count();
        format!(
            "mode={:?}, worlds={} (amiga_tiles={}), icons={}, font={} (fallback={}), levels={}/{}, keys={} (file={}), popsam={}, gmusic1={}, gwords={} (stubbed={}), warnings={}",
            self.mode,
            self.worlds.len(),
            amiga_worlds,
            self.icons.len(),
            self.font.len(),
            self.font_is_fallback,
            self.levels_original.len(),
            self.levels_promised.len(),
            self.keys.total_entries(),
            self.keys_from_file,
            self.audio.popsam.is_some(),
            self.audio.gmusic1.is_some(),
            self.audio.gwords.is_some(),
            self.audio.gwords_stubbed,
            self.diagnostics.warnings.len(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_nonexistent_paths_return_diagnostics_without_panic() {
        let err = AssetPack::load(&AssetLoadConfig::default())
            .expect_err("empty config must return Err(AssetDiagnostics)");
        let msg = err.to_string();
        assert!(msg.contains("missing") || msg.contains("error"), "msg={msg}");

        let err2 = AssetPack::load(&AssetLoadConfig {
            amiga_paths: vec![PathBuf::from("/nonexistent/populous.adf")],
            dos_path: Some(PathBuf::from("/nonexistent/DATA")),
            tile_pref: TilePref::Amiga,
        })
        .expect_err("missing paths must return Err");
        let msg2 = err2.summary();
        assert!(msg2.contains("/nonexistent/populous.adf"), "msg={msg2}");
        assert!(msg2.contains("/nonexistent/DATA"), "msg={msg2}");
    }

    #[test]
    fn unrecognized_populous_prg_falls_back_to_clean_room_font() {
        let tmp = std::env::temp_dir().join(format!(
            "pop_assets_fallback_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("land0"), vec![0u8; amiga::AMIGA_LAND_BASE_LEN]).unwrap();
        fs::write(tmp.join("sprites0.dat"), vec![0u8; 160]).unwrap();
        // Simulated unrecognized/protected populous.prg header (not valid hunk/layout).
        fs::write(tmp.join("populous.prg"), b"NOT_AN_UNPACKED_HUNK").unwrap();

        let pack = AssetPack::load(&AssetLoadConfig {
            amiga_paths: vec![tmp.clone()],
            dos_path: None,
            tile_pref: TilePref::Amiga,
        })
        .expect("should fall back cleanly without populous.prg icons/font");
        let _ = fs::remove_dir_all(&tmp);

        assert_eq!(pack.mode, AssetMode::AmigaOnly);
        assert!(pack.icons.is_empty());
        assert!(pack.font_is_fallback);
        assert!(pack.font.len() >= 96);
        assert!(pack
            .diagnostics
            .warnings
            .iter()
            .any(|w| w.contains("populous.prg")));
    }

    #[test]
    fn auto_discover_finds_local_dos_and_amiga_assets() {
        let dos_dir = crate::test_util::local_dos_dir();
        let adf_path = crate::test_util::local_adf_path();
        if !dos_dir.exists() || !adf_path.exists() {
            return;
        }
        let ws_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cfg = AssetPack::auto_discover(&ws_root);
        assert!(cfg.dos_path.is_some(), "expected DATA auto-discovery");
        assert!(!cfg.amiga_paths.is_empty(), "expected ADF auto-discovery");
        let pack = AssetPack::load(&cfg).expect("load auto-discovered Hybrid pack");
        assert_eq!(pack.mode, AssetMode::Hybrid);
        assert!(!pack.summary().is_empty());
    }

    #[test]
    fn local_assets_load_hybrid_amiga_only_and_dos_only() {
        let dos_dir = crate::test_util::local_dos_dir();
        let adf_path = crate::test_util::local_adf_path();
        if !dos_dir.exists() || !adf_path.exists() {
            return;
        }

        let hybrid = AssetPack::load(&AssetLoadConfig {
            amiga_paths: vec![adf_path.clone()],
            dos_path: Some(dos_dir.clone()),
            tile_pref: TilePref::Amiga,
        })
        .expect("load Hybrid");
        assert_eq!(hybrid.mode, AssetMode::Hybrid);
        assert_eq!(hybrid.worlds.len(), 10);
        assert_eq!(hybrid.levels_original.len(), 99);
        assert_eq!(hybrid.levels_promised.len(), 99);
        assert_eq!(hybrid.keys.total_entries(), 90);
        assert!(hybrid.keys_from_file);
        assert_eq!(hybrid.icons.len(), 90);
        assert_eq!(hybrid.font.len(), 110);
        assert!(!hybrid.font_is_fallback);
        assert!(hybrid.presentation.load_pic.is_some());
        assert_eq!(hybrid.presentation.mouths.len(), 6);
        assert!(hybrid.presentation.intro.is_some());
        assert_eq!(hybrid.audio.popsam.as_ref().unwrap().samples.len(), 8);
        assert_eq!(hybrid.audio.gmusic1.as_ref().unwrap().samples.len(), 12);
        assert!(hybrid.audio.gwords.is_some());
        assert!(hybrid.audio.gwords_stubbed);

        for idx in [0, 5, 6, 7] {
            assert_eq!(
                hybrid.worlds[idx].tiles_source,
                WorldVisualSource::Amiga,
                "world {idx} should prefer Amiga tiles"
            );
        }
        for (i, w) in hybrid.worlds.iter().enumerate() {
            assert_eq!(w.monsters.len(), 13, "world {i} monsters");
            assert!(
                w.cliff_skirt_sw.as_ref().is_some_and(Surface::has_opaque_pixel),
                "world {i} missing 0x4c cliff skirt"
            );
            assert!(
                w.cliff_skirt_se.as_ref().is_some_and(Surface::has_opaque_pixel),
                "world {i} missing 0x4d cliff skirt"
            );
            assert!(w.sprites[0x4c].has_opaque_pixel(), "world {i} spr 0x4c empty");
            assert!(w.sprites[0x4d].has_opaque_pixel(), "world {i} spr 0x4d empty");
        }

        let hybrid_dos_tiles = AssetPack::load(&AssetLoadConfig {
            amiga_paths: vec![adf_path.clone()],
            dos_path: Some(dos_dir.clone()),
            tile_pref: TilePref::Dos,
        })
        .expect("load Hybrid TilePref::Dos");
        assert!(hybrid_dos_tiles
            .worlds
            .iter()
            .all(|w| w.tiles_source == WorldVisualSource::Dos));
        assert!(hybrid_dos_tiles
            .worlds
            .iter()
            .all(|w| w.cliff_skirt_sw.is_some() && w.cliff_skirt_se.is_some()));

        let amiga_only = AssetPack::load(&AssetLoadConfig {
            amiga_paths: vec![adf_path],
            dos_path: None,
            tile_pref: TilePref::Amiga,
        })
        .expect("load AmigaOnly");
        assert_eq!(amiga_only.mode, AssetMode::AmigaOnly);
        assert_eq!(amiga_only.worlds.len(), 5);
        assert_eq!(amiga_only.icons.len(), 30);
        assert_eq!(amiga_only.audio.popsam.as_ref().unwrap().samples.len(), 8);
        assert_eq!(amiga_only.audio.gmusic1.as_ref().unwrap().samples.len(), 12);
        assert!(amiga_only.audio.gwords.is_some());
        assert_eq!(amiga_only.levels_original.len(), 99);
        assert_eq!(amiga_only.presentation.mouths.len(), 6);

        let dos_only = AssetPack::load(&AssetLoadConfig {
            amiga_paths: Vec::new(),
            dos_path: Some(dos_dir),
            tile_pref: TilePref::Dos,
        })
        .expect("load DosOnly");
        assert_eq!(dos_only.mode, AssetMode::DosOnly);
        assert_eq!(dos_only.worlds.len(), 10);
        assert_eq!(dos_only.levels_original.len(), 99);
        assert_eq!(dos_only.levels_promised.len(), 99);
        assert_eq!(dos_only.keys.total_entries(), 90);
        assert!(dos_only.audio.gmusic1.is_none());
        assert!(dos_only.presentation.load_pic.is_some());
    }
}
