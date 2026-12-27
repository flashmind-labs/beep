use super::*;
use beep_controller::{AppController, AppPaths, NullSink};
use std::sync::Arc;

#[gpui_kit::test]
fn clears_the_typed_secret_when_the_form_closes(cx: &mut gpui_kit::TestAppContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let controller = AppController::start_offline_preview(
        AppPaths::new(dir.path().to_path_buf()).expect("paths"),
        Arc::new(NullSink),
        runtime.handle().clone(),
    )
    .expect("controller");
    cx.update(gpui_kit::init);
    let (view, cx) =
        cx.add_window_view(|window, cx| CredentialSettings::new(controller, window, cx));

    view.update_in(cx, |this, window, cx| {
        let id = this.rows.as_ref().expect("rows")[0].id.clone();
        this.edit(Some(id.clone()), window, cx);
        this.save(window, cx);
        assert_eq!(this.error, "Paste the token first.");

        this.secret.update(cx, |input, cx| {
            input.set_value("ghp_placeholder", window, cx)
        });
        this.edit(None, window, cx);
        this.edit(Some(id), window, cx);
        assert_eq!(this.secret.read(cx).value(), "");
    });
}
