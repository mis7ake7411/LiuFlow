use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    path::Path,
    ptr::null,
    sync::OnceLock,
};

use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::COLOR_WINDOW,
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        BS_PUSHBUTTON, CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow,
        ES_AUTOHSCROLL, GWLP_USERDATA, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
        IDC_ARROW, LB_ADDSTRING, LB_ERR, LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL,
        LBN_SELCHANGE, LBS_NOTIFY, LoadCursorW, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONWARNING, MB_OK,
        MB_YESNO, MessageBoxW, RegisterClassW, SW_SHOWNORMAL, SendMessageW, SetWindowLongPtrW,
        SetWindowTextW, ShowWindow, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_NCCREATE, WM_NCDESTROY,
        WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
    },
};

use liuflow::core::custom_dictionary::{
    AddOutcome, CustomDictionary, MoveOutcome, RemoveOutcome, ReplaceOutcome,
};

use super::file_storage::FileSnapshot;
use super::input::own_edit::{self, EditorRegistration};

const CLASS_NAME: &[u16] = &[
    76, 105, 117, 70, 108, 111, 119, 67, 117, 115, 116, 111, 109, 68, 105, 99, 116, 105, 111, 110,
    97, 114, 121, 69, 100, 105, 116, 111, 114, 0,
];

const ID_LIST: usize = 4201;
const ID_CODE: usize = 4202;
const ID_CANDIDATE: usize = 4203;
const ID_ADD: usize = 4204;
const ID_MODIFY: usize = 4205;
const ID_DELETE: usize = 4206;
const ID_UP: usize = 4207;
const ID_DOWN: usize = 4208;
const ID_SAVE: usize = 4209;
const ID_CLOSE: usize = 4210;

thread_local! {
    static EDITOR_WINDOW: Cell<HWND> = const { Cell::new(0) };
    static EDITOR_STATE: RefCell<Option<Box<EditorState>>> = const { RefCell::new(None) };
    static PENDING_MESSAGE: RefCell<Option<PendingMessage>> = const { RefCell::new(None) };
}

static CLASS_REGISTERED: OnceLock<Result<(), u32>> = OnceLock::new();

#[derive(Clone)]
struct DictionaryRow {
    code: String,
    candidate_index: usize,
    candidate: String,
}

struct PendingMessage {
    window: HWND,
    message: String,
    title: String,
    icon: u32,
}

struct EditorState {
    window: HWND,
    instance: isize,
    list: HWND,
    code_edit: HWND,
    candidate_edit: HWND,
    own_edit_registration: Option<EditorRegistration>,
    snapshot: FileSnapshot,
    dictionary: CustomDictionary,
    saved_dictionary: CustomDictionary,
    rows: Vec<DictionaryRow>,
    on_saved: fn() -> Result<(), String>,
    pending_reload: Option<(fn() -> Result<(), String>, String)>,
    pending_close: bool,
    confirming_close: bool,
    create_error: Option<String>,
}

impl EditorState {
    fn is_dirty(&self) -> bool {
        self.dictionary != self.saved_dictionary
    }
}

