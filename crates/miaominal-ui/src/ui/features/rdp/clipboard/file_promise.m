#import <AppKit/AppKit.h>

// The Rust sender belongs to this particular offer. Even a late callback
// cannot supply a destination for a different drag or session.
typedef void (*MiaoTarget)(void *, size_t, const char *, void *);
typedef void (*MiaoRelease)(void *);
typedef void (^MiaoCompletion)(NSError *);

@interface MiaoRDPFiles : NSObject <NSFilePromiseProviderDelegate, NSDraggingSource>
@property(nonatomic) void *context;
@property(nonatomic) MiaoTarget target;
@property(nonatomic) MiaoRelease releaseContext;
@property(nonatomic, weak) id<NSDraggingSource> window;
@end

@implementation MiaoRDPFiles
- (void)cancel {
    if (_context) {
        _releaseContext(_context);
        _context = NULL;
    }
}

- (void)dealloc {
    if (_context) _releaseContext(_context);
}

- (NSDragOperation)draggingSession:(NSDraggingSession *)session
    sourceOperationMaskForDraggingContext:(NSDraggingContext)context {
    return NSDragOperationCopy;
}

- (void)draggingSession:(NSDraggingSession *)session endedAtPoint:(NSPoint)point
             operation:(NSDragOperation)operation {
    if (operation == NSDragOperationNone) [self cancel];
    // GPUI clears its synthetic pointer timer and retained mouse-down here.
    if ([_window respondsToSelector:@selector(draggingSession:endedAtPoint:operation:)])
        [_window draggingSession:session endedAtPoint:point operation:operation];
}

- (NSString *)filePromiseProvider:(NSFilePromiseProvider *)provider fileNameForType:(NSString *)type {
    return provider.userInfo[@"name"];
}

// Use the default main operation queue. Only submit the requested destination
// here. Disk writes run on the RDP worker and signal completion asynchronously.
- (void)filePromiseProvider:(NSFilePromiseProvider *)provider
         writePromiseToURL:(NSURL *)url
         completionHandler:(MiaoCompletion)completion {
    if (!_context || !url.isFileURL || !url.fileSystemRepresentation) {
        completion([NSError errorWithDomain:NSCocoaErrorDomain code:NSUserCancelledError userInfo:nil]);
        return;
    }
    _target(_context, [provider.userInfo[@"index"] unsignedIntegerValue],
            url.fileSystemRepresentation, (__bridge_retained void *)[completion copy]);
}
@end

static NSFilePromiseProvider *MiaoProvider(MiaoRDPFiles *files, NSString *name, size_t index) {
    NSFilePromiseProvider *provider = [[NSFilePromiseProvider alloc]
        initWithFileType:@"public.data" delegate:files];
    // The provider's delegate property is weak.
    provider.userInfo = @{@"name": name, @"index": @(index), @"files": files};
    return provider;
}

void *miaominal_rdp_mouse_down(void *rawView) {
    NSView *view = (__bridge NSView *)rawView;
    NSEvent *event = NSApp.currentEvent;
    if (event.window != view.window || event.type != NSEventTypeLeftMouseDown) return NULL;
    return (__bridge_retained void *)event;
}

void *miaominal_rdp_begin_drag(void *rawView, void *rawEvent, const char *const *names,
                              size_t count, void *context, MiaoTarget target, MiaoRelease release) {
    MiaoRDPFiles *files = [MiaoRDPFiles new];
    files.context = context;
    files.target = target;
    files.releaseContext = release;
    NSView *view = (__bridge NSView *)rawView;
    NSEvent *event = (__bridge NSEvent *)rawEvent;
    if (!(NSEvent.pressedMouseButtons & 1) || !view.window || view.window != event.window || !count)
        return NULL;
    files.window = (id<NSDraggingSource>)view.window;
    NSMutableArray *items = [NSMutableArray arrayWithCapacity:count];
    NSPoint origin = [view convertPoint:event.locationInWindow fromView:nil];
    for (size_t i = 0; i < count; ++i) {
        NSString *name = [NSString stringWithUTF8String:names[i]];
        NSDraggingItem *item = [[NSDraggingItem alloc] initWithPasteboardWriter:MiaoProvider(files, name, i)];
        NSImage *icon = [NSImage imageNamed:NSImageNameMultipleDocuments];
        [item setDraggingFrame:NSMakeRect(origin.x - 16, origin.y - 16, 32, 32) contents:icon];
        [items addObject:item];
    }
    NSDraggingSession *session = [view beginDraggingSessionWithItems:items event:event source:files];
    if (!session) {
        [files cancel];
        return NULL;
    }
    return (__bridge_retained void *)files;
}

void miaominal_rdp_close_drag(void *raw) {
    [(__bridge MiaoRDPFiles *)raw cancel];
}

void miaominal_rdp_finish_file(void *raw, bool success) {
    MiaoCompletion completion = (__bridge_transfer MiaoCompletion)raw;
    dispatch_async(dispatch_get_main_queue(), ^{
        completion(success ? nil : [NSError errorWithDomain:NSCocoaErrorDomain
                                                  code:NSUserCancelledError userInfo:nil]);
    });
}
