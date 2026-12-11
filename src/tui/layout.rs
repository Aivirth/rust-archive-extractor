use ratatui::layout::Rect;

pub fn centered_fixed(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

/// Keep the end of a path visible when it is wider than its field.
pub fn tail(text: &str, max_chars: usize) -> String {
    let max_chars = max_chars.max(1);
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let mut result = String::from("…");
    result.extend(text.chars().skip(count - (max_chars - 1)));
    result
}
