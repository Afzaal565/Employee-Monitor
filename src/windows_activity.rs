//! Windows desktop APIs. Never read a key code, scan code, characters, pointer
//! coordinates, window title, clipboard data, message content or screenshots.
//! Low-level callbacks only count the message category while an explicitly approved
//! foreground executable is selected. The event-data pointer is never dereferenced.
use anyhow::{bail, Result};
use std::{mem, path::Path, ptr, sync::{
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    mpsc, Arc,
}, thread::{self, JoinHandle}, time::Duration};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetTickCount,
        Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION}},
    UI::{Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::*},
};

static APPROVED_HWND: AtomicUsize = AtomicUsize::new(0);
static KEYS: AtomicU64 = AtomicU64::new(0);
static MOUSE: AtomicU64 = AtomicU64::new(0);

fn approved_foreground() -> bool {
    let target=APPROVED_HWND.load(Ordering::SeqCst);
    target != 0 && unsafe { GetForegroundWindow() as usize == target }
}
unsafe extern "system" fn keyboard(code:i32, msg:WPARAM, unused:LPARAM)->LRESULT {
    if code == HC_ACTION as i32 && matches!(msg as u32,WM_KEYDOWN|WM_SYSKEYDOWN) && approved_foreground() {
        KEYS.fetch_add(1,Ordering::Relaxed);
    }
    CallNextHookEx(ptr::null_mut(),code,msg,unused)
}
unsafe extern "system" fn mouse(code:i32, msg:WPARAM, unused:LPARAM)->LRESULT {
    if code == HC_ACTION as i32 && matches!(msg as u32,WM_LBUTTONDOWN|WM_RBUTTONDOWN|WM_MBUTTONDOWN|WM_XBUTTONDOWN|WM_MOUSEWHEEL|WM_MOUSEHWHEEL) && approved_foreground() {
        MOUSE.fetch_add(1,Ordering::Relaxed);
    }
    CallNextHookEx(ptr::null_mut(),code,msg,unused)
}
pub struct Collector {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl Collector {
    pub fn new(input_enabled:bool)->Result<Self> {
        let stop=Arc::new(AtomicBool::new(false));
        let mut collector=Self{stop:stop.clone(),worker:None};
        if !input_enabled {return Ok(collector)}
        let (tx,rx)=mpsc::sync_channel(1);
        collector.worker=Some(thread::spawn(move || unsafe {
            let module=GetModuleHandleW(ptr::null());
            let kh=SetWindowsHookExW(WH_KEYBOARD_LL,Some(keyboard),module,0);
            let mh=SetWindowsHookExW(WH_MOUSE_LL,Some(mouse),module,0);
            if kh.is_null() || mh.is_null() {
                if !kh.is_null(){UnhookWindowsHookEx(kh);}
                if !mh.is_null(){UnhookWindowsHookEx(mh);}
                let _=tx.send(false);
                return;
            }
            let _=tx.send(true);
            let mut message:MSG=mem::zeroed();
            while !stop.load(Ordering::Acquire) {
                while PeekMessageW(&mut message,ptr::null_mut(),0,0,PM_REMOVE)!=0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                thread::sleep(Duration::from_millis(10));
            }
            UnhookWindowsHookEx(kh);
            UnhookWindowsHookEx(mh);
        }));
        if !rx.recv().unwrap_or(false) {bail!("Windows aggregate input counting unavailable; monitoring not started");}
        Ok(collector)
    }
    pub fn disable(&self){
        APPROVED_HWND.store(0,Ordering::SeqCst);
        self.drain();
    }
    pub fn foreground(&self, allowed:&[String])->Option<String>{
        let hwnd=unsafe{GetForegroundWindow()};
        let app=basename(hwnd).filter(|name|allowed.iter().any(|a|a==name));
        APPROVED_HWND.store(if app.is_some(){hwnd as usize}else{0},Ordering::SeqCst);
        app
    }
    pub fn drain(&self)->(u64,u64){
        (KEYS.swap(0,Ordering::Relaxed),MOUSE.swap(0,Ordering::Relaxed))
    }
    pub fn idle_seconds(&self)->Result<u64>{
        let mut info=LASTINPUTINFO{cbSize:mem::size_of::<LASTINPUTINFO>() as u32,dwTime:0};
        if unsafe{GetLastInputInfo(&mut info)}==0{bail!("Windows idle API unavailable");}
        Ok(unsafe{GetTickCount()}.wrapping_sub(info.dwTime) as u64/1000)
    }
}
impl Drop for Collector{
    fn drop(&mut self){
        self.disable();
        self.stop.store(true,Ordering::Release);
        if let Some(worker)=self.worker.take(){let _=worker.join();}
    }
}
fn basename(hwnd:HWND)->Option<String>{
    if hwnd.is_null(){return None;}
    unsafe{
        let mut pid=0;
        GetWindowThreadProcessId(hwnd,&mut pid);
        if pid==0{return None;}
        let process=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);
        if process.is_null(){return None;}
        let mut buffer=vec![0u16;32768];
        let mut length=buffer.len() as u32;
        let result=QueryFullProcessImageNameW(process,0,buffer.as_mut_ptr(),&mut length);
        CloseHandle(process);
        if result==0{return None;}
        let path=String::from_utf16_lossy(&buffer[..length as usize]);
        Path::new(&path).file_name().and_then(|p|p.to_str()).map(str::to_ascii_lowercase)
    }
}
