use eframe::egui::{
    self, Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Response, Sense, Ui,
};
use std::{collections::HashMap, sync::OnceLock};

/// Semantic icons used by the application.
///
/// The glyphs come from Lucide. Keeping this small semantic layer means the
/// rest of the UI never depends on a font codepoint or on a visual icon name.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Icon {
    Wrench,
    House,
    FileText,
    ChartBar,
    Gear,
    ShieldCheck,
    CheckCircle,
    Broom,
    Shield,
    Trash,
    Clock,
    Info,
    X,
    ChevronDown,
    ChevronUp,
    Circle,
    Alert,
    Minus,
    HardDrive,
    Memory,
    Battery,
    Cpu,
    RefreshCw,
    ArrowRight,
    CodeXml,
    Coffee,
    Globe,
    Microsoft,
    Folder,
    Users,
    Image,
    Film,
    Music,
    Archive,
    AppWindow,
}

const LUCIDE_FAMILY: &str = "Assistools Lucide";

/// Adds the single embedded Lucide font to an existing font configuration.
///
/// This must be done before `Context::set_fonts` is called so the icon font is
/// not discarded by the typography configuration.
pub(crate) fn register(fonts: &mut egui::FontDefinitions) {
    fonts.font_data.insert(
        "assistools-lucide".to_owned(),
        egui::FontData::from_static(lucide_icons::LUCIDE_FONT_BYTES).into(),
    );
    fonts
        .families
        .entry(FontFamily::Name(LUCIDE_FAMILY.into()))
        .or_default()
        .insert(0, "assistools-lucide".to_owned());
}

pub fn show(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    paint(ui.painter(), rect, icon, color);
    response
}

pub fn show_browser(ui: &mut Ui, browser: &str, size: f32) -> Response {
    let key = if browser.starts_with("Mozilla Firefox") {
        "firefox"
    } else if browser.starts_with("Google Chrome") {
        "chrome"
    } else if browser.starts_with("Microsoft Edge") {
        "edge"
    } else if browser.starts_with("Brave") {
        "brave"
    } else if browser.starts_with("Opera GX") {
        "opera-gx"
    } else {
        "opera"
    };
    let polygons = BROWSER_SVG_POLYGONS.get_or_init(|| {
        [
            ("chrome", include_str!("../../assets/browser_icons/chrome.svg")),
            ("firefox", include_str!("../../assets/browser_icons/firefox.svg")),
            ("edge", include_str!("../../assets/browser_icons/edge.svg")),
            ("brave", include_str!("../../assets/browser_icons/brave.svg")),
            ("opera", include_str!("../../assets/browser_icons/opera.svg")),
            ("opera-gx", include_str!("../../assets/browser_icons/opera_gx.svg")),
        ]
        .into_iter()
        .map(|(key, source)| (key, parse_browser_svg(source)))
        .collect()
    });
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    for polygon in polygons.get(key).into_iter().flatten() {
        let points = polygon
            .points
            .iter()
            .map(|point| {
                Pos2::new(rect.left() + point.x * size / 64.0, rect.top() + point.y * size / 64.0)
            })
            .collect::<Vec<_>>();
        ui.painter().add(egui::Shape::convex_polygon(points, polygon.fill, egui::Stroke::NONE));
    }
    response
}

struct BrowserSvgPolygon {
    points: Vec<Pos2>,
    fill: Color32,
}

static BROWSER_SVG_POLYGONS: OnceLock<HashMap<&'static str, Vec<BrowserSvgPolygon>>> =
    OnceLock::new();

fn parse_browser_svg(source: &str) -> Vec<BrowserSvgPolygon> {
    let mut shapes = Vec::new();
    for tag in source.split('<').skip(1).filter(|tag| {
        tag.starts_with("circle ") || tag.starts_with("ellipse ") || tag.starts_with("polygon ")
    }) {
        let Some(fill) = svg_attribute(tag, "fill").and_then(parse_svg_color) else { continue };
        let points: Vec<Pos2> = if tag.starts_with("circle ") || tag.starts_with("ellipse ") {
            let Some(cx) = svg_attribute(tag, "cx").and_then(|value| value.parse::<f32>().ok())
            else {
                continue;
            };
            let Some(cy) = svg_attribute(tag, "cy").and_then(|value| value.parse::<f32>().ok())
            else {
                continue;
            };
            let (radius_x, radius_y) = if tag.starts_with("ellipse ") {
                let Some(radius_x) =
                    svg_attribute(tag, "rx").and_then(|value| value.parse::<f32>().ok())
                else {
                    continue;
                };
                let Some(radius_y) =
                    svg_attribute(tag, "ry").and_then(|value| value.parse::<f32>().ok())
                else {
                    continue;
                };
                (radius_x, radius_y)
            } else {
                let Some(radius) =
                    svg_attribute(tag, "r").and_then(|value| value.parse::<f32>().ok())
                else {
                    continue;
                };
                (radius, radius)
            };
            (0..48)
                .map(|index| {
                    let angle = std::f32::consts::TAU * index as f32 / 48.0;
                    Pos2::new(cx + radius_x * angle.cos(), cy + radius_y * angle.sin())
                })
                .collect()
        } else {
            let Some(points) = svg_attribute(tag, "points") else { continue };
            points
                .split_whitespace()
                .filter_map(|pair| {
                    let (x, y) = pair.split_once(',')?;
                    Some(Pos2::new(x.parse().ok()?, y.parse().ok()?))
                })
                .collect()
        };
        if points.len() >= 3 {
            shapes.push(BrowserSvgPolygon { points, fill });
        }
    }
    shapes
}

