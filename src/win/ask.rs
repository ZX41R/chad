//! Asks with a normal Windows dialog.

use super::wide;
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW},
        UI::{Controls::*, WindowsAndMessaging::*},
    },
    core::{BOOL, HRESULT},
};

pub struct Question<'a> {
    pub title: &'a str,
    pub text: &'a str,
    pub yes: &'a str,
    /// Whether there is anything to choose.
    pub cancel: bool,
}

/// True for yes. Closing the window is a no.
pub fn ask(question: &Question) -> bool {
    type TaskDialog = unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut BOOL) -> HRESULT;
    let [title, text, yes, name] = [question.title, question.text, question.yes, "chad"].map(wide);
    let button = TASKDIALOG_BUTTON { nButtonID: IDOK, pszButtonText: yes.as_ptr() };
    let mut answer = 0;
    unsafe {
        let mut config: TASKDIALOGCONFIG = std::mem::zeroed();
        config.cbSize = size_of::<TASKDIALOGCONFIG>() as u32;
        config.hInstance = GetModuleHandleW(null());
        config.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT;
        config.dwCommonButtons = if question.cancel { TDCBF_CANCEL_BUTTON } else { 0 };
        config.pszWindowTitle = name.as_ptr();
        // the first icon in the exe
        config.Anonymous1.pszMainIcon = 1 as _;
        config.pszMainInstruction = title.as_ptr();
        config.pszContent = text.as_ptr();
        config.cButtons = 1;
        config.pButtons = &button;
        config.nDefaultButton = IDOK;

        // loaded only when there is something to ask, the panel never needs it
        let dialog = GetProcAddress(LoadLibraryW(wide("comctl32.dll").as_ptr()), c"TaskDialogIndirect".as_ptr() as _);
        let shown = dialog.is_some_and(|f| std::mem::transmute::<_, TaskDialog>(f)(&config, &mut answer, null_mut(), null_mut()) == 0);
        if !shown {
            let all = wide(&format!("{}\n\n{}", question.title, question.text));
            answer = MessageBoxW(null_mut(), all.as_ptr(), name.as_ptr(), MB_SETFOREGROUND | if question.cancel { MB_OKCANCEL } else { MB_OK });
        }
    }
    answer == IDOK
}
