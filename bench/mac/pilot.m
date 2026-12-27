// Loaded into a Hayai app on a Mac (DYLD_INSERT_LIBRARIES) to drive and photograph it from the inside: no screen,
// no permissions and no focus needed, and it works while the Mac is locked. Reads commands from $PILOT, one per line.
#import <AppKit/AppKit.h>
#import <dlfcn.h>
#import <objc/runtime.h>
#import <mach/mach.h>
#import <sys/resource.h>

static NSArray<NSString*>* lines; static NSUInteger at; static double started;

// The view that takes the input. It sits in another one if the window has a material behind it.
static NSView* view(NSWindow* w) {
    Class c = NSClassFromString(@"HayaiView"); NSView* v = w.contentView;
    return [v isKindOfClass:c] ? v : [v.subviews.firstObject isKindOfClass:c] ? v.subviews.firstObject : nil;
}
static NSArray<NSWindow*>* windows(void) {
    NSMutableArray* w = [NSMutableArray new];
    for (NSWindow* x in NSApp.windows) if (x.visible && view(x)) [w addObject:x];
    [w sortUsingComparator:^(NSWindow* a, NSWindow* b) { return [@(a.windowNumber) compare:@(b.windowNumber)]; }];
    return w;
}
static double cpu(void) { struct rusage r; getrusage(RUSAGE_SELF, &r); return r.ru_utime.tv_sec + r.ru_stime.tv_sec + (r.ru_utime.tv_usec + r.ru_stime.tv_usec) / 1e6; }
// With the screen asleep, one in ten pictures of a window that is drawing lacks what Metal drew (a bare Metal app shows the same).
static void shot(NSWindow* w, NSString* path) {
    int (*connection)(void) = dlsym(RTLD_DEFAULT, "CGSMainConnectionID");
    CFArrayRef (*capture)(int, uint32_t*, int, uint32_t) = dlsym(RTLD_DEFAULT, "CGSHWCaptureWindowList");
    uint32_t id = (uint32_t)w.windowNumber;
    CFArrayRef a = capture ? capture(connection(), &id, 1, 0x800 | 0x100) : NULL;
    if (!a || !CFArrayGetCount(a)) { fprintf(stderr, "pilot: no picture\n"); return; }
    NSBitmapImageRep* r = [[NSBitmapImageRep alloc] initWithCGImage:(CGImageRef)CFArrayGetValueAtIndex(a, 0)];
    [[r representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:path atomically:YES];
}
static NSPoint flip(NSWindow* w, double x, double y) { return NSMakePoint(x, view(w).bounds.size.height - y); }
static NSEventModifierFlags flags(NSString** key) {
    NSEventModifierFlags f = 0; NSMutableArray* p = [[*key componentsSeparatedByString:@"+"] mutableCopy];
    while (p.count > 1) {
        NSString* m = p[0]; [p removeObjectAtIndex:0];
        f |= [m isEqual:@"cmd"] ? NSEventModifierFlagCommand : [m isEqual:@"shift"] ? NSEventModifierFlagShift : [m isEqual:@"alt"] ? NSEventModifierFlagOption : NSEventModifierFlagControl;
    }
    *key = p[0]; return f;
}
static void mouse(NSWindow* w, NSEventType t, double x, double y, int n) {
    NSEvent* e = [NSEvent mouseEventWithType:t location:flip(w, x, y) modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:w.windowNumber context:nil eventNumber:0 clickCount:n pressure:1];
    if (t == NSEventTypeMouseMoved) [view(w) mouseMoved:e]; else [NSApp sendEvent:e]; // moves only count over a tracking area
}
static void key(NSWindow* w, NSString* k) {
    NSDictionary* codes = @{@"left":@123, @"right":@124, @"down":@125, @"up":@126, @"enter":@36, @"esc":@53, @"tab":@48, @"backspace":@51, @"space":@49, @"a":@0, @"c":@8, @"v":@9, @"x":@7, @"z":@6, @"e":@14, @"w":@13, @"q":@12, @"n":@45, @"k":@40, @"h":@4, @"y":@16, @"f":@3, @"o":@31, @"l":@37};
    NSDictionary* chars = @{@"left":@"\uF702", @"right":@"\uF703", @"up":@"\uF700", @"down":@"\uF701", @"enter":@"\r", @"esc":@"\x1b", @"tab":@"\t", @"backspace":@"\x7f", @"space":@" "};
    NSEventModifierFlags f = flags(&k); NSString* c = chars[k] ?: k; if (f & NSEventModifierFlagShift) c = c.uppercaseString;
    NSString* typed = c; if ((f & NSEventModifierFlagControl) && c.length == 1) typed = [NSString stringWithFormat:@"%c", [c characterAtIndex:0] & 0x1f];
    for (int up = 0; up < 2; up++) {
        NSEvent* e = [NSEvent keyEventWithType:up ? NSEventTypeKeyUp : NSEventTypeKeyDown location:NSZeroPoint modifierFlags:f timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:w.windowNumber context:nil characters:typed charactersIgnoringModifiers:c isARepeat:NO keyCode:[codes[k] unsignedShortValue]];
        // A window in the background is not the key window, so shortcuts are offered to the menu by hand.
        if (!up && (f & NSEventModifierFlagCommand) && [NSApp.mainMenu performKeyEquivalent:e]) continue;
        [w sendEvent:e];
    }
}
static void scroll(NSWindow* w, double x, double y, double dy, int phase, int momentum, bool precise) {
    CGEventRef c = CGEventCreateScrollWheelEvent2(NULL, precise ? kCGScrollEventUnitPixel : kCGScrollEventUnitLine, 2, (int)dy, 0, 0);
    if (precise) { CGEventSetIntegerValueField(c, kCGScrollWheelEventScrollPhase, phase); CGEventSetIntegerValueField(c, kCGScrollWheelEventMomentumPhase, momentum); CGEventSetIntegerValueField(c, kCGScrollWheelEventIsContinuous, 1); }
    // Without a window an event is placed on the screen, so the place is chosen to read like one in the window.
    CGEventSetLocation(c, CGPointMake(x, NSScreen.screens[0].frame.size.height - flip(w, x, y).y));
    [view(w) scrollWheel:[NSEvent eventWithCGEvent:c]]; CFRelease(c);
}
static void show(NSMenu* m, int depth) {
    for (NSMenuItem* i in m.itemArray) {
        fprintf(stderr, "%*s%s%s%s [%s] %s%s\n", depth * 2, "", i.separatorItem ? "---" : i.title.UTF8String, i.keyEquivalent.length ? "  " : "", i.keyEquivalent.UTF8String, i.action ? sel_getName(i.action) : "", i.enabled ? "" : "disabled ", i.hidden ? "hidden" : i.state ? "checked" : "");
        if (i.submenu) show(i.submenu, depth + 1);
    }
}
static BOOL choose(NSMenu* m, NSString* t) {
    for (NSMenuItem* i in m.itemArray) {
        if ([i.title isEqual:t] && !i.submenu) { [m performActionForItemAtIndex:[m indexOfItem:i]]; return YES; }
        if (i.submenu && choose(i.submenu, t)) return YES;
    }
    return NO;
}
static void tree(NSView* v, int depth) {
    fprintf(stderr, "%*s%s %s%s\n", depth * 2, "", v.className.UTF8String, NSStringFromRect(v.frame).UTF8String, v.hidden ? " hidden" : "");
    if ([v.className hasPrefix:@"Hayai"] || depth < 2) for (NSView* s in v.subviews) tree(s, depth + 1);
}

// What VoiceOver sees, asked for the way it asks. The first question is what switches the tree on.
typedef NSObject<NSAccessibility>* Ax;
static void ax(Ax e, int depth) {
    NSRect f = e.accessibilityFrame, w = ((NSWindow*)windows().lastObject).frame;
    NSString* d = e.accessibilityLabel ?: e.accessibilityTitle; id v = e.accessibilityValue;
    fprintf(stderr, "%*s%s \"%s\"%s%s %.0f,%.0f %.0fx%.0f%s%s\n", depth * 2, "", e.accessibilityRole.UTF8String, d.UTF8String ?: "", v ? " = " : "", v ? [v description].UTF8String : "",
        f.origin.x - w.origin.x, NSMaxY(w) - NSMaxY(f), f.size.width, f.size.height, e.isAccessibilityFocused ? " focused" : "", e.isAccessibilityEnabled ? "" : " disabled");
    if ([e.accessibilityRole isEqual:NSAccessibilityTextFieldRole]) {
        NSRange all = NSMakeRange(0, e.accessibilityNumberOfCharacters); NSRect r = [e accessibilityFrameForRange:NSMakeRange(1, 1)];
        fprintf(stderr, "%*stext \"%s\" selected %s, second character %.0f,%.0f %.0fx%.0f\n", depth * 2 + 2, "", [e accessibilityStringForRange:all].UTF8String, NSStringFromRange(e.accessibilitySelectedTextRange).UTF8String,
            r.origin.x - w.origin.x, NSMaxY(w) - NSMaxY(r), r.size.width, r.size.height);
    }
    for (Ax c in e.accessibilityChildren) ax(c, depth + 1);
}
static Ax named(Ax e, NSString* n) {
    if ([e.accessibilityLabel isEqual:n] || [e.accessibilityTitle isEqual:n]) return e;
    for (Ax c in e.accessibilityChildren) { Ax f = named(c, n); if (f) return f; }
    return nil;
}
static void posted(id e, NSAccessibilityNotificationName n, NSDictionary* i) {
    fprintf(stderr, "ax: %s \"%s\" %s\n", n.UTF8String, [e respondsToSelector:@selector(accessibilityLabel)] ? [e accessibilityLabel].UTF8String ?: "" : "", [i[NSAccessibilityAnnouncementKey] description].UTF8String ?: "");
    NSAccessibilityPostNotificationWithUserInfo(e, n, i);
}
static void posted_plain(id e, NSAccessibilityNotificationName n) { posted(e, n, nil); }
__attribute__((used, section("__DATA,__interpose"))) static const struct { const void *mine, *theirs; } swap[] = {
    {posted, NSAccessibilityPostNotificationWithUserInfo}, {posted_plain, NSAccessibilityPostNotification}};

// Something dragged in from another app, as far as a view can tell.
@interface Dragged : NSObject { @public NSPasteboard* p; NSPoint at; } @end
@implementation Dragged
- (NSPasteboard*)draggingPasteboard { return p; }
- (NSPoint)draggingLocation { return at; }
- (NSDragOperation)draggingSourceOperationMask { return NSDragOperationCopy; }
@end

static void next(void);
static void later(double ms) { dispatch_after(dispatch_time(DISPATCH_TIME_NOW, ms * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{ next(); }); }
static void glide(NSWindow* w, double x, double y, double dy, int n, double ms) {
    static int i; if (i == n) { i = 0; scroll(w, x, y, 0, 4, 0, true); next(); return; }
    scroll(w, x, y, dy, i ? 2 : 1, 0, true); i++;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, ms * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{ glide(w, x, y, dy, n, ms); });
}
static void next(void) {
    static double wall, used; static NSUInteger chosen;
    while (at < lines.count) {
        NSArray<NSString*>* a = [lines[at++] componentsSeparatedByString:@" "]; NSString* c = a[0];
        NSArray* ws = windows(); NSWindow* w = chosen > 0 && chosen <= ws.count ? ws[chosen - 1] : ws.lastObject; NSView<NSTextInputClient>* v = (id)view(w);
        double n[6] = {0}; for (NSUInteger i = 1; i < a.count && i < 6; i++) n[i] = a[i].doubleValue;
        NSString* rest = a.count > 1 ? [[a subarrayWithRange:NSMakeRange(1, a.count - 1)] componentsJoinedByString:@" "] : @"";
        if (!c.length || [c hasPrefix:@"#"]) continue;
        if (!w && ![c isEqual:@"wait"]) { at--; later(20); return; } // no window yet
        if ([c isEqual:@"wait"]) { later(n[1]); return; }
        else if ([c isEqual:@"shot"]) shot(a.count > 2 ? ws[(NSUInteger)n[2]] : w, a[1]);
        else if ([c isEqual:@"move"]) mouse(w, NSEventTypeMouseMoved, n[1], n[2], 0);
        else if ([c isEqual:@"grab"]) { // grab <x> <y>: whether the window could be moved by this place. It stays where it is.
            static int grabbed; static dispatch_once_t once;
            dispatch_once(&once, ^{ method_setImplementation(class_getInstanceMethod(NSWindow.class, @selector(performWindowDragWithEvent:)), imp_implementationWithBlock(^(id me, id e) { grabbed++; })); });
            int before = grabbed; double x = n[1], y = n[2]; mouse(w, NSEventTypeLeftMouseDown, n[1], n[2], 1);
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 150 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{ mouse(w, NSEventTypeLeftMouseDragged, x + 6, y, 1); });
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 350 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{ mouse(w, NSEventTypeLeftMouseUp, x + 6, y, 1); fprintf(stderr, "grab %g %g: %s\n", x, y, grabbed > before ? "moves the window" : "no"); });
        }
        else if ([c isEqual:@"down"]) mouse(w, NSEventTypeLeftMouseDown, n[1], n[2], 1);
        else if ([c isEqual:@"drag"]) mouse(w, NSEventTypeLeftMouseDragged, n[1], n[2], 1);
        else if ([c isEqual:@"up"]) mouse(w, NSEventTypeLeftMouseUp, n[1], n[2], 1);
        else if ([c isEqual:@"click"]) {
            // Controls run a loop of their own until the button is released, so that has to be waiting already.
            [NSApp postEvent:[NSEvent mouseEventWithType:NSEventTypeLeftMouseUp location:flip(w, n[1], n[2]) modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:w.windowNumber context:nil eventNumber:0 clickCount:1 pressure:0] atStart:NO];
            mouse(w, NSEventTypeLeftMouseDown, n[1], n[2], 1);
        }
        else if ([c isEqual:@"wheel"]) scroll(w, n[1], n[2], n[3], 0, 0, false);
        else if ([c isEqual:@"scroll"]) { glide(w, n[1], n[2], n[3], (int)n[4], n[5] ?: 8); return; }
        else if ([c isEqual:@"pinch"]) { // pinch <x> <y> <by>
            CGEventRef e = CGEventCreate(NULL); CGEventSetType(e, 29); CGEventSetIntegerValueField(e, 110, 8); CGEventSetDoubleValueField(e, 113, n[3]); CGEventSetIntegerValueField(e, 132, 2);
            CGEventSetLocation(e, CGPointMake(n[1], [NSScreen screens].firstObject.frame.size.height - (view(w).bounds.size.height - n[2])));
            NSEvent* m = [NSEvent eventWithCGEvent:e]; CFRelease(e);
            fprintf(stderr, "pinch: type %lu by %.2f\n", (unsigned long)m.type, m.type == NSEventTypeMagnify ? m.magnification : 0.0);
            if (m.type == NSEventTypeMagnify) [view(w) magnifyWithEvent:m];
        }
        else if ([c isEqual:@"image"]) { // puts a picture on the clipboard of tests
            NSPasteboard* p = [NSPasteboard pasteboardWithName:@"hayai-test"]; [p clearContents]; [p setData:[NSData dataWithContentsOfFile:a[1]] forType:NSPasteboardTypePNG];
        }
        else if ([c isEqual:@"zoom"]) [w zoom:nil];
        else if ([c isEqual:@"dock"]) { [w miniaturize:nil]; dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), dispatch_get_main_queue(), ^{ [w deminiaturize:nil]; }); } // and back after a second
        else if ([c isEqual:@"key"]) key(w, a[1]);
        else if ([c isEqual:@"use"]) chosen = (NSUInteger)n[1]; // which window, counted from 1; 0 is the newest
        else if ([c isEqual:@"do"]) [view(w) tryToPerform:NSSelectorFromString(a[1]) with:nil];
        else if ([c isEqual:@"type"]) for (NSUInteger i = 0; i < rest.length; i++) key(w, [rest substringWithRange:NSMakeRange(i, 1)]);
        else if ([c isEqual:@"mark"]) [v setMarkedText:rest selectedRange:NSMakeRange(rest.length, 0) replacementRange:NSMakeRange(NSNotFound, 0)];
        else if ([c isEqual:@"insert"]) [v insertText:rest replacementRange:NSMakeRange(NSNotFound, 0)];
        else if ([c isEqual:@"accent"]) [v insertText:rest replacementRange:NSMakeRange(v.selectedRange.location - 1, 1)];
        else if ([c isEqual:@"caret"]) fprintf(stderr, "caret %s in window at %s\n", NSStringFromRect([v firstRectForCharacterRange:NSMakeRange(0, 0) actualRange:NULL]).UTF8String, NSStringFromRect(w.frame).UTF8String);
        else if ([c isEqual:@"over"] || [c isEqual:@"drop"]) {
            // over|drop <x> <y> <path or text>: the first `over` enters, `leave` leaves again
            static Dragged* d; if (!d) { d = [Dragged new]; d->p = [NSPasteboard pasteboardWithUniqueName]; }
            NSString* what = [[a subarrayWithRange:NSMakeRange(3, a.count - 3)] componentsJoinedByString:@" "];
            [d->p clearContents]; [what hasPrefix:@"/"] ? [d->p setString:[NSURL fileURLWithPath:what].absoluteString forType:NSPasteboardTypeFileURL] : [d->p setString:what forType:NSPasteboardTypeString];
            d->at = flip(w, n[1], n[2]);
            fprintf(stderr, "%s: operation %lu\n", c.UTF8String, (unsigned long)[(id)view(w) draggingUpdated:(id)d]);
            if ([c isEqual:@"drop"]) fprintf(stderr, "dropped: %d\n", [(id)view(w) performDragOperation:(id)d]);
        }
        else if ([c isEqual:@"leave"]) [(id)view(w) draggingExited:nil];
        else if ([c isEqual:@"sheet"]) { NSWindow* s = w.attachedSheet; fprintf(stderr, "sheet %s\n", s.className.UTF8String ?: "none"); if (s) [w endSheet:s returnCode:NSModalResponseCancel]; }
        else if ([c isEqual:@"resize"]) [w setContentSize:NSMakeSize(n[1], n[2])];
        else if ([c isEqual:@"look"]) NSApp.appearance = [NSAppearance appearanceNamed:[a[1] isEqual:@"dark"] ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua];
        else if ([c isEqual:@"menu"]) show(NSApp.mainMenu, 0);
        else if ([c isEqual:@"choose"]) fprintf(stderr, "choose %s: %s\n", rest.UTF8String, choose(NSApp.mainMenu, rest) ? "ok" : "not found");
        else if ([c isEqual:@"ax"]) ax((Ax)v, 0);
        else if ([c hasPrefix:@"ax"]) {
            // axpress <name>, axfocus <name>, axup <name>, axset <value> <name>, axselect <from> <count> <name>
            BOOL set = [c isEqual:@"axset"]; Ax e = named((Ax)v, set ? [[a subarrayWithRange:NSMakeRange(2, a.count - 2)] componentsJoinedByString:@" "] : rest);
            BOOL ok = e != nil;
            if ([c isEqual:@"axselect"]) { e = named((Ax)v, [[a subarrayWithRange:NSMakeRange(3, a.count - 3)] componentsJoinedByString:@" "]); ok = e != nil; e.accessibilitySelectedTextRange = NSMakeRange(n[1], n[2]); }
            else if (set) e.accessibilityValue = [e.accessibilityValue isKindOfClass:NSString.class] ? a[1] : @(n[1]);
            else if ([c isEqual:@"axpress"]) ok = [e accessibilityPerformPress];
            else if ([c isEqual:@"axup"]) ok = [e accessibilityPerformIncrement];
            else if ([c isEqual:@"axfocus"]) e.accessibilityFocused = YES;
            fprintf(stderr, "%s %s: %s\n", c.UTF8String, rest.UTF8String, ok ? "ok" : "not found");
        }
        else if ([c isEqual:@"views"]) tree(view(w), 0);
        else if ([c isEqual:@"windows"]) for (NSWindow* x in ws) fprintf(stderr, "window %s %s style %lx\n", x.title.UTF8String, NSStringFromRect(x.frame).UTF8String, (unsigned long)x.styleMask);
        else if ([c isEqual:@"meter"]) { wall = CACurrentMediaTime(); used = cpu(); }
        else if ([c isEqual:@"read"]) {
            task_vm_info_data_t i; mach_msg_type_number_t k = TASK_VM_INFO_COUNT; task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)&i, &k);
            fprintf(stderr, "%s: %.1f%% of one core over %.1f s, %.1f MB\n", rest.UTF8String, (cpu() - used) / (CACurrentMediaTime() - wall) * 100, CACurrentMediaTime() - wall, i.phys_footprint / 1048576.0);
        }
        else if ([c isEqual:@"quit"]) { [NSApp terminate:nil]; return; }
        else fprintf(stderr, "pilot: what is %s?\n", c.UTF8String);
    }
}
__attribute__((constructor)) static void begin(void) {
    const char* p = getenv("PILOT"); if (!p) return;
    lines = [[NSString stringWithContentsOfFile:@(p) encoding:NSUTF8StringEncoding error:nil] componentsSeparatedByString:@"\n"];
    unsetenv("DYLD_INSERT_LIBRARIES");
    dispatch_async(dispatch_get_main_queue(), ^{
        // The first click into a window in the background only brings it to the front. Here it stays in the background.
        class_addMethod(NSClassFromString(@"HayaiView"), @selector(acceptsFirstMouse:), imp_implementationWithBlock(^BOOL(id me, id e) { return YES; }), "B@:@");
    });
    later(10);
}
