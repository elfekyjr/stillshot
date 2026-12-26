use ab_glyph::FontArc;
use image::{Rgba, RgbaImage};
use imageproc::{drawing, rect::Rect};
use std::{collections::VecDeque, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Arrow,
    Box,
    Oval,
    Pen,
    Highlight,
    Text,
    Step,
    Blur,
    Redact,
    Crop,
}

impl Tool {
    pub const ALL: [Self; 10] = [
        Self::Arrow,
        Self::Box,
        Self::Oval,
        Self::Pen,
        Self::Highlight,
        Self::Text,
        Self::Step,
        Self::Blur,
        Self::Redact,
        Self::Crop,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Arrow => "Arrow",
            Self::Box => "Box",
            Self::Oval => "Oval",
            Self::Pen => "Pen",
            Self::Highlight => "Highlight",
            Self::Text => "Text",
            Self::Step => "Step",
            Self::Blur => "Blur",
            Self::Redact => "Redact",
            Self::Crop => "Crop",
        }
    }
}

#[derive(Clone)]
struct Revision {
    image: Arc<RgbaImage>,
    step: u32,
}

#[derive(Default)]
pub struct Editor {
    current: Option<Revision>,
    undo: VecDeque<Revision>,
    redo: Vec<Revision>,
}

impl Editor {
    pub fn image(&self) -> Option<&Arc<RgbaImage>> {
        self.current.as_ref().map(|revision| &revision.image)
    }
    pub fn load(&mut self, image: RgbaImage) {
        self.current = Some(Revision {
            image: Arc::new(image),
            step: 1,
        });
        self.undo.clear();
        self.redo.clear();
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo(&mut self) {
        if let Some(revision) = self.undo.pop_back() {
            if let Some(current) = self.current.replace(revision) {
                self.redo.push(current);
            }
        }
    }
    pub fn redo(&mut self) {
        if let Some(revision) = self.redo.pop() {
            if let Some(current) = self.current.replace(revision) {
                self.undo.push_back(current);
            }
        }
    }
    pub fn apply(&mut self, mark: Mark<'_>) -> bool {
        let Some(current) = self.current.as_ref() else {
            return false;
        };
        let Some(image) = apply(&current.image, &mark, current.step) else {
            return false;
        };
        let step = current.step + u32::from(mark.tool == Tool::Step);
        let old = self
            .current
            .replace(Revision {
                image: Arc::new(image),
                step,
            })
            .unwrap();
        self.undo.push_back(old);
        self.redo.clear();
        let mut bytes = self
            .undo
            .iter()
            .map(|revision| revision.image.as_raw().len())
            .sum::<usize>();
        while self.undo.len() > 1 && (self.undo.len() > 20 || bytes > 96 * 1024 * 1024) {
            bytes -= self.undo.pop_front().unwrap().image.as_raw().len();
        }
        true
    }
}

pub struct Mark<'a> {
    pub tool: Tool,
    pub points: &'a [(u32, u32)],
    pub color: Rgba<u8>,
    pub width: u32,
    pub text: &'a str,
    pub font: Option<&'a FontArc>,
}

pub fn crop(image: &RgbaImage, first: (u32, u32), last: (u32, u32)) -> Option<RgbaImage> {
    let (x, y, width, height) = area(image, first, last)?;
    Some(image::imageops::crop_imm(image, x, y, width, height).to_image())
}

fn area(image: &RgbaImage, a: (u32, u32), b: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let x = a.0.min(b.0);
    let y = a.1.min(b.1);
    let width = a.0.max(b.0).min(image.width()).saturating_sub(x);
    let height = a.1.max(b.1).min(image.height()).saturating_sub(y);
    (width > 1 && height > 1).then_some((x, y, width, height))
}