/// 開啟單一 modeless 自訂字庫編輯器；重複呼叫只會將現有視窗帶到前景。
pub(super) fn open(
    owner: HWND,
    path: &Path,
    on_saved: fn() -> Result<(), String>,
) -> Result<(), String> {
    let existing = EDITOR_WINDOW.with(Cell::get);
    if existing != 0 {
        unsafe {
            ShowWindow(existing, SW_SHOWNORMAL);
            windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(existing);
        }
        return Ok(());
    }

    let snapshot = FileSnapshot::load(path)
        .map_err(|error| format!("無法讀取自訂字庫 {}：{error}", path.display()))?;
    let dictionary = match snapshot.original_bytes() {
        Some(bytes) => {
            let source = std::str::from_utf8(bytes).map_err(|error| {
                format!(
                    "無法編輯自訂字庫 {}：檔案不是有效的 UTF-8（{error}）。原檔未變更。",
                    path.display()
                )
            })?;
            CustomDictionary::parse(source).map_err(|error| {
                format!("無法編輯自訂字庫 {}：{error}。原檔未變更。", path.display())
            })?
        }
        None => CustomDictionary::default(),
    };

    let instance = unsafe { GetModuleHandleW(null()) };
    if instance == 0 {
        return Err(format!(
            "無法取得自訂字庫編輯器的程式執行個體（Windows 錯誤碼 {}）。",
            unsafe { GetLastError() }
        ));
    }
    register_class(instance)?;

    let saved_dictionary = dictionary.clone();
    let state = Box::new(EditorState {
        window: 0,
        instance,
        list: 0,
        code_edit: 0,
        candidate_edit: 0,
        own_edit_registration: None,
        snapshot,
        dictionary,
        saved_dictionary,
        rows: Vec::new(),
        on_saved,
        pending_reload: None,
        pending_close: false,
        confirming_close: false,
        create_error: None,
    });
    let state_ptr = EDITOR_STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        *slot = Some(state);
        slot.as_deref_mut().expect("state was just installed") as *mut EditorState
    });

    let title = wide("LiuFlow - 自訂字庫編輯器");
    let window = unsafe {
        CreateWindowExW(
            0,
            CLASS_NAME.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            160,
            120,
            760,
            480,
            owner,
            0,
            instance,
            state_ptr.cast::<c_void>(),
        )
    };
    if window == 0 {
        let create_error = EDITOR_STATE.with(|slot| {
            slot.borrow()
                .as_ref()
                .and_then(|state| state.create_error.clone())
        });
        EDITOR_STATE.with(|slot| {
            slot.borrow_mut().take();
        });
        return Err(create_error.unwrap_or_else(|| {
            format!(
                "無法建立自訂字庫編輯器視窗（Windows 錯誤碼 {}）。",
                unsafe { GetLastError() }
            )
        }));
    }

    let create_error = EDITOR_STATE.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|state| state.create_error.clone())
    });
    if let Some(error) = create_error {
        unsafe { DestroyWindow(window) };
        EDITOR_STATE.with(|slot| {
            slot.borrow_mut().take();
        });
        return Err(error);
    }

    EDITOR_WINDOW.with(|active| active.set(window));
    unsafe {
        ShowWindow(window, SW_SHOWNORMAL);
        windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(window);
    }
    Ok(())
}

/// 嘗試關閉編輯器；若使用者取消放棄未儲存內容則回傳 `false`。
pub(super) fn close() -> bool {
    let window = EDITOR_WINDOW.with(Cell::get);
    if window == 0 {
        return true;
    }

    unsafe {
        SendMessageW(window, WM_CLOSE, 0, 0);
    }
    EDITOR_WINDOW.with(|active| active.get() == 0)
}

fn register_class(instance: isize) -> Result<(), String> {
    CLASS_REGISTERED
        .get_or_init(|| unsafe {
            let class = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(editor_window_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: 0,
                hCursor: LoadCursorW(0, IDC_ARROW),
                hbrBackground: (COLOR_WINDOW + 1) as _,
                lpszMenuName: null(),
                lpszClassName: CLASS_NAME.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                Err(GetLastError())
            } else {
                Ok(())
            }
        })
        .map_err(|error| format!("無法註冊自訂字庫編輯器視窗類別（Windows 錯誤碼 {error}）。"))
}

