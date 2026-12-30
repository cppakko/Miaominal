// macOS regression test. From the workspace root, run
// clang -Wall -Werror -fobjc-arc -fblocks -framework AppKit crates/miaominal-ui/tests/rdp_file_promise.m -o /tmp/rdp-promise && /tmp/rdp-promise
#import "../src/ui/features/rdp/clipboard/file_promise.m"

typedef struct {
    int submissions, releases;
    size_t index;
    void *completion;
    char path[PATH_MAX];
} Fixture;

static void submit(void *context, size_t index, const char *path, void *completion) {
    Fixture *fixture = context;
    assert(!fixture->releases);
    fixture->submissions++;
    fixture->index = index;
    fixture->completion = completion;
    strlcpy(fixture->path, path, sizeof(fixture->path));
}

static void releaseContext(void *context) {
    ((Fixture *)context)->releases++;
}

static void checkPromise(BOOL dropped, BOOL success) {
    Fixture fixture = {0};
    @autoreleasepool {
        MiaoRDPFiles *files = [MiaoRDPFiles new];
        files.context = &fixture;
        files.target = submit;
        files.releaseContext = releaseContext;
        NSFilePromiseProvider *provider = MiaoProvider(files, @"测试.bin", 3);
        NSString *name = [provider.delegate filePromiseProvider:provider fileNameForType:provider.fileType];
        assert([name isEqualToString:@"测试.bin"]);
        assert(fixture.submissions == 0);

        [files draggingSession:(id)[NSObject new] endedAtPoint:NSZeroPoint
                     operation:dropped ? NSDragOperationCopy : NSDragOperationNone];
        assert(fixture.submissions == 0 && fixture.releases == !dropped);
        // A receiver may ask for a renamed destination after the session ends.
        NSURL *target = [NSURL fileURLWithPath:@"/tmp/新文件.bin"];
        __block int completions = 0;
        [provider.delegate filePromiseProvider:provider writePromiseToURL:target completionHandler:^(NSError *error) {
            assert(NSThread.isMainThread && (error == nil) == success);
            completions++;
        }];
        assert(fixture.submissions == dropped);
        if (dropped) {
            assert(fixture.index == 3 && !strcmp(fixture.path, target.fileSystemRepresentation));
            assert(fixture.completion && !completions);
            miaominal_rdp_finish_file(fixture.completion, success);
            NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:2];
            while (!completions && deadline.timeIntervalSinceNow > 0)
                [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
        }
        assert(completions == 1);
        miaominal_rdp_close_drag((__bridge void *)files);
        miaominal_rdp_close_drag((__bridge void *)files);
    }
    assert(fixture.releases == 1);
}

int main(void) {
    checkPromise(NO, NO);
    checkPromise(YES, YES);
    checkPromise(YES, NO);
}
