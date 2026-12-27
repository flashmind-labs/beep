//! Serves the pages agents made from their own scheme, `beepview:`.

use beep_app::{
    agents::artifacts::{Pages, Route, read_sibling, route, unavailable},
    fleet::Fleet,
};
use std::sync::Arc;
use tauri::{
    AppHandle, Manager,
    http::{Request, Response},
};

/// Handles a `beepview:` URI scheme protocol request for `app`.
pub(crate) fn serve_uri<R: tauri::Runtime>(
    app: &AppHandle<R>,
    request: Request<Vec<u8>>,
    responder: tauri::UriSchemeResponder,
) {
    let Some(backend) = app.try_state::<beep_app::App>() else {
        return responder.respond(unavailable());
    };
    // Held from `prepare` on.
    let Some(pages) = backend.try_state::<Pages>() else {
        return responder.respond(unavailable());
    };

    match route(&pages, &request) {
        Route::Done(response) => responder.respond(response),
        Route::Read(file) => {
            let fleet = backend
                .try_state::<Arc<Fleet>>()
                .map(|fleet| fleet.inner().clone());
            tauri::async_runtime::spawn(async move {
                let response: Response<Vec<u8>> = match fleet {
                    Some(fleet) => {
                        file.serve(|at| async move { read_sibling(&fleet, at).await })
                            .await
                    }
                    None => unavailable(),
                };
                responder.respond(response);
            });
        }
    }
}
