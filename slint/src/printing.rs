//! Prints a page: Windows asks which printer, and gets the sheets of the PDF export as pictures.

use std::ffi::c_void;

use notes_render::pdf::Sheets;
use windows::Win32::Foundation::{GlobalFree, HWND};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteDC, GetDeviceCaps, HDC, LOGPIXELSX,
    PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH, SRCCOPY, StretchDIBits,
};
use windows::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows::Win32::UI::Controls::Dialogs::{
    PD_ALLPAGES, PD_NOSELECTION, PD_PAGENUMS, PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGW, PrintDlgW,
};
use windows::core::HSTRING;

/// More dots than this cost time and cannot be seen.
const FINEST: i32 = 300;

/// Asks and prints. Runs on a thread of its own, because the dialog waits for the user. `None`:
/// they changed their mind.
pub fn print(owner: usize, title: &str, pdf: Vec<u8>) -> Result<Option<String>, String> {
    let file = Sheets::open(pdf)?;
    let sheets = file.count().min(u16::MAX as usize) as u16;
    let mut ask = PRINTDLGW {
        lStructSize: size_of::<PRINTDLGW>() as u32,
        hwndOwner: HWND(owner as *mut c_void),
        Flags: PD_RETURNDC | PD_NOSELECTION | PD_ALLPAGES | PD_USEDEVMODECOPIESANDCOLLATE,
        nFromPage: 1,
        nToPage: sheets,
        nMinPage: 1,
        nMaxPage: sheets,
        nCopies: 1,
        ..Default::default()
    };
    // SAFETY: the structure is filled in and outlives the call.
    if !unsafe { PrintDlgW(&mut ask) }.as_bool() {
        return Ok(None);
    }
    let some = ask.Flags.contains(PD_PAGENUMS);
    let range = if some { ask.nFromPage.max(1)..=ask.nToPage.min(sheets) } else { 1..=sheets };
    let result = send(ask.hDC, title, &file, range);
    // SAFETY: Windows made these for us, and nothing uses them any more.
    unsafe {
        let _ = DeleteDC(ask.hDC);
        for memory in [ask.hDevMode, ask.hDevNames] {
            if !memory.is_invalid() {
                let _ = GlobalFree(Some(memory));
            }
        }
    }
    result.map(|()| Some("Sent to the printer".into()))
}

fn send(
    printer: HDC,
    title: &str,
    file: &Sheets,
    range: std::ops::RangeInclusive<u16>,
) -> Result<(), String> {
    let name = HSTRING::from(if title.is_empty() { "Untitled" } else { title });
    let about = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: windows::core::PCWSTR(name.as_ptr()),
        ..Default::default()
    };
    // SAFETY: the printer lives until `print` gives it back, and every buffer outlives its call.
    unsafe {
        let cap = |what| GetDeviceCaps(Some(printer), what);
        let (wide, high) = (cap(PHYSICALWIDTH), cap(PHYSICALHEIGHT));
        let (left, top) = (cap(PHYSICALOFFSETX), cap(PHYSICALOFFSETY));
        let fine = cap(LOGPIXELSX).clamp(72, FINEST);
        if StartDocW(printer, &about) <= 0 {
            return Err("the printer did not take it".into());
        }
        for sheet in range {
            let picture = match file.draw(sheet as usize - 1, fine as f32 / 72.0) {
                Ok(picture) => picture,
                Err(error) => {
                    AbortDoc(printer);
                    return Err(error);
                }
            };
            let (w, h) = (picture.w as i32, picture.h as i32);
            // Windows wants blue first. The sheet is white behind everything.
            let mut bytes = picture.rgba;
            bytes.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
            // The sheet is A4; other paper gets it as large as it fits, in the middle.
            let part = (wide as f32 / w as f32).min(high as f32 / h as f32);
            let (to_w, to_h) = ((w as f32 * part) as i32, (h as f32 * part) as i32);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // The first line is the top.
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            StartPage(printer);
            StretchDIBits(
                printer,
                (wide - to_w) / 2 - left,
                (high - to_h) / 2 - top,
                to_w,
                to_h,
                0,
                0,
                w,
                h,
                Some(bytes.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            if EndPage(printer) <= 0 {
                EndDoc(printer);
                return Err("the printer stopped".into());
            }
        }
        EndDoc(printer);
    }
    Ok(())
}
