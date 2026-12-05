use std::{cell::RefCell, path::PathBuf};

use objc2::{DefinedClass, MainThreadOnly, define_class, rc::Retained, runtime::ProtocolObject};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString, NSURL};
use objc2_ui_kit::{
    UIDocumentPickerDelegate, UIDocumentPickerViewController, UIModalPresentationStyle,
    UIViewController,
};
use tauri::Manager;
use tokio::sync::oneshot;

use crate::dto::{AppError, ErrorCode};

type PickerResult = Result<Option<String>, AppError>;

thread_local! {
    // UIKit holds its picker delegate weakly. Keep it alive until Save or Cancel.
    static ACTIVE_EXPORT: RefCell<Option<Retained<ExportDelegate>>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Option<oneshot::Sender<PickerResult>>>]
    struct ExportDelegate;

    unsafe impl NSObjectProtocol for ExportDelegate {}

    unsafe impl UIDocumentPickerDelegate for ExportDelegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn document_picker_did_pick_documents_at_urls(
            &self,
            _picker: &UIDocumentPickerViewController,
            urls: &NSArray<NSURL>,
        ) {
            let result = urls.firstObject()
                .and_then(|url| url.lastPathComponent())
                .map(|name| Some(name.to_string()))
                .ok_or_else(picker_error);
            self.complete(result);
        }

        #[unsafe(method(documentPickerWasCancelled:))]
        fn document_picker_was_cancelled(&self, _picker: &UIDocumentPickerViewController) {
            self.complete(Ok(None));
        }
    }
);

impl ExportDelegate {
    fn complete(&self, result: PickerResult) {
        let send = self.ivars().borrow_mut().take();
        if let Some(send) = send {
            let _delegate = ACTIVE_EXPORT.with(|active| active.borrow_mut().take());
            let _ = send.send(result);
        }
    }
}

pub(in crate::runtime) async fn pick_destination(
    app: &tauri::AppHandle,
    source: PathBuf,
) -> PickerResult {
    let window = app.get_webview_window("main").ok_or_else(picker_error)?;
    let (send, receive) = oneshot::channel();
    window
        .with_webview(move |webview| {
            // Tauri supplies this UIKit controller on the main thread for this callback.
            let presenter = unsafe {
                webview
                    .view_controller()
                    .cast::<UIViewController>()
                    .as_ref()
            };
            let Some(presenter) = presenter.filter(|view| {
                view.viewIfLoaded().and_then(|view| view.window()).is_some()
                    && view.presentedViewController().is_none()
                    && ACTIVE_EXPORT.with(|active| active.borrow().is_none())
            }) else {
                let _ = send.send(Err(picker_error()));
                return;
            };
            let main = presenter.mtm();
            let url = NSURL::fileURLWithPath(&NSString::from_str(&source.to_string_lossy()));
            let picker = UIDocumentPickerViewController::initForExportingURLs_asCopy(
                main.alloc(),
                &NSArray::from_retained_slice(&[url]),
                true,
            );
            let delegate = main
                .alloc::<ExportDelegate>()
                .set_ivars(RefCell::new(Some(send)));
            // NSObject's initializer consumes the allocated delegate and preserves its ivars.
            let delegate: Retained<ExportDelegate> =
                unsafe { objc2::msg_send![super(delegate), init] };
            picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            picker.setModalPresentationStyle(UIModalPresentationStyle::FullScreen);
            ACTIVE_EXPORT.with(|active| *active.borrow_mut() = Some(delegate));
            presenter.presentViewController_animated_completion(&picker, true, None);
        })
        .map_err(|_| picker_error())?;
    receive.await.map_err(|_| picker_error())?
}

fn picker_error() -> AppError {
    AppError::new(
        ErrorCode::Storage,
        "Could not export the file through Files. Try again.",
    )
}