unsafe extern "system" fn editor_window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let state_ptr = unsafe {
            let create = &*(lparam as *const CREATESTRUCTW);
            create.lpCreateParams.cast::<EditorState>()
        };
        if state_ptr.is_null() {
            return 0;
        }
        unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, state_ptr as isize);
            (*state_ptr).window = window;
        }
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }

    let state_ptr = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut EditorState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }

    match message {
        WM_CREATE => {
            let state = unsafe { &mut *state_ptr };
            if create_controls(state).is_err() {
                return -1;
            }
            if let Err(error) = rebuild_list(state, None) {
                state.create_error = Some(error);
                return -1;
            }
            update_title(state);
            0
        }
        WM_COMMAND => {
            let id = wparam & 0xffff;
            let notification = (wparam >> 16) & 0xffff;
            let is_selection_change = id == ID_LIST && notification == LBN_SELCHANGE as usize;
            let is_button_click = notification == 0
                && matches!(
                    id,
                    ID_ADD | ID_MODIFY | ID_DELETE | ID_UP | ID_DOWN | ID_SAVE | ID_CLOSE
                );
            if !is_selection_change && !is_button_click {
                return 0;
            }

            let (pending_reload, pending_close) = {
                let state = unsafe { &mut *state_ptr };
                handle_command(state, wparam);
                (
                    state.pending_reload.take(),
                    std::mem::take(&mut state.pending_close),
                )
            };
            if pending_close {
                unsafe { SendMessageW(window, WM_CLOSE, 0, 0) };
                return 0;
            }
            if let Some((callback, path)) = pending_reload {
                if let Err(error) = callback() {
                    show_message_now(
                        window,
                        &format!(
                            "檔案已儲存至：{path}\n但 LiuFlow 即時載入失敗：\n{error}\n編輯器仍保持開啟。"
                        ),
                        "即時載入失敗",
                        MB_ICONERROR,
                    );
                }
            }
            if let Some(message) = PENDING_MESSAGE.with(|slot| slot.borrow_mut().take()) {
                show_message_now(
                    message.window,
                    &message.message,
                    &message.title,
                    message.icon,
                );
            }
            0
        }
        WM_CLOSE => {
            let (dirty, confirming) = unsafe {
                let state = &*state_ptr;
                (state.is_dirty(), state.confirming_close)
            };
            if confirming {
                return 0;
            }
            if !dirty {
                unsafe { DestroyWindow(window) };
                return 0;
            }

            unsafe { (*state_ptr).confirming_close = true };
            let discard = confirm_discard(window);
            unsafe { (*state_ptr).confirming_close = false };
            if discard {
                unsafe { DestroyWindow(window) };
            }
            0
        }
        WM_NCDESTROY => {
            unsafe {
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                (*state_ptr).window = 0;
            };
            let registration = unsafe { (*state_ptr).own_edit_registration.take() };
            drop(registration);
            EDITOR_WINDOW.with(|active| {
                if active.get() == window {
                    active.set(0);
                }
            });
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

fn create_controls(state: &mut EditorState) -> Result<(), ()> {
    let parent = state.window;
    let instance = state.instance;
    let list = create_control(
        instance,
        parent,
        "LISTBOX",
        "",
        WS_CHILD | WS_VISIBLE | WS_BORDER | WS_VSCROLL | WS_TABSTOP | LBS_NOTIFY as u32,
        18,
        42,
        390,
        360,
        ID_LIST,
    );
    let code_label = create_control(
        instance,
        parent,
        "STATIC",
        "字碼",
        WS_CHILD | WS_VISIBLE,
        430,
        42,
        260,
        20,
        0,
    );
    let code_edit = create_control(
        instance,
        parent,
        "EDIT",
        "",
        WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        430,
        64,
        260,
        28,
        ID_CODE,
    );
    let candidate_label = create_control(
        instance,
        parent,
        "STATIC",
        "候選",
        WS_CHILD | WS_VISIBLE,
        430,
        108,
        260,
        20,
        0,
    );
    let candidate_edit = create_control(
        instance,
        parent,
        "EDIT",
        "",
        WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        430,
        130,
        260,
        28,
        ID_CANDIDATE,
    );
    let add_button = create_control(
        instance,
        parent,
        "BUTTON",
        "新增",
        button_style(),
        430,
        184,
        120,
        34,
        ID_ADD,
    );
    let modify_button = create_control(
        instance,
        parent,
        "BUTTON",
        "修改",
        button_style(),
        570,
        184,
        120,
        34,
        ID_MODIFY,
    );
    let delete_button = create_control(
        instance,
        parent,
        "BUTTON",
        "刪除",
        button_style(),
        430,
        230,
        120,
        34,
        ID_DELETE,
    );
    let up_button = create_control(
        instance,
        parent,
        "BUTTON",
        "上移",
        button_style(),
        570,
        230,
        120,
        34,
        ID_UP,
    );
    let down_button = create_control(
        instance,
        parent,
        "BUTTON",
        "下移",
        button_style(),
        430,
        276,
        120,
        34,
        ID_DOWN,
    );
    let save_button = create_control(
        instance,
        parent,
        "BUTTON",
        "儲存",
        button_style(),
        430,
        350,
        120,
        34,
        ID_SAVE,
    );
    let close_button = create_control(
        instance,
        parent,
        "BUTTON",
        "關閉",
        button_style(),
        570,
        350,
        120,
        34,
        ID_CLOSE,
    );

    if [
        list,
        code_label,
        code_edit,
        candidate_label,
        candidate_edit,
        add_button,
        modify_button,
        delete_button,
        up_button,
        down_button,
        save_button,
        close_button,
    ]
    .contains(&0)
    {
        state.create_error = Some("無法建立自訂字庫編輯器的控制項。".to_owned());
        return Err(());
    }

    state.list = list;
    state.code_edit = code_edit;
    state.candidate_edit = candidate_edit;
    state.own_edit_registration = match own_edit::register_editor(parent, candidate_edit) {
        Ok(registration) => Some(registration),
        Err(_) => {
            state.create_error = Some("候選欄位無法啟用 LiuFlow 中文輸入。".to_owned());
            return Err(());
        }
    };
    Ok(())
}

fn button_style() -> u32 {
    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32
}

fn create_control(
    instance: isize,
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    id: usize,
) -> HWND {
    let class = wide(class);
    let text = wide(text);
    unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            text.as_ptr(),
            style,
            x,
            y,
            width,
            height,
            parent,
            id as _,
            instance,
            null(),
        )
    }
}

