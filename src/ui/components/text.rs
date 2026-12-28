use eframe::egui::{self, Context, RichText, Ui};

use crate::ui::theme;

pub fn title(ctx: &Context, text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::text_primary(ctx)).size(theme::TYPE_TITLE).strong()
}

pub fn body(ctx: &Context, text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::text_primary(ctx)).size(theme::TYPE_BODY)
}

pub fn body_muted(ctx: &Context, text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::text_secondary(ctx)).size(theme::TYPE_BODY)
}

pub fn meta(ctx: &Context, text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::text_secondary(ctx)).size(theme::TYPE_META)
}

pub fn trim_name(name: &str, max_chars: usize) -> String {
    if name.chars().count() <= max_chars {
        name.to_string()
    } else {
        let mut s: String = name.chars().take(max_chars.saturating_sub(3)).collect();
        s.push_str("...");
        s
    }
}

/// Left content, then right-aligned content on the same line.
pub fn split_row<R>(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        left(ui);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right).inner
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_name_counts_characters() {
        assert_eq!(trim_name("Tiến trình", 10), "Tiến trình");
        assert_eq!(trim_name("Tiến trình", 8), "Tiến ...");
    }
}
