//! The clipboard, and dragging things in and out.

use super::view::View;
use crate::{app::Icon, input::Dragged, scene::DragData};
use objc2::{AnyThread, MainThreadOnly, rc::Retained, runtime::{AnyObject, ProtocolObject}};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::{path::PathBuf, sync::Arc};

/// Files on a pasteboard, from Finder or another app.
pub(super) fn paths(p: &NSPasteboard) -> Vec<PathBuf> {
    let Some(items) = p.pasteboardItems() else { return vec![] };
    items.iter().filter_map(|i| {
        let s = i.stringForType(unsafe { NSPasteboardTypeFileURL })?;
        Some(NSURL::URLWithString(&s)?.path()?.to_string().into())
    }).collect()
}
pub(super) fn text(p: &NSPasteboard) -> Option<String> {
    p.stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string())
}
pub(super) fn kinds(p: &NSPasteboard) -> Dragged {
    let Some(t) = p.types() else { return Dragged::default() };
    unsafe { Dragged { files: t.containsObject(NSPasteboardTypeFileURL), text: t.containsObject(NSPasteboardTypeString) } }
}
/// A picture as the bytes of a PNG file, whatever form it is there in.
pub(super) fn image(p: &NSPasteboard) -> Option<Arc<[u8]>> {
    let png = p.dataForType(unsafe { NSPasteboardTypePNG });
    let png = png.or_else(|| {
        let r = NSBitmapImageRep::imageRepWithData(&*p.dataForType(unsafe { NSPasteboardTypeTIFF })?)?;
        unsafe { r.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }
    })?;
    Some(png.to_vec().into())
}
pub(super) fn copy_text(p: &NSPasteboard, t: &str) {
    p.clearContents();
    p.setString_forType(&NSString::from_str(t), unsafe { NSPasteboardTypeString });
}
pub(super) fn copy_image(p: &NSPasteboard, png: &[u8]) {
    p.clearContents();
    p.setData_forType(Some(&NSData::with_bytes(png)), unsafe { NSPasteboardTypePNG });
}

/// Hands `d` to the system, which follows the pointer with it until it is dropped.
pub(super) fn drag(view: &View, d: DragData) {
    let Some(e) = NSApplication::sharedApplication(view.mtm()).currentEvent().filter(|e| e.r#type() == NSEventType::LeftMouseDragged).or_else(|| view.last_press()) else { return };
    let at = view.convertPoint_fromView(e.locationInWindow(), None);
    let mut items = vec![];
    let mut add = |file: Option<&PathBuf>, text: Option<&str>| {
        let i = NSPasteboardItem::new();
        let path = file.map(|f| NSString::from_str(&f.to_string_lossy()));
        if let Some(u) = path.as_ref().and_then(|p| NSURL::fileURLWithPath(p).absoluteString()) {
            i.setString_forType(&u, unsafe { NSPasteboardTypeFileURL });
        }
        if let Some(t) = text {
            i.setString_forType(&NSString::from_str(t), unsafe { NSPasteboardTypeString });
        }
        let picture = match &path {
            Some(p) => Some(NSWorkspace::sharedWorkspace().iconForFile(p)),
            None => NSImage::imageWithSystemSymbolName_accessibilityDescription(ns_string!("doc.text"), None),
        };
        let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), ProtocolObject::from_ref(&*i));
        let n = items.len() as f64 * 4.0;
        let frame = NSRect::new(NSPoint::new(at.x - 16.0 + n, at.y - 16.0 + n), NSSize::new(32.0, 32.0));
        unsafe { item.setDraggingFrame_contents(frame, picture.as_deref().map(|p| p as &AnyObject)) };
        items.push(item);
    };
    for (i, f) in d.files.iter().enumerate() {
        // Apps that only take text find it with the first file.
        add(Some(f), d.text.as_deref().filter(|_| i == 0));
    }
    if d.files.is_empty() {
        match &d.text {
            Some(t) => add(None, Some(t)),
            None => return,
        }
    }
    view.beginDraggingSessionWithItems_event_source(&NSArray::from_retained_slice(&items), &e, ProtocolObject::from_ref(view));
}

pub(super) fn picture(i: &Icon) -> Option<Retained<NSImage>> {
    let n = i.size as isize;
    // SAFETY: with no planes given, AppKit makes room for rows of the length asked for.
    let r = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), n, n, 8, 4, true, false, NSCalibratedRGBColorSpace, NSBitmapFormat::AlphaNonpremultiplied, n * 4, 32,
        )
    }?;
    if r.bitmapData().is_null() {
        return None;
    }
    unsafe { std::ptr::copy_nonoverlapping(i.rgba.as_ptr(), r.bitmapData(), i.rgba.len()) };
    let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(n as f64, n as f64));
    image.addRepresentation(&r);
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::msg_send;

    #[test]
    fn a_picture_survives_the_clipboard() {
        let p = NSPasteboard::pasteboardWithUniqueName();
        let i = picture(&Icon { size: 2, rgba: [[255u8, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0, 0, 0, 0]].concat().into() }).unwrap();
        // As an old app leaves it there.
        p.clearContents();
        p.setData_forType(i.TIFFRepresentation().as_deref(), unsafe { NSPasteboardTypeTIFF });
        let png = image(&p).unwrap();
        assert_eq!(png[1..4], *b"PNG");
        copy_image(&p, &png);
        assert_eq!(image(&p), Some(png));
        copy_text(&p, "ä");
        assert_eq!((text(&p).as_deref(), kinds(&p), image(&p)), (Some("ä"), Dragged { files: false, text: true }, None));
        p.clearContents();
        p.setString_forType(&NSURL::fileURLWithPath(ns_string!("/tmp/a b")).absoluteString().unwrap(), unsafe { NSPasteboardTypeFileURL });
        assert_eq!((paths(&p), kinds(&p).files), (vec![PathBuf::from("/tmp/a b")], true));
        unsafe { msg_send![&*p, releaseGlobally] }
    }
}
