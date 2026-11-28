//! Edge WebView2 without Microsoft's prebuilt loader.
//!
//! The WebView2 runtime is part of Windows 11 (like Edge), so HotDock does not ship it. What
//! apps usually link to find and start it is Microsoft's small loader, which only comes
//! prebuilt; HotDock builds everything from source, so this module does the loader's job:
//! it reads where the runtime is installed from the registry, loads the runtime's own client
//! DLL and asks it for an environment. The registry key, the client DLL's place and its
//! entry point are the ones the official loader uses, as documented by the open source
//! reimplementations of it (OpenWebView2Loader and its Go and Rust ports).
//!
//! It also declares the few WebView2 COM interfaces the settings window needs. The method
//! order of each comes from Microsoft's WebView2 SDK (WebView2.idl); an interface we only
//! call stops after the last method we use, which is enough to call it.

#![allow(non_snake_case, non_camel_case_types, clippy::too_many_arguments)]

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use windows::core::{implement, interface, Error, IUnknown, IUnknown_Vtbl, Interface, Result, BOOL, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_FAIL, ERROR_FILE_NOT_FOUND, HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::HCURSOR;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY};

use crate::wide;

/// A colour as WebView2 takes it: alpha, red, green, blue.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Colour {
    pub a: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// Which requests the resource filter catches: all of them.
pub const RESOURCE_CONTEXT_ALL: i32 = 0;

// ---------------------------------------------------------------- interfaces we call

