use super::*;

fn stroke(tool: Tool, points: &[(f32, f32)]) -> Stroke {
    Stroke {
        tool,
        width: 8.0,
        points: points.to_vec(),
    }
}

#[test]
fn undo_and_redo_take_back_strokes_and_a_clear() {
    let mut drawing = Drawing::default();
    drawing.add(stroke(Tool::Pen(0), &[(1.0, 1.0)]));
    drawing.clear();
    assert!(drawing.strokes.is_empty());
    drawing.undo();
    assert_eq!(drawing.strokes.len(), 1);
    drawing.undo();
    assert!(drawing.strokes.is_empty());
    drawing.redo();
    assert_eq!(drawing.strokes.len(), 1);

    drawing.undo();
    drawing.add(stroke(Tool::Eraser, &[(1.0, 1.0)]));
    drawing.redo();
    assert_eq!(drawing.strokes.len(), 1, "a new stroke ends what redo had");
    assert!(!drawing.drawn(), "an eraser draws nothing");
}

#[test]
fn the_picture_is_cropped_to_the_ink_on_white_paper() {
    assert!(picture(&[Rc::new(stroke(Tool::Eraser, &[(9.0, 9.0)]))]).is_none());

    let line = stroke(Tool::Pen(0xe03131), &[(100.0, 100.0), (500.0, 100.0)]);
    let sent = picture(&[Rc::new(line)]).expect("a picture");
    assert_eq!(
        (sent.name.as_str(), sent.mime.as_str()),
        ("Drawing.png", "image/png")
    );
    let pixels = image::load_from_memory(&sent.data)
        .expect("a png")
        .to_rgba8();
    // 400 of line, 8 of pen and 24 of margin on each side; a small side keeps its paper.
    assert_eq!(pixels.dimensions(), (912, 480));
    assert_eq!(pixels.get_pixel(0, 0).0, [255, 255, 255, 255]);
    assert_eq!(pixels.get_pixel(456, 240).0, [224, 49, 49, 255]);
}