fn segment(image: &mut RgbaImage, a: (f32, f32), b: (f32, f32), radius: i32, color: Rgba<u8>) {
    let steps = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) as u32).max(1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = (a.0 + (b.0 - a.0) * t).round() as i32;
        let y = (a.1 + (b.1 - a.1) * t).round() as i32;
        drawing::draw_filled_circle_mut(image, (x, y), radius, color);
    }
}

fn float(point: (u32, u32)) -> (f32, f32) {
    (point.0 as f32, point.1 as f32)
}

fn path(image: &mut RgbaImage, points: &[(u32, u32)], radius: i32, color: Rgba<u8>) {
    if let Some(&first) = points.first() {
        segment(image, float(first), float(first), radius, color);
    }
    for pair in points.windows(2) {
        segment(image, float(pair[0]), float(pair[1]), radius, color);
    }
}

fn apply(image: &RgbaImage, mark: &Mark<'_>, step: u32) -> Option<RgbaImage> {
    let (&a, &b) = (mark.points.first()?, mark.points.last()?);
    if mark.tool == Tool::Crop {
        return crop(image, a, b);
    }
    let mut result = image.clone();
    let radius = (mark.width.clamp(2, 24) as i32 / 2).max(1);
    match mark.tool {
        Tool::Arrow => {
            let (a, b) = (float(a), float(b));
            let direction = (b.1 - a.1).atan2(b.0 - a.0);
            let length = (radius as f32 * 8.0)
                .max(14.0)
                .min((b.0 - a.0).hypot(b.1 - a.1));
            segment(&mut result, a, b, radius, mark.color);
            for offset in [-0.52, 0.52] {
                let angle = direction + offset;
                segment(
                    &mut result,
                    b,
                    (b.0 - length * angle.cos(), b.1 - length * angle.sin()),
                    radius,
                    mark.color,
                );
            }
        }
        Tool::Box | Tool::Oval | Tool::Blur | Tool::Redact => {
            let (x, y, w, h) = area(image, a, b)?;
            match mark.tool {
                Tool::Redact => drawing::draw_filled_rect_mut(
                    &mut result,
                    Rect::at(x as i32, y as i32).of_size(w, h),
                    Rgba([0, 0, 0, 255]),
                ),
                Tool::Blur => {
                    let source = image::imageops::crop_imm(image, x, y, w, h).to_image();
                    let block = (mark.width * 3).max(10);
                    let small = image::imageops::resize(
                        &source,
                        (w / block).max(1),
                        (h / block).max(1),
                        image::imageops::FilterType::Triangle,
                    );
                    let pixels =
                        image::imageops::resize(&small, w, h, image::imageops::FilterType::Nearest);
                    image::imageops::replace(&mut result, &pixels, i64::from(x), i64::from(y));
                }
                Tool::Box => {
                    let a = (x as f32, y as f32);
                    let b = ((x + w - 1) as f32, (y + h - 1) as f32);
                    for (start, end) in [
                        (a, (a.0, b.1)),
                        ((a.0, b.1), b),
                        (b, (b.0, a.1)),
                        ((b.0, a.1), a),
                    ] {
                        segment(&mut result, start, end, radius, mark.color);
                    }
                }
                Tool::Oval => {
                    for inset in 0..mark.width.min(w / 2).min(h / 2) {
                        drawing::draw_hollow_ellipse_mut(
                            &mut result,
                            ((x + w / 2) as i32, (y + h / 2) as i32),
                            (w / 2 - inset) as i32,
                            (h / 2 - inset) as i32,
                            mark.color,
                        );
                    }
                }
                _ => unreachable!(),
            }
        }
        Tool::Pen => path(&mut result, mark.points, radius, mark.color),
        Tool::Highlight => {
            let mut mask = image::GrayImage::new(image.width(), image.height());
            for pair in mark.points.windows(2) {
                let (a, b) = (float(pair[0]), float(pair[1]));
                let length = (b.0 - a.0).hypot(b.1 - a.1).ceil().max(1.0) as u32;
                for i in 0..=length {
                    let t = i as f32 / length as f32;
                    let point = (
                        (a.0 + (b.0 - a.0) * t) as i32,
                        (a.1 + (b.1 - a.1) * t) as i32,
                    );
                    drawing::draw_filled_circle_mut(
                        &mut mask,
                        point,
                        radius * 4,
                        image::Luma([255]),
                    );
                }
            }
            use image::Pixel;
            let color = Rgba([mark.color[0], mark.color[1], mark.color[2], 90]);
            for (pixel, alpha) in result.pixels_mut().zip(mask.pixels()) {
                if alpha[0] > 0 {
                    pixel.blend(&color);
                }
            }
        }
        Tool::Text => {
            let font = mark.font?;
            if mark.text.trim().is_empty() {
                return None;
            }
            drawing::draw_text_mut(
                &mut result,
                mark.color,
                a.0 as i32,
                a.1 as i32,
                (mark.width * 5).max(18) as f32,
                font,
                mark.text,
            );
        }
        Tool::Step => {
            let font = mark.font?;
            let radius = (mark.width as i32 * 3).max(13);
            drawing::draw_filled_circle_mut(
                &mut result,
                (a.0 as i32, a.1 as i32),
                radius,
                mark.color,
            );
            let label = step.to_string();
            let scale = radius as f32 * 1.2;
            let (width, height) = drawing::text_size(scale, font, &label);
            let ink = if u32::from(mark.color[0]) * 54
                + u32::from(mark.color[1]) * 183
                + u32::from(mark.color[2]) * 19
                > 32_768
            {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([255, 255, 255, 255])
            };
            drawing::draw_text_mut(
                &mut result,
                ink,
                a.0 as i32 - width as i32 / 2,
                a.1 as i32 - height as i32 / 2,
                scale,
                font,
                &label,
            );
        }
        Tool::Crop => unreachable!(),
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_tools_change_pixels_or_crop() {
        let source = RgbaImage::from_fn(140, 100, |x, y| {
            Rgba([(x * 7) as u8, (y * 13) as u8, (x + y) as u8, 255])
        });
        let font = crate::ui::system_font().expect("a platform annotation font");
        for tool in Tool::ALL {
            let mut editor = Editor::default();
            editor.load(source.clone());
            assert!(
                editor.apply(Mark {
                    tool,
                    points: &[(14, 18), (35, 42), (76, 62)],
                    color: Rgba([245, 117, 29, 255]),
                    width: 5,
                    text: "Stillshot",
                    font: Some(&font),
                }),
                "operation failed for {tool:?}"
            );
            let changed = editor.image().unwrap().clone();
            if tool == Tool::Crop {
                assert_eq!(changed.dimensions(), (62, 44));
            } else {
                assert_eq!(changed.dimensions(), source.dimensions());
                assert_ne!(*changed, source, "unchanged image for {tool:?}");
            }
            editor.undo();
            assert_eq!(**editor.image().unwrap(), source);
            editor.redo();
            assert_eq!(*editor.image().unwrap(), changed);
        }
    }

    #[test]
    fn redaction_is_opaque_and_undoable() {
        let mut editor = Editor::default();
        let source = RgbaImage::from_pixel(32, 24, Rgba([200, 35, 70, 90]));
        editor.load(source.clone());
        assert!(editor.apply(Mark {
            tool: Tool::Redact,
            points: &[(4, 4), (12, 15)],
            color: Rgba([0, 0, 0, 0]),
            width: 5,
            text: "",
            font: None,
        }));
        let result = editor.image().unwrap();
        assert_eq!(result.get_pixel(5, 5).0, [0, 0, 0, 255]);
        assert_eq!(result.get_pixel(3, 5).0, [200, 35, 70, 90]);
        editor.undo();
        assert_eq!(**editor.image().unwrap(), source);
        editor.redo();
        assert_eq!(editor.image().unwrap().get_pixel(5, 5).0, [0, 0, 0, 255]);
    }
}
