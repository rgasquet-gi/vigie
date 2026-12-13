// SPDX-License-Identifier: Apache-2.0
//! Mise en page PDF minimale : texte avec retour à la ligne, intertitres,
//! tableaux, barres de progression, pagination, pied de page.
//!
//! La mise en page produit une liste d'opérations par page, rendue ensuite par
//! `krilla` avec la police Atkinson Hyperlegible embarquée (sous-ensemble).

use std::sync::{Arc, OnceLock};

use krilla::{
    color::rgb,
    geom::{PathBuilder, Point, Rect},
    metadata::Metadata,
    num::NormalizedF32,
    page::PageSettings,
    paint::Fill,
    text::{Font, GlyphId, KrillaGlyph},
    Document,
};

static REGULAR: &[u8] = include_bytes!("../../assets/fonts/AtkinsonHyperlegible-Regular.ttf");
static BOLD: &[u8] = include_bytes!("../../assets/fonts/AtkinsonHyperlegible-Bold.ttf");

/// Format A4, en points.
pub const PAGE_W: f32 = 595.28;
pub const PAGE_H: f32 = 841.89;
pub const MARGIN: f32 = 56.0;
pub const CONTENT_W: f32 = PAGE_W - 2.0 * MARGIN;
const FOOTER_Y: f32 = PAGE_H - 32.0;
const BOTTOM: f32 = PAGE_H - 64.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(pub u8, pub u8, pub u8);

impl Color {
    pub fn from_hex(hex: &str) -> Option<Self> {
        let h = hex.strip_prefix('#')?;
        if h.len() != 6 {
            return None;
        }
        let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Color(p(0)?, p(2)?, p(4)?))
    }
}

pub const INK: Color = Color(0x23, 0x21, 0x5C);
pub const MUTED: Color = Color(0x4D, 0x4B, 0x73);
pub const LINE: Color = Color(0xDA, 0xD8, 0xEC);
pub const SOFT: Color = Color(0xF4, 0xF3, 0xFA);
pub const OK: Color = Color(0x0B, 0x7A, 0x53);
pub const WARN: Color = Color(0xB2, 0x6B, 0x00);
pub const KO: Color = Color(0xC8, 0x10, 0x2E);
pub const WHITE: Color = Color(0xFF, 0xFF, 0xFF);
/// Noir franc pour les codes QR (meilleure lecture par les téléphones).
pub const INK_BLACK: Color = Color(0, 0, 0);

#[derive(Clone, Debug)]
enum Op {
    Text {
        x: f32,
        y: f32,
        size: f32,
        bold: bool,
        color: Color,
        text: String,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
    },
}

/// Glyphes et chasses d'une police, lus une fois (texte latin : un caractère,
/// un glyphe ; ni ligatures ni crénage, suffisant pour un rapport).
struct FaceInfo {
    charmap: std::collections::HashMap<char, (u32, f32)>,
    fallback: (u32, f32),
}

impl FaceInfo {
    fn load(data: &'static [u8]) -> Self {
        use skrifa::{instance::LocationRef, instance::Size, raw::TableProvider, MetadataProvider};
        let font = skrifa::FontRef::new(data).expect("police intégrée");
        let upem = font
            .head()
            .map(|h| h.units_per_em() as f32)
            .unwrap_or(1000.0);
        let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
        let mut charmap = std::collections::HashMap::new();
        for (cp, gid) in font.charmap().mappings() {
            if let Some(c) = char::from_u32(cp) {
                let adv = metrics.advance_width(gid).unwrap_or(upem / 2.0) / upem;
                charmap.insert(c, (gid.to_u32(), adv));
            }
        }
        let fallback = charmap.get(&'?').copied().unwrap_or((0, 0.5));
        Self { charmap, fallback }
    }

    fn glyph(&self, c: char) -> (u32, f32) {
        let c = match c {
            '\u{202f}' | '\u{a0}' => ' ',
            c => c,
        };
        self.charmap.get(&c).copied().unwrap_or(self.fallback)
    }
}

fn face(bold: bool) -> &'static FaceInfo {
    static R: OnceLock<FaceInfo> = OnceLock::new();
    static B: OnceLock<FaceInfo> = OnceLock::new();
    if bold {
        B.get_or_init(|| FaceInfo::load(BOLD))
    } else {
        R.get_or_init(|| FaceInfo::load(REGULAR))
    }
}

