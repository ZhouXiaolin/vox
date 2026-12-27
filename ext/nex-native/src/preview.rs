//! The math & diagram engine: block recognition over text, TeX rendered by
//! RaTeX and Mermaid sources rendered by mermaid-rs-renderer, both to PNG
//! bytes. Plain Rust the terminal can call; the nsh module at the bottom
//! only wraps it for the app side.

use std::ops::Range;

use base64::Engine;
use nsh_core::prelude::*;
use ratex_types::color::Color;
use ratex_types::math_style::MathStyle;

/// The longest TeX or Mermaid source a block may carry.
pub const MAX_SOURCE: usize = 4000;
/// How many blocks one `extract_blocks` pass takes.
pub const MAX_BLOCKS: usize = 12;

/// `png` as a `data:` URI.
pub fn data_uri(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
}

/// What a block is.
#[derive(Debug, Clone)]
pub enum BlockKind {
    /// TeX. `display` when it came from a `$$` pair, a `\[ \]` pair or a math fence,
    /// inline (`$` pair, `\( \)`) otherwise.
    Math { display: bool },
    /// A Mermaid `flowchart` or `graph` fence.
    Mermaid,
}

/// One math or diagram block found in text.
#[derive(Debug, Clone)]
pub struct Block {
    pub kind: BlockKind,
    /// The source, delimiters and the fence's info string removed.
    pub source: String,
    /// The match's byte range in the text, delimiters included.
    pub range: Range<usize>,
}

fn push(out: &mut Vec<Block>, kind: BlockKind, source: &str, range: Range<usize>) {
    let source = source.trim();
    if source.is_empty() || source.len() > MAX_SOURCE {
        return;
    }
    out.push(Block { kind, source: source.to_string(), range });
}

/// Whether a Mermaid fence's source opens a flowchart or graph.
fn is_mermaid_graph(source: &str) -> bool {
    let first = source.trim_start().split([' ', '\t', ';', '{', '\n']).next().unwrap_or("");
    first.eq_ignore_ascii_case("flowchart") || first.eq_ignore_ascii_case("graph")
}

/// Whether an inline `$` pair's content hugs math rather than a shell's
/// `$VAR` or `$(cmd)`: something renderable, no space or brace at its
/// edges.
fn hugs_math(inner: &str) -> bool {
    let Some(first) = inner.chars().next() else { return false };
    let Some(last) = inner.chars().next_back() else { return false };
    !inner.trim().is_empty() && !matches!(first, ' ' | '\t' | '(' | '{') && !last.is_whitespace()
}

/// The math and diagram blocks in `text`, in order: fenced `math`,
/// `latex` or `tex` and `mermaid` (its first word `flowchart` or `graph`) blocks,
/// `$$\u2026$$` and `\[ \]` display math, `$` and `\( \)` inline math. Fences of other
/// languages are skipped whole; an unterminated fence's line is passed
/// over. Capped at `MAX_BLOCKS` blocks; one over `MAX_SOURCE` characters is
/// skipped.
pub fn extract_blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut i = 0usize;
    while i < text.len() && out.len() < MAX_BLOCKS {
        let rest = &text[i..];
        if rest.starts_with("```") {
            let open_end = i + 3;
            let line_end = text[open_end..].find('\n').map(|p| open_end + p).unwrap_or(text.len());
            let info = text[open_end..line_end].trim().to_ascii_lowercase();
            let body_start = if line_end < text.len() { line_end + 1 } else { text.len() };
            match text[body_start..].find("```") {
                Some(close) => {
                    let end = body_start + close + 3;
                    let source = &text[body_start..body_start + close];
                    let lang = info.split([' ', '\t']).next().unwrap_or("");
                    match lang {
                        "math" | "latex" | "tex" => push(&mut out, BlockKind::Math { display: true }, source, i..end),
                        "mermaid" if is_mermaid_graph(source) => push(&mut out, BlockKind::Mermaid, source, i..end),
                        _ => {}
                    }
                    i = end;
                    continue;
                }
                None => {
                    i = if line_end < text.len() { line_end + 1 } else { text.len() };
                    continue;
                }
            }
        }
        if rest.starts_with("$$") {
            if let Some(at) = text[i + 2..].find("$$") {
                let end = i + 2 + at + 2;
                push(&mut out, BlockKind::Math { display: true }, &text[i + 2..i + 2 + at], i..end);
                i = end;
                continue;
            }
        }
        if rest.starts_with("\\[") {
            if let Some(at) = text[i + 2..].find("\\]") {
                let end = i + 2 + at + 2;
                push(&mut out, BlockKind::Math { display: true }, &text[i + 2..i + 2 + at], i..end);
                i = end;
                continue;
            }
        }
        if rest.starts_with("\\(") {
            if let Some(at) = text[i + 2..].find("\\)") {
                let end = i + 2 + at + 2;
                push(&mut out, BlockKind::Math { display: false }, &text[i + 2..i + 2 + at], i..end);
                i = end;
                continue;
            }
        }
        if rest.starts_with('$') {
            if let Some(at) = text[i + 1..].find('$') {
                let inner = &text[i + 1..i + 1 + at];
                if !inner.contains('\n') && hugs_math(inner) {
                    let end = i + 1 + at + 1;
                    push(&mut out, BlockKind::Math { display: false }, inner, i..end);
                    i = end;
                    continue;
                }
            }
        }
        i += text[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
    }
    out
}

