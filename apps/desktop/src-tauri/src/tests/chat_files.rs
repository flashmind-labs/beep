use super::picture_name;

#[test]
fn a_saved_picture_gets_its_types_extension() {
    assert_eq!(picture_name("image-0123", "image/png"), "image-0123.png");
    assert_eq!(picture_name("photo", "image/jpeg"), "photo.jpg");
    assert_eq!(picture_name("shot.png", "image/png"), "shot.png");
    assert_eq!(picture_name("../x", "image/webp"), "x.webp");
}