/// Largeur d'un texte, en points.
pub fn text_width(text: &str, size: f32, bold: bool) -> f32 {
    let f = face(bold);
    text.chars().map(|c| f.glyph(c).1).sum::<f32>() * size
}

/// Glyphes positionnés d'un texte, pour `draw_glyphs`.
fn shape(text: &str, bold: bool) -> Vec<KrillaGlyph> {
    let f = face(bold);
    text.char_indices()
        .map(|(i, c)| {
            let (gid, adv) = f.glyph(c);
            KrillaGlyph {
                glyph_id: GlyphId::new(gid),
                text_range: i..i + c.len_utf8(),
                x_advance: adv,
                x_offset: 0.0,
                y_offset: 0.0,
                y_advance: 0.0,
                location: None,
            }
        })
        .collect()
}

/// Découpe un texte en lignes d'une largeur maximale.
pub fn wrap(text: &str, size: f32, bold: bool, max: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ').filter(|w| !w.is_empty()) {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if text_width(&candidate, size, bold) <= max || line.is_empty() {
                line = candidate;
            } else {
                lines.push(std::mem::take(&mut line));
                line = word.to_string();
            }
        }
        lines.push(line);
    }
    lines
}

/// Document en cours de mise en page.
pub struct Layout {
    pages: Vec<Vec<Op>>,
    y: f32,
    accent: Color,
    footer: String,
    show_footer: bool,
}

/// Colonne de tableau : intitulé, largeur relative, alignement à droite.
pub struct Column<'a> {
    pub title: &'a str,
    pub weight: f32,
    pub right: bool,
}

impl Layout {
    pub fn new(accent: Color, footer: String) -> Self {
        Self {
            pages: vec![Vec::new()],
            y: MARGIN,
            accent,
            footer,
            show_footer: true,
        }
    }

    /// Sans pied de page ni pagination (affiches).
    pub fn without_footer(mut self) -> Self {
        self.show_footer = false;
        self
    }

    /// Code QR : matrice carrée `width` × `width`, `true` pour un module foncé.
    pub fn qr(&mut self, x: f32, y: f32, size: f32, width: usize, dark: &[bool]) {
        let quiet = 4.0;
        let cell = size / (width as f32 + 2.0 * quiet);
        self.rect(x, y, size, size, WHITE);
        for (i, d) in dark.iter().enumerate() {
            if *d {
                let (row, col) = (i / width, i % width);
                // Léger chevauchement : pas de liseré blanc entre modules à l'impression.
                self.rect(
                    x + (col as f32 + quiet) * cell,
                    y + (row as f32 + quiet) * cell,
                    cell + 0.05,
                    cell + 0.05,
                    INK_BLACK,
                );
            }
        }
    }

    fn ops(&mut self) -> &mut Vec<Op> {
        self.pages.last_mut().expect("au moins une page")
    }

    pub fn y(&self) -> f32 {
        self.y
    }

    /// Passe à la page suivante si `needed` points ne tiennent plus.
    pub fn ensure(&mut self, needed: f32) {
        if self.y + needed > BOTTOM {
            self.new_page();
        }
    }

    pub fn new_page(&mut self) {
        self.pages.push(Vec::new());
        self.y = MARGIN;
    }

    pub fn space(&mut self, h: f32) {
        self.y += h;
    }

    pub fn text_at(&mut self, x: f32, y: f32, size: f32, bold: bool, color: Color, text: &str) {
        self.ops().push(Op::Text {
            x,
            y,
            size,
            bold,
            color,
            text: text.to_string(),
        });
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        if w > 0.0 && h > 0.0 {
            self.ops().push(Op::Rect { x, y, w, h, color });
        }
    }

    /// Paragraphe avec retour à la ligne.
    pub fn paragraph(&mut self, text: &str, size: f32, bold: bool, color: Color) {
        let leading = size * 1.45;
        for line in wrap(text, size, bold, CONTENT_W) {
            self.ensure(leading);
            self.y += size;
            let y = self.y;
            self.text_at(MARGIN, y, size, bold, color, &line);
            self.y += leading - size;
        }
    }

    /// Intertitre précédé d'un filet de la couleur de l'espace.
    pub fn heading(&mut self, text: &str) {
        self.ensure(70.0);
        self.space(14.0);
        let y = self.y;
        let accent = self.accent;
        self.rect(MARGIN, y, 28.0, 3.0, accent);
        self.y += 22.0;
        let y = self.y;
        self.text_at(MARGIN, y, 15.0, true, INK, text);
        self.y += 12.0;
    }

