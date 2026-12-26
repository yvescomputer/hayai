// Draws the rows of the test `system_text` with Core Text, with and without the system's font smoothing, and with a label
// in a window: what Hayai's text is held against. text <folder>
#import <AppKit/AppKit.h>
#import <CoreText/CoreText.h>
#import <dlfcn.h>
static const double sizes[] = {11, 13, 17, 28, 44}, ys[] = {20, 44, 74, 116, 170};
static NSString* const words = @"Hamburgefonstiv 0123 AVATAR";
static void save(CGImageRef i, NSString* path) {
    [[[[NSBitmapImageRep alloc] initWithCGImage:i] representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:path atomically:YES];
}
int main(int n, char** args) { @autoreleasepool {
    NSString* dir = @(args[1]);
    [NSApplication sharedApplication]; [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    NSWindow* win = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 900, 380) styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
    win.animationBehavior = NSWindowAnimationBehaviorNone; win.backgroundColor = NSColor.whiteColor; win.contentView.wantsLayer = YES;
    NSView* dark = [[NSView alloc] initWithFrame:NSMakeRect(450, 0, 450, 380)]; dark.wantsLayer = YES; dark.layer.backgroundColor = NSColor.blackColor.CGColor;
    [win.contentView addSubview:dark];
    for (int smooth = 0; smooth < 2; smooth++) {
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef c = CGBitmapContextCreate(NULL, 1800, 760, 8, 0, space, kCGImageAlphaNoneSkipLast);
        CGContextSetRGBFillColor(c, 1, 1, 1, 1); CGContextFillRect(c, CGRectMake(0, 0, 900, 760));
        CGContextSetRGBFillColor(c, 0, 0, 0, 1); CGContextFillRect(c, CGRectMake(900, 0, 900, 760));
        CGContextScaleCTM(c, 2, 2);
        CGContextSetAllowsFontSmoothing(c, true); CGContextSetShouldSmoothFonts(c, smooth);
        for (int half = 0; half < 2; half++) for (int bold = 0; bold < 2; bold++) for (int i = 0; i < 5; i++) {
            NSFont* f = [NSFont systemFontOfSize:sizes[i] weight:bold ? NSFontWeightBold : NSFontWeightRegular];
            NSColor* ink = half ? NSColor.whiteColor : NSColor.blackColor;
            NSAttributedString* s = [[NSAttributedString alloc] initWithString:words attributes:@{NSFontAttributeName: f, NSForegroundColorAttributeName: ink}];
            CTLineRef l = CTLineCreateWithAttributedString((CFAttributedStringRef)s);
            double y = ys[i] + bold * 190;
            if (!half && !smooth) printf("%g %d: %.2f\n", sizes[i], bold ? 700 : 400, CTLineGetTypographicBounds(l, NULL, NULL, NULL));
            CGContextSetTextPosition(c, 10 + half * 450, 380 - y); CTLineDraw(l, c);
            if (smooth) {
                NSTextField* t = [NSTextField labelWithAttributedString:s]; [t sizeToFit];
                [t setFrameOrigin:NSMakePoint(8, 380 - y - t.baselineOffsetFromBottom)]; [half ? dark : win.contentView addSubview:t];
            }
        }
        save(CGBitmapContextCreateImage(c), [dir stringByAppendingFormat:@"/text-core-%d.png", smooth]);
        if (!smooth) continue;
        // The first two rows of `text_of_the_world`.
        CGContextSetRGBFillColor(c, 1, 1, 1, 1); CGContextFillRect(c, CGRectMake(0, 0, 900, 380));
        for (int bold = 0; bold < 2; bold++) {
            NSFont* f = [NSFont systemFontOfSize:18 weight:bold ? NSFontWeightBold : NSFontWeightRegular];
            NSString* w = @"Hayai 早い はやい 빠른 مرحبا שלום สวัสดี नमस्ते வணக்கம் Привет Γειά 😀👩‍👩‍👧🇨🇭 → ⌘ ∑ ★";
            CGContextSetTextPosition(c, 10, 380 - 28 - 45 * bold);
            CTLineDraw(CTLineCreateWithAttributedString((CFAttributedStringRef)[[NSAttributedString alloc] initWithString:w attributes:@{NSFontAttributeName: f}]), c);
        }
        save(CGBitmapContextCreateImage(c), [dir stringByAppendingString:@"/text-world-core.png"]);
    }
    [win setFrameOrigin:NSMakePoint(40, 40)]; [win orderBack:nil];
    [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:1.5]];
    int (*connection)(void) = dlsym(RTLD_DEFAULT, "CGSMainConnectionID");
    CFArrayRef (*capture)(int, uint32_t*, int, uint32_t) = dlsym(RTLD_DEFAULT, "CGSHWCaptureWindowList");
    uint32_t id = (uint32_t)win.windowNumber; CFArrayRef a = capture ? capture(connection(), &id, 1, 0x800 | 0x100) : NULL;
    if (a && CFArrayGetCount(a)) save((CGImageRef)CFArrayGetValueAtIndex(a, 0), [dir stringByAppendingString:@"/text-label.png"]);
} }