fn svg_attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!("{name}=\"");
    let start = tag.find(&marker)? + marker.len();
    let end = tag[start..].find('"')? + start;
    Some(&tag[start..end])
}

fn parse_svg_color(value: &str) -> Option<Color32> {
    let value = value.strip_prefix('#')?;
    if value.len() != 6 {
        return None;
    }
    Some(Color32::from_rgb(
        u8::from_str_radix(&value[0..2], 16).ok()?,
        u8::from_str_radix(&value[2..4], 16).ok()?,
        u8::from_str_radix(&value[4..6], 16).ok()?,
    ))
}

pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    if icon == Icon::Microsoft {
        paint_microsoft(painter, rect, color);
        return;
    }

    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph(icon).to_string(),
        FontId::new(rect.width() * 0.92, FontFamily::Name(LUCIDE_FAMILY.into())),
        color,
    );
}

fn glyph(icon: Icon) -> char {
    let icon = match icon {
        Icon::Wrench => lucide_icons::Icon::Wrench,
        Icon::House => lucide_icons::Icon::House,
        Icon::FileText => lucide_icons::Icon::FileText,
        Icon::ChartBar => lucide_icons::Icon::ChartBar,
        Icon::Gear => lucide_icons::Icon::Cog,
        Icon::ShieldCheck => lucide_icons::Icon::ShieldCheck,
        Icon::CheckCircle => lucide_icons::Icon::CircleCheck,
        Icon::Broom => lucide_icons::Icon::Broom,
        Icon::Shield => lucide_icons::Icon::Shield,
        Icon::Trash => lucide_icons::Icon::Trash2,
        Icon::Clock => lucide_icons::Icon::Clock,
        Icon::Info => lucide_icons::Icon::Info,
        Icon::X => lucide_icons::Icon::X,
        Icon::ChevronDown => lucide_icons::Icon::ChevronDown,
        Icon::ChevronUp => lucide_icons::Icon::ChevronUp,
        Icon::Circle => lucide_icons::Icon::Circle,
        Icon::Alert => lucide_icons::Icon::TriangleAlert,
        Icon::Minus => lucide_icons::Icon::Minus,
        Icon::HardDrive => lucide_icons::Icon::HardDrive,
        Icon::Memory => lucide_icons::Icon::MemoryStick,
        Icon::Battery => lucide_icons::Icon::Battery,
        Icon::Cpu => lucide_icons::Icon::Cpu,
        Icon::RefreshCw => lucide_icons::Icon::RefreshCw,
        Icon::ArrowRight => lucide_icons::Icon::ArrowRight,
        Icon::CodeXml => lucide_icons::Icon::CodeXml,
        Icon::Coffee => lucide_icons::Icon::Coffee,
        Icon::Globe => lucide_icons::Icon::Globe,
        Icon::Folder => lucide_icons::Icon::Folder,
        Icon::Users => lucide_icons::Icon::Users,
        Icon::Image => lucide_icons::Icon::Image,
        Icon::Film => lucide_icons::Icon::Film,
        Icon::Music => lucide_icons::Icon::Music,
        Icon::Archive => lucide_icons::Icon::Archive,
        Icon::AppWindow => lucide_icons::Icon::AppWindow,
        Icon::Microsoft => unreachable!("the Microsoft mark is painted separately"),
    };
    char::from(icon)
}

fn paint_microsoft(painter: &Painter, rect: Rect, color: Color32) {
    let pane = rect.width() * 0.31;
    let gap = rect.width() * 0.08;
    let total = pane * 2.0 + gap;
    let left = rect.center().x - total / 2.0;
    let top = rect.center().y - total / 2.0;

    for row in 0..2 {
        for column in 0..2 {
            let position =
                Pos2::new(left + column as f32 * (pane + gap), top + row as f32 * (pane + gap));
            painter.rect_filled(
                Rect::from_min_size(position, egui::vec2(pane, pane)),
                egui::CornerRadius::same(0),
                color,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lucide_font_resolves_icon_glyphs() {
        let mut definitions = egui::FontDefinitions::default();
        register(&mut definitions);

        let mut fonts = egui::text::Fonts::new(Default::default(), definitions);
        let font_id = FontId::new(16.0, FontFamily::Name(LUCIDE_FAMILY.into()));

        assert!(fonts.has_glyph(&font_id, glyph(Icon::House)));
        assert!(fonts.has_glyph(&font_id, glyph(Icon::ShieldCheck)));
        assert!(fonts.has_glyph(&font_id, glyph(Icon::HardDrive)));
        assert!(fonts.has_glyph(&font_id, glyph(Icon::Memory)));
        assert!(fonts.has_glyph(&font_id, glyph(Icon::Battery)));
        assert!(fonts.has_glyph(&font_id, glyph(Icon::Cpu)));
    }
}