    /// Chiffres clés : une grille de cases (valeur, libellé).
    pub fn key_figures(&mut self, items: &[(String, String)]) {
        let per_row = 3;
        let gap = 10.0;
        let w = (CONTENT_W - gap * (per_row as f32 - 1.0)) / per_row as f32;
        let h = 64.0;
        for chunk in items.chunks(per_row) {
            self.ensure(h + gap);
            let y = self.y;
            for (i, (value, label)) in chunk.iter().enumerate() {
                let x = MARGIN + i as f32 * (w + gap);
                self.rect(x, y, w, h, SOFT);
                self.text_at(x + 12.0, y + 30.0, 20.0, true, INK, value);
                let label = wrap(label, 8.5, false, w - 24.0);
                for (j, l) in label.iter().take(2).enumerate() {
                    self.text_at(x + 12.0, y + 45.0 + j as f32 * 10.5, 8.5, false, MUTED, l);
                }
            }
            self.y += h + gap;
        }
    }

    /// Tableau simple, en-tête répété sur chaque page.
    pub fn table(&mut self, columns: &[Column], rows: &[Vec<String>]) {
        let total: f32 = columns.iter().map(|c| c.weight).sum();
        let widths: Vec<f32> = columns
            .iter()
            .map(|c| c.weight / total * CONTENT_W)
            .collect();
        let size = 9.0;
        let pad = 6.0;
        let header = |l: &mut Layout| {
            l.ensure(22.0 + 18.0);
            let y = l.y;
            l.rect(MARGIN, y, CONTENT_W, 20.0, INK);
            let mut x = MARGIN;
            for (c, w) in columns.iter().zip(&widths) {
                let tx = if c.right {
                    x + w - pad - text_width(c.title, size, true)
                } else {
                    x + pad
                };
                l.text_at(tx, y + 13.5, size, true, WHITE, c.title);
                x += w;
            }
            l.y += 20.0;
        };
        header(self);
        for (n, row) in rows.iter().enumerate() {
            let cells: Vec<Vec<String>> = row
                .iter()
                .zip(&widths)
                .map(|(t, w)| wrap(t, size, false, w - 2.0 * pad))
                .collect();
            let lines = cells.iter().map(Vec::len).max().unwrap_or(1).max(1);
            let h = 8.0 + lines as f32 * 11.5;
            if self.y + h > BOTTOM {
                self.new_page();
                header(self);
            }
            let y = self.y;
            if n % 2 == 1 {
                self.rect(MARGIN, y, CONTENT_W, h, SOFT);
            }
            let mut x = MARGIN;
            for ((cell, w), c) in cells.iter().zip(&widths).zip(columns) {
                for (i, l) in cell.iter().enumerate() {
                    let tx = if c.right {
                        x + w - pad - text_width(l, size, false)
                    } else {
                        x + pad
                    };
                    self.text_at(tx, y + 14.0 + i as f32 * 11.5, size, false, INK, l);
                }
                x += w;
            }
            self.rect(MARGIN, y + h - 0.5, CONTENT_W, 0.5, LINE);
            self.y += h;
        }
        self.y += 6.0;
    }

    /// Barre horizontale : libellé, valeur entre 0 et 1, couleur.
    pub fn bar(&mut self, label: &str, value: f64, display: &str, color: Color) {
        self.ensure(22.0);
        let y = self.y;
        let label_w = 150.0;
        let bar_w = CONTENT_W - label_w - 50.0;
        let label = wrap(label, 9.0, false, label_w - 8.0)
            .into_iter()
            .next()
            .unwrap_or_default();
        self.text_at(MARGIN, y + 11.0, 9.0, false, INK, &label);
        self.rect(MARGIN + label_w, y + 3.0, bar_w, 10.0, SOFT);
        self.rect(
            MARGIN + label_w,
            y + 3.0,
            bar_w * value.clamp(0.0, 1.0) as f32,
            10.0,
            color,
        );
        let tw = text_width(display, 9.0, true);
        self.text_at(PAGE_W - MARGIN - tw, y + 11.0, 9.0, true, INK, display);
        self.y += 20.0;
    }

