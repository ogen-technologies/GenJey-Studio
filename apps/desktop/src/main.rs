mod bridge;
#[path = "../../legal.rs"]
mod legal;
mod session;
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QQmlEngine, QString, QUrl};
use std::pin::Pin;
fn main() -> std::process::ExitCode {
    if legal::handle_option() {
        return std::process::ExitCode::SUCCESS;
    }
    let mut app = QGuiApplication::new();
    bridge::ffi::configureStudioStyle(&QString::from(env!("CARGO_PKG_VERSION")));
    let mut engine = QQmlApplicationEngine::new();
    if let Some(mut e) = engine.as_mut() {
        let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = failed.clone();
        e.as_mut()
            .on_object_creation_failed(move |_, _| {
                seen.store(true, std::sync::atomic::Ordering::Relaxed);
            })
            .release();
        e.as_mut()
            .load(&QUrl::from("qrc:/qt/qml/Studio/Native/qml/Main.qml"));
        if failed.load(std::sync::atomic::Ordering::Relaxed) {
            return std::process::ExitCode::from(2);
        }
        if std::env::args().any(|x| x == "--smoke") {
            let path = std::env::var("STUDIO_SCREENSHOT")
                .unwrap_or_else(|_| "/tmp/studio-desktop.png".into());
            bridge::ffi::startStudioSmoke(e.as_mut(), &QString::from(path));
        }
        let e: Pin<&mut QQmlEngine> = e.upcast_pin();
        e.on_quit(|_| {}).release();
    }
    if let Some(a) = app.as_mut() {
        return std::process::ExitCode::from(a.exec().clamp(0, 255) as u8);
    }
    std::process::ExitCode::FAILURE
}