#[interface("b96d755e-0319-4e92-a296-23436f46a1fc")]
pub unsafe trait ICoreWebView2Environment: IUnknown {
    pub fn CreateCoreWebView2Controller(&self, parent: HWND, handler: *mut c_void) -> HRESULT;
    pub fn CreateWebResourceResponse(&self, content: *mut c_void, status: i32, reason: PCWSTR, headers: PCWSTR, response: *mut *mut c_void) -> HRESULT;
    pub fn BrowserVersionString(&self, version: *mut PWSTR) -> HRESULT;
    pub fn NewBrowserVersionAvailable(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveNewBrowserVersionAvailable(&self, token: i64) -> HRESULT;
}

#[interface("41f3632b-5ef4-404f-ad82-2d606c5a9a21")]
pub unsafe trait ICoreWebView2Environment2: ICoreWebView2Environment {
    pub fn CreateWebResourceRequest(&self, uri: PCWSTR, method: PCWSTR, content: *mut c_void, headers: PCWSTR, request: *mut *mut c_void) -> HRESULT;
}

/// The environment that can put a WebView into a composition visual ("visual hosting"),
/// which is how the settings window gets its rounded corners.
#[interface("80a22ae3-be7c-4ce2-afe1-5a50056cdeeb")]
pub unsafe trait ICoreWebView2Environment3: ICoreWebView2Environment2 {
    pub fn CreateCoreWebView2CompositionController(&self, parent: HWND, handler: *mut c_void) -> HRESULT;
}

/// A WebView drawn into a visual: we pass it the mouse ourselves and show its cursor.
#[interface("3df9b733-b9ae-4a15-86b4-eb9ee9826469")]
pub unsafe trait ICoreWebView2CompositionController: IUnknown {
    pub fn RootVisualTarget(&self, target: *mut *mut c_void) -> HRESULT;
    pub fn SetRootVisualTarget(&self, target: *mut c_void) -> HRESULT;
    pub fn SendMouseInput(&self, kind: i32, keys: i32, data: u32, point: POINT) -> HRESULT;
    pub fn SendPointerInput(&self, kind: i32, info: *mut c_void) -> HRESULT;
    pub fn Cursor(&self, cursor: *mut HCURSOR) -> HRESULT;
}

#[interface("4d00c0d1-9434-4eb6-8078-8697a560334f")]
pub unsafe trait ICoreWebView2Controller: IUnknown {
    pub fn IsVisible(&self, visible: *mut BOOL) -> HRESULT;
    pub fn SetIsVisible(&self, visible: BOOL) -> HRESULT;
    pub fn Bounds(&self, bounds: *mut RECT) -> HRESULT;
    pub fn SetBounds(&self, bounds: RECT) -> HRESULT;
    pub fn ZoomFactor(&self, zoom: *mut f64) -> HRESULT;
    pub fn SetZoomFactor(&self, zoom: f64) -> HRESULT;
    pub fn ZoomFactorChanged(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveZoomFactorChanged(&self, token: i64) -> HRESULT;
    pub fn SetBoundsAndZoomFactor(&self, bounds: RECT, zoom: f64) -> HRESULT;
    pub fn MoveFocus(&self, reason: i32) -> HRESULT;
    pub fn MoveFocusRequested(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveMoveFocusRequested(&self, token: i64) -> HRESULT;
    pub fn GotFocus(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveGotFocus(&self, token: i64) -> HRESULT;
    pub fn LostFocus(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveLostFocus(&self, token: i64) -> HRESULT;
    pub fn AcceleratorKeyPressed(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveAcceleratorKeyPressed(&self, token: i64) -> HRESULT;
    pub fn ParentWindow(&self, parent: *mut HWND) -> HRESULT;
    pub fn SetParentWindow(&self, parent: HWND) -> HRESULT;
    pub fn NotifyParentWindowPositionChanged(&self) -> HRESULT;
    pub fn Close(&self) -> HRESULT;
    pub fn CoreWebView2(&self, webview: *mut *mut c_void) -> HRESULT;
}

#[interface("c979903e-d4ca-4228-92eb-47ee3fa96eab")]
pub unsafe trait ICoreWebView2Controller2: ICoreWebView2Controller {
    pub fn DefaultBackgroundColor(&self, colour: *mut Colour) -> HRESULT;
    pub fn SetDefaultBackgroundColor(&self, colour: Colour) -> HRESULT;
}

#[interface("76eceacb-0462-4d94-ac83-423a6793775e")]
pub unsafe trait ICoreWebView2: IUnknown {
    pub fn Settings(&self, settings: *mut *mut c_void) -> HRESULT;
    pub fn Source(&self, uri: *mut PWSTR) -> HRESULT;
    pub fn Navigate(&self, uri: PCWSTR) -> HRESULT;
    pub fn NavigateToString(&self, html: PCWSTR) -> HRESULT;
    pub fn NavigationStarting(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveNavigationStarting(&self, token: i64) -> HRESULT;
    pub fn ContentLoading(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveContentLoading(&self, token: i64) -> HRESULT;
    pub fn SourceChanged(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveSourceChanged(&self, token: i64) -> HRESULT;
    pub fn HistoryChanged(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveHistoryChanged(&self, token: i64) -> HRESULT;
    pub fn NavigationCompleted(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveNavigationCompleted(&self, token: i64) -> HRESULT;
    pub fn FrameNavigationStarting(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveFrameNavigationStarting(&self, token: i64) -> HRESULT;
    pub fn FrameNavigationCompleted(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveFrameNavigationCompleted(&self, token: i64) -> HRESULT;
    pub fn ScriptDialogOpening(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveScriptDialogOpening(&self, token: i64) -> HRESULT;
    pub fn PermissionRequested(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemovePermissionRequested(&self, token: i64) -> HRESULT;
    pub fn ProcessFailed(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveProcessFailed(&self, token: i64) -> HRESULT;
    pub fn AddScriptToExecuteOnDocumentCreated(&self, script: PCWSTR, handler: *mut c_void) -> HRESULT;
    pub fn RemoveScriptToExecuteOnDocumentCreated(&self, id: PCWSTR) -> HRESULT;
    pub fn ExecuteScript(&self, script: PCWSTR, handler: *mut c_void) -> HRESULT;
    pub fn CapturePreview(&self, format: i32, stream: *mut c_void, handler: *mut c_void) -> HRESULT;
    pub fn Reload(&self) -> HRESULT;
    pub fn PostWebMessageAsJson(&self, json: PCWSTR) -> HRESULT;
    pub fn PostWebMessageAsString(&self, text: PCWSTR) -> HRESULT;
    pub fn WebMessageReceived(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveWebMessageReceived(&self, token: i64) -> HRESULT;
    pub fn CallDevToolsProtocolMethod(&self, method: PCWSTR, parameters: PCWSTR, handler: *mut c_void) -> HRESULT;
    pub fn BrowserProcessId(&self, id: *mut u32) -> HRESULT;
    pub fn CanGoBack(&self, can: *mut BOOL) -> HRESULT;
    pub fn CanGoForward(&self, can: *mut BOOL) -> HRESULT;
    pub fn GoBack(&self) -> HRESULT;
    pub fn GoForward(&self) -> HRESULT;
    pub fn GetDevToolsProtocolEventReceiver(&self, event: PCWSTR, receiver: *mut *mut c_void) -> HRESULT;
    pub fn Stop(&self) -> HRESULT;
    pub fn NewWindowRequested(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveNewWindowRequested(&self, token: i64) -> HRESULT;
    pub fn DocumentTitleChanged(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveDocumentTitleChanged(&self, token: i64) -> HRESULT;
    pub fn DocumentTitle(&self, title: *mut PWSTR) -> HRESULT;
    pub fn AddHostObjectToScript(&self, name: PCWSTR, object: *mut c_void) -> HRESULT;
    pub fn RemoveHostObjectFromScript(&self, name: PCWSTR) -> HRESULT;
    pub fn OpenDevToolsWindow(&self) -> HRESULT;
    pub fn ContainsFullScreenElementChanged(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveContainsFullScreenElementChanged(&self, token: i64) -> HRESULT;
    pub fn ContainsFullScreenElement(&self, contains: *mut BOOL) -> HRESULT;
    pub fn WebResourceRequested(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn RemoveWebResourceRequested(&self, token: i64) -> HRESULT;
    pub fn AddWebResourceRequestedFilter(&self, uri: PCWSTR, context: i32) -> HRESULT;
}

#[interface("e562e4f0-d7fa-43ac-8d71-c05150499f00")]
pub unsafe trait ICoreWebView2Settings: IUnknown {
    pub fn IsScriptEnabled(&self, enabled: *mut BOOL) -> HRESULT;
    pub fn SetIsScriptEnabled(&self, enabled: BOOL) -> HRESULT;
    pub fn IsWebMessageEnabled(&self, enabled: *mut BOOL) -> HRESULT;
    pub fn SetIsWebMessageEnabled(&self, enabled: BOOL) -> HRESULT;
    pub fn AreDefaultScriptDialogsEnabled(&self, enabled: *mut BOOL) -> HRESULT;
    pub fn SetAreDefaultScriptDialogsEnabled(&self, enabled: BOOL) -> HRESULT;
    pub fn IsStatusBarEnabled(&self, enabled: *mut BOOL) -> HRESULT;
    pub fn SetIsStatusBarEnabled(&self, enabled: BOOL) -> HRESULT;
    pub fn AreDevToolsEnabled(&self, enabled: *mut BOOL) -> HRESULT;
    pub fn SetAreDevToolsEnabled(&self, enabled: BOOL) -> HRESULT;
    pub fn AreDefaultContextMenusEnabled(&self, enabled: *mut BOOL) -> HRESULT;
    pub fn SetAreDefaultContextMenusEnabled(&self, enabled: BOOL) -> HRESULT;
    pub fn AreHostObjectsAllowed(&self, allowed: *mut BOOL) -> HRESULT;
    pub fn SetAreHostObjectsAllowed(&self, allowed: BOOL) -> HRESULT;
    pub fn IsZoomControlEnabled(&self, enabled: *mut BOOL) -> HRESULT;
    pub fn SetIsZoomControlEnabled(&self, enabled: BOOL) -> HRESULT;
}

#[interface("0f99a40c-e962-4207-9e92-e3d542eff849")]
pub unsafe trait ICoreWebView2WebMessageReceivedEventArgs: IUnknown {
    pub fn Source(&self, uri: *mut PWSTR) -> HRESULT;
    pub fn WebMessageAsJson(&self, json: *mut PWSTR) -> HRESULT;
    pub fn TryGetWebMessageAsString(&self, text: *mut PWSTR) -> HRESULT;
}

#[interface("453e667f-12c7-49d4-be6d-ddbe7956f57a")]
pub unsafe trait ICoreWebView2WebResourceRequestedEventArgs: IUnknown {
    pub fn Request(&self, request: *mut *mut c_void) -> HRESULT;
    pub fn Response(&self, response: *mut *mut c_void) -> HRESULT;
    pub fn SetResponse(&self, response: *mut c_void) -> HRESULT;
}

#[interface("97055cd4-512c-4264-8b5f-e3f446cea6a5")]
pub unsafe trait ICoreWebView2WebResourceRequest: IUnknown {
    pub fn Uri(&self, uri: *mut PWSTR) -> HRESULT;
}

// ---------------------------------------------------------------- handlers we implement

#[interface("4e8a3389-c9d8-4bd2-b6b5-124fee6cc14d")]
pub unsafe trait ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler: IUnknown {
    pub fn Invoke(&self, result: HRESULT, environment: *mut c_void) -> HRESULT;
}

#[interface("6c4819f3-c9b7-4260-8127-c9f5bde7f68c")]
pub unsafe trait ICoreWebView2CreateCoreWebView2ControllerCompletedHandler: IUnknown {
    pub fn Invoke(&self, result: HRESULT, controller: *mut c_void) -> HRESULT;
}

#[interface("02fab84b-1428-4fb7-ad45-1b2e64736184")]
pub unsafe trait ICoreWebView2CreateCoreWebView2CompositionControllerCompletedHandler: IUnknown {
    pub fn Invoke(&self, result: HRESULT, controller: *mut c_void) -> HRESULT;
}

#[interface("57213f19-00e6-49fa-8e07-898ea01ecbd2")]
pub unsafe trait ICoreWebView2WebMessageReceivedEventHandler: IUnknown {
    pub fn Invoke(&self, sender: *mut c_void, args: *mut c_void) -> HRESULT;
}

#[interface("ab00b74c-15f1-4646-80e8-e76341d25d71")]
pub unsafe trait ICoreWebView2WebResourceRequestedEventHandler: IUnknown {
    pub fn Invoke(&self, sender: *mut c_void, args: *mut c_void) -> HRESULT;
}

type Reply<T> = Box<dyn Fn(Result<T>)>;

#[implement(ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler)]
struct EnvironmentReady(Reply<ICoreWebView2Environment>);

impl ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler_Impl for EnvironmentReady_Impl {
    unsafe fn Invoke(&self, result: HRESULT, environment: *mut c_void) -> HRESULT {
        (self.0)(result.ok().and_then(|_| unsafe { borrowed::<ICoreWebView2Environment>(&environment) }));
        HRESULT(0)
    }
}

#[implement(ICoreWebView2CreateCoreWebView2ControllerCompletedHandler)]
struct ControllerReady(Reply<ICoreWebView2Controller>);

impl ICoreWebView2CreateCoreWebView2ControllerCompletedHandler_Impl for ControllerReady_Impl {
    unsafe fn Invoke(&self, result: HRESULT, controller: *mut c_void) -> HRESULT {
        (self.0)(result.ok().and_then(|_| unsafe { borrowed::<ICoreWebView2Controller>(&controller) }));
        HRESULT(0)
    }
}

#[implement(ICoreWebView2CreateCoreWebView2CompositionControllerCompletedHandler)]
struct CompositionControllerReady(Reply<ICoreWebView2CompositionController>);

impl ICoreWebView2CreateCoreWebView2CompositionControllerCompletedHandler_Impl for CompositionControllerReady_Impl {
    unsafe fn Invoke(&self, result: HRESULT, controller: *mut c_void) -> HRESULT {
        (self.0)(result.ok().and_then(|_| unsafe { borrowed::<ICoreWebView2CompositionController>(&controller) }));
        HRESULT(0)
    }
}

#[implement(ICoreWebView2WebMessageReceivedEventHandler)]
struct MessageArrived(Box<dyn Fn(String)>);

impl ICoreWebView2WebMessageReceivedEventHandler_Impl for MessageArrived_Impl {
    unsafe fn Invoke(&self, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
        let Ok(args) = (unsafe { borrowed::<ICoreWebView2WebMessageReceivedEventArgs>(&args) }) else { return HRESULT(0) };
        let mut text = PWSTR::null();
        if unsafe { args.TryGetWebMessageAsString(&mut text) }.is_ok() {
            if let Some(message) = unsafe { take_string(text) } {
                (self.0)(message);
            }
        }
        HRESULT(0)
    }
}

/// Answers a request for one of our own pages. The closure gets the address and returns
/// the content and its type, or `None` for "not found".
#[implement(ICoreWebView2WebResourceRequestedEventHandler)]
struct ResourceAsked {
    environment: ICoreWebView2Environment,
    serve: Box<dyn Fn(&str) -> Option<(&'static [u8], &'static str)>>,
}

impl ICoreWebView2WebResourceRequestedEventHandler_Impl for ResourceAsked_Impl {
    unsafe fn Invoke(&self, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
        unsafe {
            let Ok(args) = borrowed::<ICoreWebView2WebResourceRequestedEventArgs>(&args) else { return HRESULT(0) };
            let mut request = std::ptr::null_mut();
            if args.Request(&mut request).is_err() || request.is_null() {
                return HRESULT(0);
            }
            // `Request` handed us a reference of our own.
            let request = ICoreWebView2WebResourceRequest::from_raw(request);
            let mut uri = PWSTR::null();
            let _ = request.Uri(&mut uri);
            let uri = take_string(uri).unwrap_or_default();
            let found = (self.serve)(&uri);
            let (content, status, reason, headers) = match found {
                Some((bytes, kind)) => (bytes, 200, "OK", format!("Content-Type: {kind}\r\nCache-Control: no-store")),
                None => (&b""[..], 404, "Not Found", "Content-Type: text/plain".to_string()),
            };
            let Some(stream) = windows::Win32::UI::Shell::SHCreateMemStream(Some(content)) else { return HRESULT(0) };
            let reason = wide(reason);
            let headers = wide(&headers);
            let mut response = std::ptr::null_mut();
            if self.environment.CreateWebResourceResponse(stream.as_raw(), status, PCWSTR(reason.as_ptr()), PCWSTR(headers.as_ptr()), &mut response).is_ok() && !response.is_null() {
                let response = IUnknown::from_raw(response);
                let _ = args.SetResponse(response.as_raw());
            }
        }
        HRESULT(0)
    }
}

/// An interface handed to us as a raw pointer we do not own: a counted reference of our own.
unsafe fn borrowed<T: Interface + Clone>(raw: &*mut c_void) -> Result<T> {
    unsafe { T::from_raw_borrowed(raw).cloned().ok_or_else(|| Error::from(E_FAIL)) }
}

/// A string WebView2 allocated for us: copied out and freed.
unsafe fn take_string(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let copy = unsafe { text.to_string().ok() };
    unsafe { CoTaskMemFree(Some(text.0 as *const c_void)) };
    copy
}

// ---------------------------------------------------------------- what the rest of HotDock uses

/// Starts a WebView2 environment whose data (cache, local storage) lives in `user_data`.
/// `done` runs later, on this thread, once the browser process is up.
pub fn create_environment(user_data: &Path, done: impl Fn(Result<ICoreWebView2Environment>) + 'static) -> Result<()> {
    let client = find_runtime()?;
    crate::log::info(&format!("WebView2 runtime: {}", client.display()));
    type Create = unsafe extern "system" fn(bool, i32, PCWSTR, *mut c_void, *mut c_void) -> HRESULT;
    unsafe {
        let module = LoadLibraryW(PCWSTR(wide(&client.to_string_lossy()).as_ptr()))?;
        let Some(entry) = GetProcAddress(module, windows::core::s!("CreateWebViewEnvironmentWithOptionsInternal")) else {
            return Err(Error::from_thread());
        };
        let create: Create = std::mem::transmute(entry);
        let handler: ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler = EnvironmentReady(Box::new(done)).into();
        let folder = wide(&user_data.to_string_lossy());
        // true: share a browser process already running for this folder. 0: the installed runtime.
        create(true, 0, PCWSTR(folder.as_ptr()), std::ptr::null_mut(), handler.as_raw()).ok()
    }
}

/// Puts a WebView into `parent`. `done` runs once it is there.
pub fn create_controller(environment: &ICoreWebView2Environment, parent: HWND, done: impl Fn(Result<ICoreWebView2Controller>) + 'static) -> Result<()> {
    let handler: ICoreWebView2CreateCoreWebView2ControllerCompletedHandler = ControllerReady(Box::new(done)).into();
    unsafe { environment.CreateCoreWebView2Controller(parent, handler.as_raw()).ok() }
}

/// Puts a WebView into a composition visual of `parent` (set with `SetRootVisualTarget`).
/// `done` runs once it is there.
pub fn create_composition_controller(environment: &ICoreWebView2Environment, parent: HWND, done: impl Fn(Result<ICoreWebView2CompositionController>) + 'static) -> Result<()> {
    let environment: ICoreWebView2Environment3 = environment.cast()?;
    let handler: ICoreWebView2CreateCoreWebView2CompositionControllerCompletedHandler = CompositionControllerReady(Box::new(done)).into();
    unsafe { environment.CreateCoreWebView2CompositionController(parent, handler.as_raw()).ok() }
}

/// What kind of mouse event `SendMouseInput` passes on: the same numbers as the window
/// messages, except leaving.
pub const MOUSE_LEAVE: i32 = 0x2A3;

/// Calls `arrived` with every string the page sends with `chrome.webview.postMessage`.
pub fn on_message(webview: &ICoreWebView2, arrived: impl Fn(String) + 'static) -> Result<()> {
    let handler: ICoreWebView2WebMessageReceivedEventHandler = MessageArrived(Box::new(arrived)).into();
    let mut token = 0i64;
    unsafe { webview.WebMessageReceived(handler.as_raw(), &mut token).ok() }
}

/// Serves every request that starts with `prefix` from memory, through `serve`.
pub fn serve(environment: &ICoreWebView2Environment, webview: &ICoreWebView2, prefix: &str, serve: impl Fn(&str) -> Option<(&'static [u8], &'static str)> + 'static) -> Result<()> {
    let handler: ICoreWebView2WebResourceRequestedEventHandler = ResourceAsked { environment: environment.clone(), serve: Box::new(serve) }.into();
    let filter = wide(&format!("{prefix}*"));
    let mut token = 0i64;
    unsafe {
        webview.AddWebResourceRequestedFilter(PCWSTR(filter.as_ptr()), RESOURCE_CONTEXT_ALL).ok()?;
        webview.WebResourceRequested(handler.as_raw(), &mut token).ok()
    }
}

/// The WebView of a controller.
pub fn webview_of(controller: &ICoreWebView2Controller) -> Result<ICoreWebView2> {
    let mut raw = std::ptr::null_mut();
    unsafe {
        controller.CoreWebView2(&mut raw).ok()?;
        if raw.is_null() {
            return Err(Error::from(E_FAIL));
        }
        Ok(ICoreWebView2::from_raw(raw))
    }
}

/// The settings object of a WebView.
pub fn settings_of(webview: &ICoreWebView2) -> Result<ICoreWebView2Settings> {
    let mut raw = std::ptr::null_mut();
    unsafe {
        webview.Settings(&mut raw).ok()?;
        if raw.is_null() {
            return Err(Error::from(E_FAIL));
        }
        Ok(ICoreWebView2Settings::from_raw(raw))
    }
}

/// Sends a JSON message to the page (it arrives as `chrome.webview` "message" events).
pub fn post(webview: &ICoreWebView2, json: &str) {
    let text = wide(json);
    unsafe {
        let _ = webview.PostWebMessageAsJson(PCWSTR(text.as_ptr()));
    }
}

/// Whether the WebView2 runtime is installed (Windows 11 has it; Windows 10 usually too).
pub fn available() -> bool {
    find_runtime().is_ok()
}

/// The runtime's client DLL: `<runtime folder>\EBWebView\x64\EmbeddedBrowserWebView.dll`,
/// where the folder (named after its version) is what Edge's updater recorded for the
/// stable WebView2 runtime, or else for a beta, dev or canary one; per user first, then
/// for the whole machine.
fn find_runtime() -> Result<PathBuf> {
    const CHANNELS: [&str; 4] = [
        "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        "{2CD8A007-E189-409D-A2C8-9AF4EF3C72AA}",
        "{0D50BFEC-CD6A-4F9A-964C-C7416E3ACB10}",
        "{65C35B14-6C1D-4122-AC46-7148CC9D6497}",
    ];
    for channel in CHANNELS {
        let key = format!("Software\\Microsoft\\EdgeUpdate\\ClientState\\{channel}");
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            let Some(folder) = registry_text(root, &key, "EBWebView") else { continue };
            let folder = PathBuf::from(folder);
            let new_enough = folder
                .file_name()
                .and_then(|name| version(&name.to_string_lossy()))
                .is_some_and(|found| found >= [86, 0, 616, 0]);
            let client = folder.join("EBWebView").join("x64").join("EmbeddedBrowserWebView.dll");
            if new_enough && client.exists() {
                return Ok(client);
            }
        }
    }
    Err(ERROR_FILE_NOT_FOUND.to_hresult().into())
}

fn version(text: &str) -> Option<[u16; 4]> {
    let mut parts = text.split('.').map(str::parse::<u16>);
    Some([parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?])
}

/// A text value from the 32-bit view of the registry (where Edge's updater writes).
fn registry_text(root: HKEY, key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut buffer = vec![0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    let flags = RRF_RT_REG_SZ | RRF_SUBKEY_WOW6432KEY;
    let result = unsafe {
        RegGetValueW(root, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), flags, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size))
    };
    if result.is_err() {
        return None;
    }
    let length = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buffer[..length.min(buffer.len())]).trim_end_matches('\0').to_string())
}