fn handle_command(state: &mut EditorState, wparam: WPARAM) {
    let id = wparam & 0xffff;
    let notification = (wparam >> 16) & 0xffff;
    if id == ID_LIST && notification == LBN_SELCHANGE as usize {
        if let Some(index) = selected_index(state) {
            populate_edits(state, index);
        }
        return;
    }
    if notification != 0 {
        return;
    }

    match id {
        ID_ADD => add_row(state),
        ID_MODIFY => modify_row(state),
        ID_DELETE => delete_row(state),
        ID_UP => move_selected(state, true),
        ID_DOWN => move_selected(state, false),
        ID_SAVE => save(state),
        ID_CLOSE => state.pending_close = true,
        _ => {}
    }
}

fn add_row(state: &mut EditorState) {
    let (code, candidate) = match read_edits(state) {
        Ok(values) => values,
        Err(error) => {
            show_message(state.window, &error, "輸入內容錯誤", MB_ICONWARNING);
            return;
        }
    };
    match state.dictionary.add(&code, candidate.clone()) {
        Ok(AddOutcome::Added) => {
            update_title(state);
            let key = code.to_ascii_lowercase();
            let index = find_dictionary_row(&state.dictionary, &key, &candidate);
            if let Err(error) = rebuild_list(state, index) {
                show_message(state.window, &error, "清單更新失敗", MB_ICONERROR);
            }
        }
        Ok(AddOutcome::Duplicate) => show_message(
            state.window,
            "相同字碼下已經有這個候選，未新增資料。",
            "候選已存在",
            MB_ICONWARNING,
        ),
        Err(error) => show_message(
            state.window,
            &error.to_string(),
            "無法新增候選",
            MB_ICONWARNING,
        ),
    }
}

fn modify_row(state: &mut EditorState) {
    let Some(selected) = selected_row(state) else {
        show_message(
            state.window,
            "請先從清單選取要修改的候選。",
            "尚未選取候選",
            MB_ICONWARNING,
        );
        return;
    };
    let (new_code, candidate) = match read_edits(state) {
        Ok(values) => values,
        Err(error) => {
            show_message(state.window, &error, "輸入內容錯誤", MB_ICONWARNING);
            return;
        }
    };

    match state.dictionary.replace(
        &selected.code,
        selected.candidate_index,
        &new_code,
        candidate.clone(),
    ) {
        Ok(ReplaceOutcome::Replaced) => {
            let normalized_code = new_code.to_ascii_lowercase();
            update_title(state);
            let index = find_dictionary_row(&state.dictionary, &normalized_code, &candidate);
            if let Err(error) = rebuild_list(state, index) {
                show_message(state.window, &error, "清單更新失敗", MB_ICONERROR);
            }
        }
        Ok(ReplaceOutcome::Duplicate) => show_message(
            state.window,
            "相同字碼下已經有這個候選，原資料未變更。",
            "候選已存在",
            MB_ICONWARNING,
        ),
        Err(error) => show_message(
            state.window,
            &error.to_string(),
            "無法修改候選",
            MB_ICONWARNING,
        ),
    }
}

