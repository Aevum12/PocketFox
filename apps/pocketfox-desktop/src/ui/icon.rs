use eframe::egui;
use std::sync::OnceLock;

const PNG: &[u8] = include_bytes!("../../assets/pocketfox.png");

fn pixels() -> &'static image::RgbaImage {
    static PIXELS: OnceLock<image::RgbaImage> = OnceLock::new();
    PIXELS.get_or_init(|| {
        image::load_from_memory(PNG)
            .expect("valid bundled icon")
            .into_rgba8()
    })
}

pub(super) fn window_icon() -> egui::IconData {
    let pixels = pixels();
    egui::IconData {
        width: pixels.width(),
        height: pixels.height(),
        rgba: pixels.as_raw().clone(),
    }
}

pub(super) fn header_icon(ui: &mut egui::Ui) -> egui::Response {
    let id = egui::Id::unique("pocketfox-header-icon");
    let texture = ui
        .ctx()
        .data_mut(|data| data.get_temp::<egui::TextureHandle>(id));
    let texture = texture.unwrap_or_else(|| {
        let pixels = pixels();
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [pixels.width() as usize, pixels.height() as usize],
            pixels.as_raw(),
        );
        let texture = ui
            .ctx()
            .load_texture("pocketfox-icon", image, egui::TextureOptions::LINEAR);
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, texture.clone()));
        texture
    });
    ui.add(egui::Image::new(&texture).fit_to_exact_size(egui::vec2(24.0, 24.0)))
}
