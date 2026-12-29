#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <ServiceManagement/ServiceManagement.h>
#import <objc/runtime.h>
#import <stdint.h>
#import <stdlib.h>
#import <string.h>
#import <unistd.h>

void bwr_refresh_displays(void);

static void copy_bgra_to_rgba(const uint8_t *src, size_t stride, uint32_t width, uint32_t height, uint8_t *dst) {
    for (uint32_t y = 0; y < height; y++) {
        const uint8_t *row = src + (size_t)y * stride;
        uint8_t *out = dst + (size_t)y * width * 4;
        for (uint32_t x = 0; x < width; x++) {
            out[x * 4 + 0] = row[x * 4 + 2];
            out[x * 4 + 1] = row[x * 4 + 1];
            out[x * 4 + 2] = row[x * 4 + 0];
            out[x * 4 + 3] = 255;
        }
    }
}

static int image_to_rgba(CGImageRef image, uint8_t **out, uint32_t *width, uint32_t *height) {
    if (image == NULL) {
        return -1;
    }
    size_t w = CGImageGetWidth(image);
    size_t h = CGImageGetHeight(image);
    if (w == 0 || h == 0 || w > 16384 || h > 16384) {
        return -1;
    }
    size_t bytes = w * h * 4;
    uint8_t *rgba = malloc(bytes);
    if (rgba == NULL) {
        return -1;
    }
    CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
    CGContextRef ctx = CGBitmapContextCreate(
        rgba, w, h, 8, w * 4, space,
        kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
    CGColorSpaceRelease(space);
    if (ctx == NULL) {
        free(rgba);
        return -1;
    }
    CGContextDrawImage(ctx, CGRectMake(0, 0, w, h), image);
    CGContextRelease(ctx);
    *out = rgba;
    *width = (uint32_t)w;
    *height = (uint32_t)h;
    return 0;
}

static SCDisplay *find_display(SCShareableContent *content, uint32_t display_id) {
    for (SCDisplay *display in content.displays) {
        if (display.displayID == display_id) {
            return display;
        }
    }
    return nil;
}

static SCShareableContent *g_content = nil;

static SCShareableContent *shareable_content(int refresh) {
    if (!refresh && g_content != nil) {
        return g_content;
    }
    __block SCShareableContent *content = nil;
    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    [SCShareableContent getShareableContentWithCompletionHandler:^(SCShareableContent *shareable, NSError *error) {
        if (shareable != nil && error == nil) {
            content = shareable;
        }
        dispatch_semaphore_signal(sem);
    }];
    if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC)) != 0) {
        return nil;
    }
    g_content = content;
    return content;
}

static int capture_with_screenshot_manager(SCContentFilter *filter, SCStreamConfiguration *config, uint8_t **out, uint32_t *width, uint32_t *height) {
    if (@available(macOS 14.0, *)) {
        __block CGImageRef image = NULL;
        __block int finished = 0;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [SCScreenshotManager captureImageWithFilter:filter
                                      configuration:config
                                  completionHandler:^(CGImageRef captured, NSError *error) {
            @synchronized ([NSProcessInfo processInfo]) {
                if (finished) {
                    return;
                }
                if (captured != NULL && error == nil) {
                    image = CGImageRetain(captured);
                }
                finished = 1;
            }
            dispatch_semaphore_signal(sem);
        }];
        if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC)) != 0) {
            @synchronized ([NSProcessInfo processInfo]) {
                finished = 1;
                if (image != NULL) {
                    CGImageRelease(image);
                    image = NULL;
                }
            }
            return -1;
        }
        int rc = image_to_rgba(image, out, width, height);
        if (image != NULL) {
            CGImageRelease(image);
        }
        return rc;
    }
    return -1;
}

@interface BWRFrameGrabber : NSObject <SCStreamOutput>
@property(nonatomic, assign) CVPixelBufferRef latest;
@property(nonatomic, strong) dispatch_semaphore_t ready;
@property(nonatomic, assign) int closed;
@end

@implementation BWRFrameGrabber
- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer ofType:(SCStreamOutputType)type {
    if (type != SCStreamOutputTypeScreen) {
        return;
    }
    CVPixelBufferRef pixel = CMSampleBufferGetImageBuffer(sampleBuffer);
    if (pixel == NULL) {
        return;
    }
    @synchronized (self) {
        if (self.closed || self.latest != NULL) {
            return;
        }
        self.latest = CVPixelBufferRetain(pixel);
    }
    dispatch_semaphore_signal(self.ready);
}
@end

