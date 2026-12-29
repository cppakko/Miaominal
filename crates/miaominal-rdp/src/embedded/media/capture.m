#import <AVFoundation/AVFoundation.h>
#import <CoreImage/CoreImage.h>

// Called on a blocking worker, never the UI thread.
bool miaominal_authorize_capture(bool video) {
    @autoreleasepool {
        NSString *key = video ? @"NSCameraUsageDescription" : @"NSMicrophoneUsageDescription";
        if (![NSBundle.mainBundle objectForInfoDictionaryKey:key]) return false;
        AVMediaType type = video ? AVMediaTypeVideo : AVMediaTypeAudio;
        AVAuthorizationStatus status = [AVCaptureDevice authorizationStatusForMediaType:type];
        if (status == AVAuthorizationStatusAuthorized) return true;
        if (status != AVAuthorizationStatusNotDetermined) return false;
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        [AVCaptureDevice requestAccessForMediaType:type completionHandler:^(BOOL __unused granted) {
            dispatch_semaphore_signal(done);
        }];
        if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 60 * NSEC_PER_SEC))) return false;
        return [AVCaptureDevice authorizationStatusForMediaType:type] == AVAuthorizationStatusAuthorized;
    }
}

// Capture keeps only the latest sample. Encoding is pull-based, off the capture queue.
@interface MiaominalCamera : NSObject <AVCaptureVideoDataOutputSampleBufferDelegate>
@property(nonatomic, strong) AVCaptureSession *session;
@property(nonatomic, strong) CIContext *context;
@property(nonatomic, strong) CIImage *image;
@end

@implementation MiaominalCamera
- (void)captureOutput:(AVCaptureOutput *)out didOutputSampleBuffer:(CMSampleBufferRef)sample
       fromConnection:(AVCaptureConnection *)connection {
    CVImageBufferRef frame = CMSampleBufferGetImageBuffer(sample);
    if (frame) {
        @synchronized(self) { self.image = [CIImage imageWithCVPixelBuffer:frame]; }
    }
}
@end

void *miaominal_camera_start(void) {
    @autoreleasepool {
        AVCaptureDevice *device = [AVCaptureDevice defaultDeviceWithMediaType:AVMediaTypeVideo];
        if (!device) return NULL;
        AVCaptureDeviceInput *input = [AVCaptureDeviceInput deviceInputWithDevice:device error:NULL];
        MiaominalCamera *camera = [MiaominalCamera new];
        AVCaptureSession *session = [AVCaptureSession new];
        if (!input || ![session canAddInput:input]) return NULL;
        [session addInput:input];
        if (![session canSetSessionPreset:AVCaptureSessionPreset640x480]) return NULL;
        session.sessionPreset = AVCaptureSessionPreset640x480;
        AVCaptureVideoDataOutput *output = [AVCaptureVideoDataOutput new];
        output.alwaysDiscardsLateVideoFrames = YES;
        [output setSampleBufferDelegate:camera queue:dispatch_queue_create("miaominal.rdp.camera", DISPATCH_QUEUE_SERIAL)];
        if (![session canAddOutput:output]) return NULL;
        [session addOutput:output];
        camera.session = session;
        camera.context = [CIContext contextWithOptions:nil];
        [session startRunning];
        if (!session.isRunning) return NULL;
        return (__bridge_retained void *)camera;
    }
}

size_t miaominal_camera_read(void *handle, uint8_t *buffer, size_t capacity) {
    @autoreleasepool {
        MiaominalCamera *camera = (__bridge MiaominalCamera *)handle;
        CIImage *image;
        @synchronized(camera) { image = camera.image; camera.image = nil; }
        if (!image || image.extent.size.width != 640 || image.extent.size.height != 480) return 0;
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        NSData *jpeg = [camera.context JPEGRepresentationOfImage:image colorSpace:space options:@{}];
        CGColorSpaceRelease(space);
        if (!jpeg || jpeg.length > capacity) return 0;
        [jpeg getBytes:buffer length:jpeg.length];
        return jpeg.length;
    }
}

void miaominal_camera_stop(void *handle) {
    @autoreleasepool {
        MiaominalCamera *camera = (__bridge_transfer MiaominalCamera *)handle;
        [camera.session stopRunning];
    }
}