fn delete_row(state: &mut EditorState) {
    let Some(selected_index) = selected_index(state) else {
        show_message(
            state.window,
            "請先從清單選取要刪除的候選。",
            "尚未選取候選",
            MB_ICONWARNING,
        );
        return;
    };
    let selected = state.rows[selected_index].clone();
    match state
        .dictionary
        .remove(&selected.code, selected.candidate_index)
    {
        Ok(RemoveOutcome::Removed) => {
            update_title(state);
            let next = if state.dictionary.rows().next().is_some() {
                Some(selected_index.min(state.dictionary.rows().count().saturating_sub(1)))
            } else {
                None
            };
            if let Err(error) = rebuild_list(state, next) {
                show_message(state.window, &error, "清單更新失敗", MB_ICONERROR);
            }
        }
        Ok(RemoveOutcome::NotFound) => show_message(
            state.window,
            "找不到要刪除的候選，資料未變更。",
            "無法刪除候選",
            MB_ICONWARNING,
        ),
        Err(error) => show_message(
            state.window,
            &error.to_string(),
            "無法刪除候選",
            MB_ICONWARNING,
        ),
    }
}

fn move_selected(state: &mut EditorState, up: bool) {
    let Some(selected_index) = selected_index(state) else {
        show_message(
            state.window,
            "請先從清單選取要移動的候選。",
            "尚未選取候選",
            MB_ICONWARNING,
        );
        return;
    };
    let selected = state.rows[selected_index].clone();
    let result = if up {
        state
            .dictionary
            .move_up(&selected.code, selected.candidate_index)
    } else {
        state
            .dictionary
            .move_down(&selected.code, selected.candidate_index)
    };
    match result {
        Ok(MoveOutcome::Moved) => {
            let candidate_index = if up {
                selected.candidate_index.saturating_sub(1)
            } else {
                selected.candidate_index + 1
            };
            update_title(state);
            let index = find_row_by_position(state, &selected.code, candidate_index);
            if let Err(error) = rebuild_list(state, index) {
                show_message(state.window, &error, "清單更新失敗", MB_ICONERROR);
            }
        }
        Ok(MoveOutcome::AtBoundary) => show_message(
            state.window,
            if up {
                "這個候選已經在該字碼的第一位。"
            } else {
                "這個候選已經在該字碼的最後一位。"
            },
            "無法移動候選",
            MB_ICONWARNING,
        ),
        Ok(MoveOutcome::NotFound) => show_message(
            state.window,
            "找不到要移動的候選，資料未變更。",
            "無法移動候選",
            MB_ICONWARNING,
        ),
        Err(error) => show_message(
            state.window,
            &error.to_string(),
            "無法移動候選",
            MB_ICONWARNING,
        ),
    }
}

fn save(state: &mut EditorState) {
    let json = match state.dictionary.to_pretty_json() {
        Ok(json) => json,
        Err(error) => {
            show_message(
                state.window,
                &format!("無法產生自訂字庫 JSON：{error}"),
                "儲存失敗",
                MB_ICONERROR,
            );
            return;
        }
    };
    let bytes = json.into_bytes();
    if let Err(error) = state.snapshot.save(&bytes) {
        show_message(
            state.window,
            &format!(
                "自訂字庫尚未儲存，編輯內容仍保留。\n路徑：{}\n原因：{error}",
                state.snapshot.path().display()
            ),
            "儲存失敗",
            MB_ICONERROR,
        );
        return;
    }

    state.saved_dictionary = state.dictionary.clone();
    update_title(state);
    let path = state.snapshot.path().display().to_string();
    state.pending_reload = Some((state.on_saved, path));
}