    /// Produit le PDF.
    pub fn render(mut self, title: &str, author: &str) -> anyhow::Result<Vec<u8>> {
        let regular = Font::new(Arc::new(REGULAR.to_vec()).into(), 0)
            .ok_or_else(|| anyhow::anyhow!("police illisible"))?;
        let bold = Font::new(Arc::new(BOLD.to_vec()).into(), 0)
            .ok_or_else(|| anyhow::anyhow!("police illisible"))?;
        let count = self.pages.len();
        let footer = self.footer.clone();
        let show_footer = self.show_footer;
        for (i, page) in self.pages.iter_mut().enumerate().filter(|_| show_footer) {
            let pagination = format!("{} / {count}", i + 1);
            page.push(Op::Text {
                x: PAGE_W - MARGIN - text_width(&pagination, 8.0, false),
                y: FOOTER_Y,
                size: 8.0,
                bold: false,
                color: MUTED,
                text: pagination,
            });
            let text = footer.clone();
            page.push(Op::Rect {
                x: MARGIN,
                y: FOOTER_Y - 12.0,
                w: CONTENT_W,
                h: 0.5,
                color: LINE,
            });
            page.push(Op::Text {
                x: MARGIN,
                y: FOOTER_Y,
                size: 8.0,
                bold: false,
                color: MUTED,
                text,
            });
        }
        let mut document = Document::new();
        document.set_metadata(
            Metadata::new()
                .title(title.to_string())
                .language("fr-FR".into())
                .creator("Vigie".into())
                .authors(vec![author.to_string()]),
        );
        for ops in &self.pages {
            let settings = PageSettings::from_wh(PAGE_W, PAGE_H)
                .ok_or_else(|| anyhow::anyhow!("format de page"))?;
            let mut page = document.start_page_with(settings);
            let mut surface = page.surface();
            for op in ops {
                match op {
                    Op::Rect { x, y, w, h, color } => {
                        let mut pb = PathBuilder::new();
                        if let Some(r) = Rect::from_xywh(*x, *y, *w, *h) {
                            pb.push_rect(r);
                        }
                        if let Some(path) = pb.finish() {
                            surface.set_fill(Some(fill(*color)));
                            surface.draw_path(&path);
                        }
                    }
                    Op::Text {
                        x,
                        y,
                        size,
                        bold: b,
                        color,
                        text,
                    } => {
                        surface.set_fill(Some(fill(*color)));
                        surface.draw_glyphs(
                            Point::from_xy(*x, *y),
                            &shape(text, *b),
                            if *b { bold.clone() } else { regular.clone() },
                            text,
                            *size,
                            false,
                        );
                    }
                }
            }
            surface.finish();
            page.finish();
        }
        document
            .finish()
            .map_err(|e| anyhow::anyhow!("génération du PDF : {e:?}"))
    }
}

fn fill(c: Color) -> Fill {
    Fill {
        paint: rgb::Color::new(c.0, c.1, c.2).into(),
        opacity: NormalizedF32::ONE,
        rule: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_and_wraps() {
        assert!(text_width("Vigie", 10.0, false) > 15.0);
        assert!(text_width("Vigie", 10.0, true) >= text_width("Vigie", 10.0, false));
        let lines = wrap(
            "Une phrase assez longue pour tenir sur plusieurs lignes du rapport",
            10.0,
            false,
            120.0,
        );
        assert!(lines.len() > 1);
        assert!(lines
            .iter()
            .all(|l| text_width(l, 10.0, false) <= 120.0 || !l.contains(' ')));
    }

    #[test]
    fn renders_a_pdf() {
        let mut l = Layout::new(Color(0x4B, 0x3F, 0xD1), "Acme".into());
        l.heading("Synthèse « été »");
        l.paragraph(
            "Évaluation de la sensibilisation : à jour.",
            10.0,
            false,
            INK,
        );
        l.key_figures(&[("87 %".into(), "Complétion".into())]);
        l.table(
            &[
                Column {
                    title: "Service",
                    weight: 2.0,
                    right: false,
                },
                Column {
                    title: "Taux",
                    weight: 1.0,
                    right: true,
                },
            ],
            &(0..80)
                .map(|i| vec![format!("Service {i}"), "50 %".into()])
                .collect::<Vec<_>>(),
        );
        l.bar("Finance", 0.5, "50 %", OK);
        let pdf = l.render("Rapport", "Vigie").unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf.len() > 2000);
    }

    #[test]
    fn hex_colors() {
        assert_eq!(Color::from_hex("#4B3FD1"), Some(Color(0x4B, 0x3F, 0xD1)));
        assert_eq!(Color::from_hex("rouge"), None);
    }
}