static int capture_with_stream(SCContentFilter *filter, SCStreamConfiguration *config, uint8_t **out, uint32_t *width, uint32_t *height) {
    BWRFrameGrabber *grabber = [BWRFrameGrabber new];
    grabber.ready = dispatch_semaphore_create(0);
    SCStream *stream = [[SCStream alloc] initWithFilter:filter configuration:config delegate:nil];
    NSError *error = nil;
    dispatch_queue_t queue = dispatch_queue_create("berry.capture", DISPATCH_QUEUE_SERIAL);
    if (![stream addStreamOutput:grabber type:SCStreamOutputTypeScreen sampleHandlerQueue:queue error:&error]) {
        return -1;
    }
    dispatch_semaphore_t started = dispatch_semaphore_create(0);
    [stream startCaptureWithCompletionHandler:^(NSError *startError) {
        dispatch_semaphore_signal(started);
    }];
    if (dispatch_semaphore_wait(started, dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC)) != 0) {
        @synchronized (grabber) { grabber.closed = 1; }
        [stream stopCaptureWithCompletionHandler:^(NSError *stopError) {
            (void)stopError;
        }];
        return -1;
    }
    long waited = dispatch_semaphore_wait(grabber.ready, dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC));
    dispatch_semaphore_t stopped = dispatch_semaphore_create(0);
    [stream stopCaptureWithCompletionHandler:^(NSError *stopError) {
        dispatch_semaphore_signal(stopped);
    }];
    dispatch_semaphore_wait(stopped, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC));
    CVPixelBufferRef pixel = NULL;
    @synchronized (grabber) {
        grabber.closed = 1;
        pixel = grabber.latest;
        grabber.latest = NULL;
    }
    if (waited != 0 || pixel == NULL) {
        if (pixel != NULL) {
            CVPixelBufferRelease(pixel);
        }
        return -1;
    }
    CVPixelBufferLockBaseAddress(pixel, kCVPixelBufferLock_ReadOnly);
    uint32_t w = (uint32_t)CVPixelBufferGetWidth(pixel);
    uint32_t h = (uint32_t)CVPixelBufferGetHeight(pixel);
    size_t stride = CVPixelBufferGetBytesPerRow(pixel);
    const uint8_t *src = CVPixelBufferGetBaseAddress(pixel);
    int rc = -1;
    if (src != NULL && w > 0 && h > 0) {
        uint8_t *rgba = malloc((size_t)w * h * 4);
        if (rgba != NULL) {
            copy_bgra_to_rgba(src, stride, w, h, rgba);
            *out = rgba;
            *width = w;
            *height = h;
            rc = 0;
        }
    }
    CVPixelBufferUnlockBaseAddress(pixel, kCVPixelBufferLock_ReadOnly);
    CVPixelBufferRelease(pixel);
    return rc;
}

int bwr_capture_display(uint32_t display_id, uint8_t **out, uint32_t *width, uint32_t *height) {
    if (out == NULL || width == NULL || height == NULL) {
        return -1;
    }
    *out = NULL;
    bwr_refresh_displays();
    SCShareableContent *content = shareable_content(0);
    SCDisplay *display = content == nil ? nil : find_display(content, display_id);
    if (display == nil) {
        content = shareable_content(1);
        display = content == nil ? nil : find_display(content, display_id);
    }
    if (display == nil) {
        return -1;
    }
    NSMutableArray<SCWindow *> *mine = [NSMutableArray array];
    pid_t me = [[NSProcessInfo processInfo] processIdentifier];
    for (SCWindow *window in content.windows) {
        if (window.owningApplication.processID == me) {
            [mine addObject:window];
        }
    }
    SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:display excludingWindows:mine];
    SCStreamConfiguration *config = [SCStreamConfiguration new];
    size_t pixel_w = CGDisplayPixelsWide(display_id);
    size_t pixel_h = CGDisplayPixelsHigh(display_id);
    if (pixel_w == 0 || pixel_h == 0) {
        pixel_w = display.width;
        pixel_h = display.height;
    }
    config.width = pixel_w;
    config.height = pixel_h;
    config.showsCursor = YES;
    config.pixelFormat = kCVPixelFormatType_32BGRA;
    int rc = capture_with_screenshot_manager(filter, config, out, width, height);
    if (rc != 0) {
        rc = capture_with_stream(filter, config, out, width, height);
    }
    if (rc != 0) {
        CGImageRef image = CGDisplayCreateImage(display_id);
        rc = image_to_rgba(image, out, width, height);
        if (image != NULL) {
            CGImageRelease(image);
        }
    }
    if (rc != 0) {
        g_content = nil;
    }
    return rc;
}