/// The TeX `tex` as PNG bytes on a transparent canvas. `dark` picks the
/// ink for a dark ground, `display` lays the source out as display math.
pub fn math_png(tex: &str, dark: bool, display: bool) -> Result<Vec<u8>, String> {
    if tex.len() > MAX_SOURCE {
        return Err(format!("the TeX source is over {} bytes", MAX_SOURCE));
    }
    let ast = ratex_parser::parse(tex).map_err(|e| e.to_string())?;
    let mut options = ratex_layout::LayoutOptions::default();
    options.style = if display { MathStyle::Display } else { MathStyle::Text };
    options.color = if dark {
        Color::rgb(0.9, 0.93, 0.95)
    } else {
        Color::rgb(0.11, 0.12, 0.14)
    };
    let root = ratex_layout::layout(&ast, &options);
    ratex_layout::validate_layout(&root)?;
    let list = ratex_layout::to_display_list(&root);
    let mut render = ratex_render::RenderOptions::default();
    render.font_size = if display { 22.0 } else { 15.0 };
    render.padding = 8.0;
    render.device_pixel_ratio = 2.0;
    render.background_color = Color::new(0.0, 0.0, 0.0, 0.0);
    ratex_render::render_to_png(&list, &render)
}

/// The canvas a Mermaid diagram is drawn on: `background` when it is a
/// `#rrggbb` hex, else the palette's own for `dark`.
fn canvas(background: &str, dark: bool) -> String {
    let hex = background.trim();
    if hex.len() == 7 && hex.starts_with('#') && hex[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        hex.to_ascii_lowercase()
    } else if dark {
        "#0c0e11".to_string()
    } else {
        "#f6f7f9".to_string()
    }
}

/// The Mermaid `source` (a flowchart or graph) as PNG bytes at twice its
/// natural size, on the `background` (`#rrggbb`) canvas; `dark` picks the
/// palette. System fonts draw it, so CJK labels work.
pub fn diagram_png(source: &str, dark: bool, background: &str) -> Result<Vec<u8>, String> {
    if source.len() > MAX_SOURCE {
        return Err(format!("the Mermaid source is over {} bytes", MAX_SOURCE));
    }
    let mut theme = mermaid_rs_renderer::Theme::modern();
    theme.font_family = r#"Inter, ui-sans-serif, system-ui, -apple-system, "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", "Noto Sans CJK SC", "WenQuanYi Micro Hei", sans-serif"#.to_string();
    theme.background = canvas(background, dark);
    if dark {
        theme.primary_color = "#262a33".to_string();
        theme.primary_text_color = "#e6edf3".to_string();
        theme.primary_border_color = "#8b93a7".to_string();
        theme.line_color = "#c9d1d9".to_string();
        theme.secondary_color = "#2d313a".to_string();
        theme.tertiary_color = "#31353f".to_string();
        theme.edge_label_background = "rgba(22,24,28,0.92)".to_string();
        theme.cluster_background = "#2a2d22".to_string();
        theme.cluster_border = "#9a9a4d".to_string();
        theme.text_color = "#e6edf3".to_string();
    }
    let options = mermaid_rs_renderer::RenderOptions {
        theme,
        layout: Default::default(),
    };
    let font_family = options.theme.font_family.clone();
    let svg = mermaid_rs_renderer::render_with_options(source, options).map_err(|e| e.to_string())?;
    svg_to_png(&svg, 2.0, &font_family)
}

/// The SVG at `zoom` times its natural size, on system fonts, as PNG
/// bytes.
fn svg_to_png(svg: &str, zoom: f32, font_family: &str) -> Result<Vec<u8>, String> {
    let mut opt = usvg::Options::default();
    opt.font_family = font_family.to_string();
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(svg, &opt).map_err(|e| e.to_string())?;
    let size = tree.size();
    let width = ((size.width() * zoom) as u32).max(1);
    let height = ((size.height() * zoom) as u32).max(1);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| "could not allocate the canvas".to_string())?;
    let mut pixmap_mut = pixmap.as_mut();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(zoom, zoom), &mut pixmap_mut);
    let mut buf: Vec<u8> = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(pixmap.data()).map_err(|e| e.to_string())?;
    }
    Ok(buf)
}

/// The preview engine for the app side: the same renders as PNG `data:`
/// URIs, off the engine's thread.
#[module]
pub struct Preview;

#[module]
impl Preview {
    /// Renders the TeX `tex` (RaTeX) to a PNG `data:` URI on a
    /// transparent canvas. `dark` picks the ink for a dark ground,
    /// `display` lays the source out as display math. Rejects when the
    /// source does not parse or render.
    pub async fn render_math(tex: String, dark: bool, display: bool) -> Result<String, String> {
        let png = blocking(move || math_png(&tex, dark, display)).await.map_err(|e| e.to_string())??;
        Ok(data_uri(&png))
    }

    /// Renders the Mermaid `source` (a flowchart or graph) to a PNG
    /// `data:` URI on the `background` (`#rrggbb`) canvas, `dark` picking its
    /// palette. Rejects when the source does not parse or render.
    pub async fn render_diagram(source: String, dark: bool, background: String) -> Result<String, String> {
        let png = blocking(move || diagram_png(&source, dark, &background)).await.map_err(|e| e.to_string())??;
        Ok(data_uri(&png))
    }
}

