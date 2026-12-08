//! Фоновый запуск на Windows (`settings::background_run`: снимки, туры, замеры FPS): окно игры
//! не должно само становиться активным, пока человек работает за компьютером.
//!
//! Bevy открывает окно без активации (`Window::focused = false`), но Windows всё равно отдаёт
//! фокус следующему окну по порядку, когда активное окно закрывается, прячется или сворачивается
//! (например, мелькнувшее окно консоли). Новое окно игры лежит сверху — фокус достаётся ему.
//! Стиль WS_EX_NOACTIVATE это запрещает: система больше не делает окно активным сама, клик по
//! нему тоже. WS_EX_APPWINDOW оставляет кнопку на панели задач, чтобы окно можно было найти и
//! закрыть. winit переписывает стили окна при смене его состояния, поэтому раз в секунду
//! проверяем стиль и возвращаем, если пропал.

#[cfg(all(windows, target_pointer_width = "64"))]
mod win {
    use bevy::ecs::system::NonSendMarker;
    use bevy::prelude::*;
    use bevy::window::{PrimaryWindow, RawHandleWrapper};

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_NOACTIVATE: isize = 0x0800_0000;
    const WS_EX_APPWINDOW: isize = 0x0004_0000;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    }

    /// Только в главном потоке (`NonSendMarker`): окно создано там, и смена стиля синхронно
    /// шлёт окну сообщения — из другого потока это ждало бы главный поток, занятый кадром.
    pub fn keep_inactive(
        _main_thread: NonSendMarker,
        time: Res<Time<Real>>,
        mut next_check: Local<f32>,
        window: Query<&RawHandleWrapper, With<PrimaryWindow>>,
    ) {
        let now = time.elapsed_secs();
        if now < *next_check {
            return;
        }
        let Ok(handle) = window.single() else { return };
        *next_check = now + 1.0;
        let wgpu::rwh::RawWindowHandle::Win32(h) = handle.get_window_handle() else { return };
        let hwnd = h.hwnd.get();
        let want = WS_EX_NOACTIVATE | WS_EX_APPWINDOW;
        // SAFETY: окно наше (компонент есть, пока окно живо), вызов из потока, создавшего окно;
        // для уже закрытого окна оба вызова просто вернут ошибку.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ex != 0 && ex & want != want {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | want);
            }
        }
    }
}

/// Подключает слежение за стилем окна — только на Windows и только в фоновом запуске.
pub fn add(app: &mut bevy::prelude::App) {
    #[cfg(all(windows, target_pointer_width = "64"))]
    if crate::settings::background_run() {
        app.add_systems(bevy::prelude::Update, win::keep_inactive);
    }
    #[cfg(not(all(windows, target_pointer_width = "64")))]
    let _ = app;
}