static void display_reconfigured(CGDirectDisplayID display, CGDisplayChangeSummaryFlags flags, void *user) {
    (void)display;
    (void)user;
    if (flags & kCGDisplayBeginConfigurationFlag) {
        return;
    }
    g_content = nil;
}

void bwr_refresh_displays(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        CGDisplayRegisterReconfigurationCallback(display_reconfigured, NULL);
    });
}

void bwr_free(void *ptr) {
    free(ptr);
}

typedef void (*bwr_quit_fn)(void);

static bwr_quit_fn g_quit = NULL;
static IMP g_original_should_terminate = NULL;
static BOOL g_terminate_deferred = NO;

static NSApplicationTerminateReply bwr_application_should_terminate(id self, SEL sel, NSApplication *sender) {
    if (g_quit != NULL) {
        g_quit();
    }
    if (g_original_should_terminate != NULL) {
        NSApplicationTerminateReply reply =
            ((NSApplicationTerminateReply (*)(id, SEL, NSApplication *))g_original_should_terminate)(self, sel, sender);
        (void)reply;
    }
    g_terminate_deferred = YES;
    return NSTerminateLater;
}

static void install_terminate_hook(void) {
    id delegate = [NSApp delegate];
    if (delegate == nil) {
        return;
    }
    Class cls = [delegate class];
    SEL sel = @selector(applicationShouldTerminate:);
    Method method = class_getInstanceMethod(cls, sel);
    if (method == NULL) {
        class_addMethod(cls, sel, (IMP)bwr_application_should_terminate, "Q@:@");
        return;
    }
    IMP current = method_getImplementation(method);
    if (current == (IMP)bwr_application_should_terminate) {
        return;
    }
    g_original_should_terminate = current;
    method_setImplementation(method, (IMP)bwr_application_should_terminate);
}

void bwr_watch_power_off(bwr_quit_fn callback) {
    if (callback == NULL) {
        return;
    }
    g_quit = callback;
    [[[NSWorkspace sharedWorkspace] notificationCenter]
        addObserverForName:NSWorkspaceWillPowerOffNotification
                    object:nil
                     queue:nil
                usingBlock:^(NSNotification *note) {
                    (void)note;
                    callback();
                }];
    dispatch_async(dispatch_get_main_queue(), ^{
        install_terminate_hook();
    });
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), dispatch_get_main_queue(), ^{
        install_terminate_hook();
    });
}

void bwr_reply_terminate(void) {
    if (!g_terminate_deferred) {
        return;
    }
    g_terminate_deferred = NO;
    [NSApp replyToApplicationShouldTerminate:YES];
}

void *bwr_activity_begin(void) {
    id token = [[NSProcessInfo processInfo]
        beginActivityWithOptions:NSActivityUserInitiatedAllowingIdleSystemSleep
                          reason:@"Recording the screen"];
    return (__bridge_retained void *)token;
}

void bwr_activity_end(void *token) {
    if (token == NULL) {
        return;
    }
    id activity = (__bridge_transfer id)token;
    [[NSProcessInfo processInfo] endActivity:activity];
}

int bwr_macos_major(void) {
    return (int)[[NSProcessInfo processInfo] operatingSystemVersion].majorVersion;
}

int bwr_login_status(void) {
    if (@available(macOS 13.0, *)) {
        SMAppServiceStatus status = [SMAppService mainAppService].status;
        if (status == SMAppServiceStatusEnabled) {
            return 1;
        }
        if (status == SMAppServiceStatusRequiresApproval) {
            return 2;
        }
        return 0;
    }
    return -1;
}

int bwr_login_set(int enabled) {
    if (@available(macOS 13.0, *)) {
        NSError *error = nil;
        BOOL ok = enabled ? [[SMAppService mainAppService] registerAndReturnError:&error]
                          : [[SMAppService mainAppService] unregisterAndReturnError:&error];
        if (!ok) {
            return -1;
        }
        return bwr_login_status();
    }
    return -1;
}
