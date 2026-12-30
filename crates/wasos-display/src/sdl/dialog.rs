use super::SdlWindow;
use super::ffi::{SDL_ShowOpenFileDialog, SDL_ShowOpenFolderDialog, SDL_ShowSaveFileDialog};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex};

/// Resultado del diálogo nativo de archivos de SDL3.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeDialogOutcome {
    Selected(PathBuf),
    Cancelled,
    Error,
}

/// Controlador no bloqueante para un diálogo nativo abierto en SDL3.
/// Comparte un `Arc<Mutex<_>>` con la devolución de llamada para seguir siendo
/// seguro incluso si la ventana se destruye antes de que termine el diálogo del SO.
pub struct NativeFileDialogHandle {
    result: Arc<Mutex<Option<NativeDialogOutcome>>>,
}

impl NativeFileDialogHandle {
    pub fn try_poll(&self) -> Option<NativeDialogOutcome> {
        let mut slot = self.result.lock().unwrap_or_else(|e| e.into_inner());
        slot.take()
    }
}

unsafe extern "C" fn native_file_dialog_callback(
    userdata: *mut c_void,
    filelist: *const *const c_char,
    _filter: c_int,
) {
    if userdata.is_null() {
        return;
    }
    // SAFETY: `userdata` fue creado con `Arc::into_raw` al lanzar el diálogo y SDL3
    // garantiza invocar este callback exactamente una vez por diálogo.
    let shared = unsafe { Arc::from_raw(userdata.cast::<Mutex<Option<NativeDialogOutcome>>>()) };
    let outcome = if filelist.is_null() {
        NativeDialogOutcome::Error
    } else {
        // SAFETY: SDL3 garantiza un arreglo terminado en NULL cuando `filelist` no es NULL.
        let first = unsafe { *filelist };
        if first.is_null() {
            NativeDialogOutcome::Cancelled
        } else {
            // SAFETY: Al no ser NULL `filelist[0]`, existe al menos la posición `filelist[1]`.
            let second = unsafe { *filelist.add(1) };
            if !second.is_null() {
                NativeDialogOutcome::Error
            } else {
                // SAFETY: `first` es una cadena C válida durante la invocación del callback.
                match unsafe { CStr::from_ptr(first) }.to_str() {
                    Ok(s) if !s.is_empty() => NativeDialogOutcome::Selected(PathBuf::from(s)),
                    _ => NativeDialogOutcome::Error,
                }
            }
        }
    };
    let mut slot = shared.lock().unwrap_or_else(|e| e.into_inner());
    *slot = Some(outcome);
}

impl SdlWindow {
    pub fn show_open_file_dialog(&self) -> NativeFileDialogHandle {
        let result = Arc::new(Mutex::new(None));
        let raw = Arc::into_raw(Arc::clone(&result))
            .cast_mut()
            .cast::<c_void>();
        // SAFETY: `raw` transfiere la propiedad del clon de `Arc` al callback único de SDL3;
        // `self.window` es válido durante la llamada.
        unsafe {
            SDL_ShowOpenFileDialog(
                Some(native_file_dialog_callback),
                raw,
                self.window,
                ptr::null(),
                0,
                ptr::null(),
                false,
            );
        }
        NativeFileDialogHandle { result }
    }

    pub fn show_save_file_dialog(&self) -> NativeFileDialogHandle {
        let result = Arc::new(Mutex::new(None));
        let raw = Arc::into_raw(Arc::clone(&result))
            .cast_mut()
            .cast::<c_void>();
        // SAFETY: `raw` transfiere la propiedad del clon de `Arc` al callback único de SDL3;
        // `self.window` es válido durante la llamada.
        unsafe {
            SDL_ShowSaveFileDialog(
                Some(native_file_dialog_callback),
                raw,
                self.window,
                ptr::null(),
                0,
                ptr::null(),
            );
        }
        NativeFileDialogHandle { result }
    }

    pub fn show_open_folder_dialog(&self) -> NativeFileDialogHandle {
        let result = Arc::new(Mutex::new(None));
        let raw = Arc::into_raw(Arc::clone(&result))
            .cast_mut()
            .cast::<c_void>();
        // SAFETY: `raw` transfiere la propiedad del clon de `Arc` al callback único de SDL3;
        // `self.window` es válido durante la llamada.
        unsafe {
            SDL_ShowOpenFolderDialog(
                Some(native_file_dialog_callback),
                raw,
                self.window,
                ptr::null(),
                false,
            );
        }
        NativeFileDialogHandle { result }
    }
}