fn confirm_discard(window: HWND) -> bool {
    let text = wide("自訂字庫有尚未儲存的變更。要放棄變更並關閉視窗嗎？");
    let title = wide("放棄未儲存的變更？");
    unsafe {
        MessageBoxW(
            window,
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == windows_sys::Win32::UI::WindowsAndMessaging::IDYES
    }
}

fn selected_index(state: &EditorState) -> Option<usize> {
    let selected = unsafe { SendMessageW(state.list, LB_GETCURSEL, 0, 0) };
    if selected == LB_ERR as LRESULT {
        None
    } else {
        usize::try_from(selected)
            .ok()
            .filter(|index| *index < state.rows.len())
    }
}

fn selected_row(state: &EditorState) -> Option<DictionaryRow> {
    selected_index(state).map(|index| state.rows[index].clone())
}

fn populate_edits(state: &EditorState, index: usize) {
    if let Some(row) = state.rows.get(index) {
        set_control_text(state.code_edit, &row.code);
        set_control_text(state.candidate_edit, &row.candidate);
    }
}

fn read_edits(state: &EditorState) -> Result<(String, String), String> {
    Ok((
        read_control_text(state.code_edit)?,
        read_control_text(state.candidate_edit)?,
    ))
}

fn read_control_text(control: HWND) -> Result<String, String> {
    let length = unsafe { GetWindowTextLengthW(control) };
    if length < 0 {
        return Err("無法讀取輸入欄位。".to_owned());
    }
    let mut buffer = vec![0u16; length as usize + 1];
    let read = unsafe { GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32) };
    if read < 0 {
        return Err("無法讀取輸入欄位。".to_owned());
    }
    String::from_utf16(&buffer[..read as usize])
        .map_err(|_| "輸入欄位包含無效的 Unicode 內容。".to_owned())
}

fn rebuild_list(state: &mut EditorState, selection: Option<usize>) -> Result<(), String> {
    unsafe {
        SendMessageW(state.list, LB_RESETCONTENT, 0, 0);
    }
    state.rows.clear();
    for (code, candidate_index, candidate) in state.dictionary.rows() {
        let row = DictionaryRow {
            code: code.to_owned(),
            candidate_index,
            candidate: candidate.to_owned(),
        };
        let display = wide(&format!("{}    {}", row.code, row.candidate));
        let added =
            unsafe { SendMessageW(state.list, LB_ADDSTRING, 0, display.as_ptr() as LPARAM) };
        if added == LB_ERR as LRESULT {
            return Err("無法將候選加入清單；目前編輯內容仍保留。".to_owned());
        }
        state.rows.push(row);
    }

    let selected = selection.filter(|index| *index < state.rows.len());
    if let Some(index) = selected {
        unsafe {
            SendMessageW(state.list, LB_SETCURSEL, index, 0);
        }
        populate_edits(state, index);
    } else {
        set_control_text(state.code_edit, "");
        set_control_text(state.candidate_edit, "");
    }
    Ok(())
}

fn find_dictionary_row(
    dictionary: &CustomDictionary,
    code: &str,
    candidate: &str,
) -> Option<usize> {
    dictionary
        .rows()
        .position(|(row_code, _, row_candidate)| row_code == code && row_candidate == candidate)
}

fn find_row_by_position(state: &EditorState, code: &str, candidate_index: usize) -> Option<usize> {
    state
        .rows
        .iter()
        .position(|row| row.code == code && row.candidate_index == candidate_index)
}

fn update_title(state: &EditorState) {
    let Some(file_name) = state.snapshot.path().file_name() else {
        return;
    };
    let file_name = file_name.to_string_lossy();
    let dirty_marker = if state.is_dirty() { " *" } else { "" };
    set_control_text(
        state.window,
        &format!("LiuFlow - 自訂字庫編輯器 - {file_name}{dirty_marker}"),
    );
}

fn set_control_text(control: HWND, text: &str) {
    let text = wide(text);
    unsafe { SetWindowTextW(control, text.as_ptr()) };
}

fn show_message(window: HWND, message: &str, title: &str, icon: u32) {
    let title = title.to_owned();
    PENDING_MESSAGE.with(|slot| {
        *slot.borrow_mut() = Some(PendingMessage {
            window,
            message: message.to_owned(),
            title,
            icon,
        });
    });
}

fn show_message_now(window: HWND, message: &str, title: &str, icon: u32) {
    let message = wide(message);
    let title = wide(title);
    unsafe {
        MessageBoxW(window, message.as_ptr(), title.as_ptr(), MB_OK | icon);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
