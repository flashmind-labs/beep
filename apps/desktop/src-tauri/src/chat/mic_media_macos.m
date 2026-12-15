// CoreAudio output/input state and MediaRemote pause/play for desktop voice dictation.
// Uses public CoreAudio process/device properties to detect active playback and Bluetooth
// call-mode transitions, and resolves MediaRemote's Play/Pause commands at runtime.
#import <CoreAudio/CoreAudio.h>
#import <Foundation/Foundation.h>
#import <IOKit/IOKitLib.h>
#import <IOKit/IOMessage.h>
#import <IOKit/pwr_mgt/IOPMLib.h>
#import <dispatch/dispatch.h>
#import <dlfcn.h>
#import <libproc.h>
#import <stdbool.h>
#import <stdint.h>
#import <stdlib.h>
#import <string.h>

#ifndef kAudioHardwarePropertyProcessObjectList
#define kAudioHardwarePropertyProcessObjectList 'prs#'
#endif
#ifndef kAudioProcessPropertyPID
#define kAudioProcessPropertyPID 'ppid'
#endif
#ifndef kAudioProcessPropertyBundleID
#define kAudioProcessPropertyBundleID 'pbid'
#endif
#ifndef kAudioProcessPropertyIsRunningInput
#define kAudioProcessPropertyIsRunningInput 'piri'
#endif
#ifndef kAudioProcessPropertyIsRunningOutput
#define kAudioProcessPropertyIsRunningOutput 'piro'
#endif
#ifndef kAudioDevicePropertyDataSource
#define kAudioDevicePropertyDataSource 'ssrc'
#endif

enum {
    BEEP_OUTPUT_BUILT_IN_SPEAKER = 0,
    BEEP_OUTPUT_EXTERNAL = 1,
    BEEP_OUTPUT_BLUETOOTH = 2,
    BEEP_OUTPUT_UNKNOWN = 3,
};

typedef struct {
    char uid[256];
    uint32_t kind;
    uint32_t sample_rate;
    uint16_t channels;
    bool mic_input_active;
} BeepMacOutputState;

typedef struct {
    char uid[256];
    char name[256];
    char devices[1024];
    int8_t clamshell_closed;
    bool built_in;
} BeepMacInputState;

typedef struct {
    uint32_t object_id;
    int32_t pid;
    int32_t ppid;
    char bundle_id[256];
    bool running_output;
    bool running_input;
    bool has_audio_assertion;
} BeepMacAudioProc;

static bool send_media_remote(uint32_t command) {
    typedef Boolean (*SendCommandFn)(uint32_t, CFDictionaryRef);
    static SendCommandFn send_fn = NULL;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        void *handle = dlopen(
            "/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote",
            RTLD_LAZY | RTLD_LOCAL
        );
        if (handle) {
            send_fn = (SendCommandFn)dlsym(handle, "MRMediaRemoteSendCommand");
        }
    });
    if (!send_fn) return false;
    return send_fn(command, NULL) != 0;
}

static AudioObjectID default_device(AudioObjectPropertySelector selector) {
    AudioObjectID dev = kAudioObjectUnknown;
    UInt32 size = sizeof(dev);
    AudioObjectPropertyAddress addr = {
        selector,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &addr, 0, NULL, &size, &dev) != noErr) {
        return kAudioObjectUnknown;
    }
    return dev;
}

static bool copy_string_prop(AudioObjectID dev, AudioObjectPropertySelector selector, char *buf, size_t cap) {
    if (cap == 0) return false;
    buf[0] = '\0';
    CFStringRef val = NULL;
    UInt32 size = sizeof(val);
    AudioObjectPropertyAddress addr = {
        selector,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    if (AudioObjectGetPropertyData(dev, &addr, 0, NULL, &size, &val) != noErr || !val) {
        return false;
    }
    Boolean ok = CFStringGetCString(val, buf, (CFIndex)cap, kCFStringEncodingUTF8);
    CFRelease(val);
    return ok != 0;
}

static bool copy_device_uid(AudioObjectID dev, char *buf, size_t cap) {
    return copy_string_prop(dev, kAudioDevicePropertyDeviceUID, buf, cap);
}

static bool copy_device_name(AudioObjectID dev, char *buf, size_t cap) {
    return copy_string_prop(dev, kAudioObjectPropertyName, buf, cap);
}

static uint32_t classify_device(AudioObjectID dev, const char *uid) {
    UInt32 transport = 0;
    UInt32 size = sizeof(transport);
    AudioObjectPropertyAddress addr = {
        kAudioDevicePropertyTransportType,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    if (AudioObjectGetPropertyData(dev, &addr, 0, NULL, &size, &transport) != noErr) {
        return BEEP_OUTPUT_UNKNOWN;
    }
    if (transport == kAudioDeviceTransportTypeBluetooth ||
        transport == kAudioDeviceTransportTypeBluetoothLE) {
        return BEEP_OUTPUT_BLUETOOTH;
    }
    if (transport == kAudioDeviceTransportTypeBuiltIn) {
        if (uid && strcasestr(uid, "headphone") != NULL) {
            return BEEP_OUTPUT_EXTERNAL;
        }
        UInt32 source = 0;
        size = sizeof(source);
        AudioObjectPropertyAddress src_addr = {
            kAudioDevicePropertyDataSource,
            kAudioObjectPropertyScopeOutput,
            kAudioObjectPropertyElementMain
        };
        if (AudioObjectGetPropertyData(dev, &src_addr, 0, NULL, &size, &source) == noErr &&
            source == 'hdpn') {
            return BEEP_OUTPUT_EXTERNAL;
        }
        return BEEP_OUTPUT_BUILT_IN_SPEAKER;
    }
    return BEEP_OUTPUT_EXTERNAL;
}

static uint16_t stream_channels(AudioObjectID dev, AudioObjectPropertyScope scope) {
    AudioObjectPropertyAddress addr = {
        kAudioDevicePropertyStreamConfiguration,
        scope,
        kAudioObjectPropertyElementMain
    };
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(dev, &addr, 0, NULL, &size) != noErr ||
        size < sizeof(AudioBufferList)) {
        return 0;
    }
    AudioBufferList *list = (AudioBufferList *)malloc(size);
    if (!list) return 0;
    uint32_t total = 0;
    if (AudioObjectGetPropertyData(dev, &addr, 0, NULL, &size, list) == noErr) {
        for (UInt32 i = 0; i < list->mNumberBuffers; i++) {
            total += list->mBuffers[i].mNumberChannels;
        }
    }
    free(list);
    return total > UINT16_MAX ? UINT16_MAX : (uint16_t)total;
}

static int8_t read_clamshell_closed(void) {
    io_service_t service = IOServiceGetMatchingService(MACH_PORT_NULL, IOServiceMatching("IOPMrootDomain"));
    if (service == IO_OBJECT_NULL) return -1;
    CFTypeRef prop = IORegistryEntryCreateCFProperty(service, CFSTR("AppleClamshellState"), kCFAllocatorDefault, 0);
    IOObjectRelease(service);
    if (!prop) return -1;
    int8_t closed = -1;
    if (CFGetTypeID(prop) == CFBooleanGetTypeID()) {
        closed = CFBooleanGetValue((CFBooleanRef)prop) ? 1 : 0;
    }
    CFRelease(prop);
    return closed;
}

static AudioObjectID *copy_process_list(size_t *out_count) {
    *out_count = 0;
    AudioObjectPropertyAddress addr = {
        kAudioHardwarePropertyProcessObjectList,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    if (!AudioObjectHasProperty(kAudioObjectSystemObject, &addr)) {
        return NULL;
    }
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &addr, 0, NULL, &size) != noErr ||
        size == 0) {
        return NULL;
    }
    AudioObjectID *procs = (AudioObjectID *)malloc(size);
    if (!procs) return NULL;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &addr, 0, NULL, &size, procs) != noErr) {
        free(procs);
        return NULL;
    }
    *out_count = size / sizeof(AudioObjectID);
    return procs;
}

static bool any_input_running(void) {
    size_t count = 0;
    AudioObjectID *procs = copy_process_list(&count);
    if (procs) {
        bool active = false;
        AudioObjectPropertyAddress addr = {
            kAudioProcessPropertyIsRunningInput,
            kAudioObjectPropertyScopeGlobal,
            kAudioObjectPropertyElementMain
        };
        for (size_t i = 0; i < count; i++) {
            UInt32 running = 0;
            UInt32 size = sizeof(running);
            if (AudioObjectGetPropertyData(procs[i], &addr, 0, NULL, &size, &running) == noErr &&
                running != 0) {
                active = true;
                break;
            }
        }
        free(procs);
        return active;
    }

    AudioObjectID in_dev = default_device(kAudioHardwarePropertyDefaultInputDevice);
    if (in_dev == kAudioObjectUnknown) return false;
    UInt32 running = 0;
    UInt32 size = sizeof(running);
    AudioObjectPropertyAddress addr = {
        kAudioDevicePropertyDeviceIsRunningSomewhere,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    return AudioObjectGetPropertyData(in_dev, &addr, 0, NULL, &size, &running) == noErr &&
           running != 0;
}

bool beep_macos_output_state(BeepMacOutputState *out) {
    if (!out) return false;
    memset(out, 0, sizeof(*out));

    AudioObjectID dev = default_device(kAudioHardwarePropertyDefaultOutputDevice);
    if (dev == kAudioObjectUnknown) return false;

    copy_device_uid(dev, out->uid, sizeof(out->uid));
    out->kind = classify_device(dev, out->uid);

    Float64 rate = 0.0;
    UInt32 size = sizeof(rate);
    AudioObjectPropertyAddress rate_addr = {
        kAudioDevicePropertyNominalSampleRate,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    if (AudioObjectGetPropertyData(dev, &rate_addr, 0, NULL, &size, &rate) == noErr && rate > 0.0) {
        out->sample_rate = (uint32_t)(rate + 0.5);
    }
    out->channels = stream_channels(dev, kAudioObjectPropertyScopeOutput);
    out->mic_input_active = any_input_running();
    return true;
}

bool beep_macos_input_state(BeepMacInputState *out) {
    if (!out) return false;
    memset(out, 0, sizeof(*out));
    out->clamshell_closed = read_clamshell_closed();

    AudioObjectPropertyAddress devs_addr = {
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    UInt32 devs_size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &devs_addr, 0, NULL, &devs_size) == noErr &&
        devs_size > 0) {
        AudioObjectID *devs = (AudioObjectID *)malloc(devs_size);
        if (devs) {
            if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &devs_addr, 0, NULL, &devs_size, devs) == noErr) {
                size_t count = devs_size / sizeof(AudioObjectID);
                size_t used = 0;
                for (size_t i = 0; i < count; i++) {
                    UInt32 alive = 1;
                    UInt32 alive_size = sizeof(alive);
                    AudioObjectPropertyAddress alive_addr = {
                        kAudioDevicePropertyDeviceIsAlive,
                        kAudioObjectPropertyScopeGlobal,
                        kAudioObjectPropertyElementMain
                    };
                    if (AudioObjectGetPropertyData(devs[i], &alive_addr, 0, NULL, &alive_size, &alive) == noErr &&
                        alive == 0) {
                        continue;
                    }
                    if (stream_channels(devs[i], kAudioObjectPropertyScopeInput) == 0) continue;
                    char label[256];
                    if (!copy_device_name(devs[i], label, sizeof(label)) || label[0] == '\0') continue;
                    size_t n = strlen(label);
                    size_t need = (used > 0 ? 1 : 0) + n;
                    if (used + need >= sizeof(out->devices)) break;
                    if (used > 0) out->devices[used++] = '\n';
                    memcpy(out->devices + used, label, n);
                    used += n;
                    out->devices[used] = '\0';
                }
            }
            free(devs);
        }
    }

    AudioObjectID dev = default_device(kAudioHardwarePropertyDefaultInputDevice);
    if (dev == kAudioObjectUnknown) return true;

    if (!copy_device_uid(dev, out->uid, sizeof(out->uid)) || out->uid[0] == '\0') return false;
    copy_device_name(dev, out->name, sizeof(out->name));

    UInt32 transport = 0;
    UInt32 size = sizeof(transport);
    AudioObjectPropertyAddress tr_addr = {
        kAudioDevicePropertyTransportType,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    if (AudioObjectGetPropertyData(dev, &tr_addr, 0, NULL, &size, &transport) == noErr) {
        out->built_in = (transport == kAudioDeviceTransportTypeBuiltIn);
    }
    return true;
}

bool beep_macos_device_present(const char *uid) {
    if (!uid || uid[0] == '\0') return false;
    AudioObjectPropertyAddress addr = {
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &addr, 0, NULL, &size) != noErr ||
        size == 0) {
        return false;
    }
    AudioObjectID *devs = (AudioObjectID *)malloc(size);
    if (!devs) return false;
    bool found = false;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &addr, 0, NULL, &size, devs) == noErr) {
        size_t count = size / sizeof(AudioObjectID);
        for (size_t i = 0; i < count; i++) {
            UInt32 alive = 0;
            UInt32 alive_size = sizeof(alive);
            AudioObjectPropertyAddress alive_addr = {
                kAudioDevicePropertyDeviceIsAlive,
                kAudioObjectPropertyScopeGlobal,
                kAudioObjectPropertyElementMain
            };
            if (AudioObjectGetPropertyData(devs[i], &alive_addr, 0, NULL, &alive_size, &alive) == noErr &&
                alive == 0) {
                continue;
            }
            char candidate[256];
            if (copy_device_uid(devs[i], candidate, sizeof(candidate)) &&
                strcmp(candidate, uid) == 0) {
                found = true;
                break;
            }
        }
    }
    free(devs);
    return found;
}

static pid_t parent_pid(pid_t pid) {
    if (pid <= 0) return 0;
    struct proc_bsdshortinfo info;
    if (proc_pidinfo(pid, PROC_PIDT_SHORTBSDINFO, 0, &info, (int)sizeof(info)) != (int)sizeof(info)) {
        return 0;
    }
    return (pid_t)info.pbsi_ppid;
}

// Returns the set of PIDs currently holding a "Playing audio" power assertion.
// Chromium and Electron browsers acquire this assertion on the main browser process
// while audible playback is active and release it when paused, even though their
// CoreAudio helper stream stays open for ~10 seconds after pause.
static NSSet<NSNumber *> *copy_playing_audio_pids(void) {
    CFDictionaryRef raw = NULL;
    if (IOPMCopyAssertionsByProcess(&raw) != kIOReturnSuccess || !raw) {
        return nil;
    }
    NSDictionary *by_proc = (__bridge_transfer NSDictionary *)raw;
    NSMutableSet<NSNumber *> *pids = [NSMutableSet set];
    for (NSNumber *pid in by_proc) {
        NSArray *assertions = by_proc[pid];
        if (![assertions isKindOfClass:[NSArray class]]) continue;
        for (NSDictionary *entry in assertions) {
            if (![entry isKindOfClass:[NSDictionary class]]) continue;
            NSString *name = entry[@"AssertName"];
            if (![name isKindOfClass:[NSString class]] ||
                ![name isEqualToString:@"Playing audio"]) {
                continue;
            }
            [pids addObject:pid];
            NSNumber *on_behalf = entry[@"AssertionOnBehalfOfPID"];
            if ([on_behalf isKindOfClass:[NSNumber class]]) {
                [pids addObject:on_behalf];
            }
        }
    }
    return pids;
}

bool beep_macos_audio_processes(BeepMacAudioProc *out, size_t cap, size_t *out_len) {
    if (out_len) *out_len = 0;
    size_t count = 0;
    AudioObjectID *procs = copy_process_list(&count);
    if (!procs) {
        return false;
    }
    if (out_len) *out_len = count;
    if (!out || cap == 0 || count == 0) {
        free(procs);
        return true;
    }

    @autoreleasepool {
        NSSet<NSNumber *> *playing_pids = copy_playing_audio_pids();
        AudioObjectPropertyAddress out_addr = {
            kAudioProcessPropertyIsRunningOutput,
            kAudioObjectPropertyScopeGlobal,
            kAudioObjectPropertyElementMain
        };
        AudioObjectPropertyAddress in_addr = {
            kAudioProcessPropertyIsRunningInput,
            kAudioObjectPropertyScopeGlobal,
            kAudioObjectPropertyElementMain
        };
        AudioObjectPropertyAddress pid_addr = {
            kAudioProcessPropertyPID,
            kAudioObjectPropertyScopeGlobal,
            kAudioObjectPropertyElementMain
        };

        size_t limit = count < cap ? count : cap;
        for (size_t i = 0; i < limit; i++) {
            BeepMacAudioProc *dst = &out[i];
            memset(dst, 0, sizeof(*dst));
            dst->object_id = procs[i];

            pid_t pid = 0;
            UInt32 size = sizeof(pid);
            if (AudioObjectGetPropertyData(procs[i], &pid_addr, 0, NULL, &size, &pid) == noErr &&
                pid > 0) {
                dst->pid = (int32_t)pid;
                dst->ppid = (int32_t)parent_pid(pid);
            }

            UInt32 running_out = 0;
            size = sizeof(running_out);
            if (AudioObjectGetPropertyData(procs[i], &out_addr, 0, NULL, &size, &running_out) == noErr) {
                dst->running_output = running_out != 0;
            }

            UInt32 running_in = 0;
            size = sizeof(running_in);
            if (AudioObjectGetPropertyData(procs[i], &in_addr, 0, NULL, &size, &running_in) == noErr) {
                dst->running_input = running_in != 0;
            }

            copy_string_prop(procs[i], kAudioProcessPropertyBundleID, dst->bundle_id, sizeof(dst->bundle_id));

            if (playing_pids && dst->pid > 0) {
                dst->has_audio_assertion =
                    [playing_pids containsObject:@(dst->pid)] ||
                    (dst->ppid > 1 && [playing_pids containsObject:@(dst->ppid)]);
            }
        }
    }

    free(procs);
    return true;
}

bool beep_macos_default_output_running(void) {
    AudioObjectID dev = default_device(kAudioHardwarePropertyDefaultOutputDevice);
    if (dev == kAudioObjectUnknown) return false;
    UInt32 running = 0;
    UInt32 size = sizeof(running);
    AudioObjectPropertyAddress addr = {
        kAudioDevicePropertyDeviceIsRunningSomewhere,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    return AudioObjectGetPropertyData(dev, &addr, 0, NULL, &size, &running) == noErr &&
           running != 0;
}

bool beep_macos_send_media_command(bool play) {
    // kMRPlay = 0, kMRPause = 1
    return send_media_remote(play ? 0 : 1);
}

typedef struct {
    AudioObjectID object;
    AudioObjectPropertyAddress addr;
} WatchedProp;

typedef struct {
    dispatch_queue_t queue;
    AudioObjectPropertyListenerBlock block;
    WatchedProp *entries;
    size_t count;
    size_t cap;
    IONotificationPortRef io_port;
    io_object_t clamshell_notifier;
    void (*callback)(void *);
    void *ctx;
} BeepAudioWatcher;

static void clamshell_changed(void *refcon, io_service_t service, natural_t message_type, void *message_arg) {
    (void)service;
    (void)message_type;
    (void)message_arg;
    BeepAudioWatcher *w = (BeepAudioWatcher *)refcon;
    if (w && w->callback) {
        w->callback(w->ctx);
    }
}

static void watch_add(BeepAudioWatcher *w, AudioObjectID obj, AudioObjectPropertySelector sel, AudioObjectPropertyScope scope) {
    if (obj == kAudioObjectUnknown) return;
    AudioObjectPropertyAddress addr = { sel, scope, kAudioObjectPropertyElementMain };
    if (!AudioObjectHasProperty(obj, &addr)) return;
    if (w->count == w->cap) {
        size_t next_cap = w->cap == 0 ? 16 : w->cap * 2;
        WatchedProp *grown = (WatchedProp *)realloc(w->entries, next_cap * sizeof(WatchedProp));
        if (!grown) return;
        w->entries = grown;
        w->cap = next_cap;
    }
    if (AudioObjectAddPropertyListenerBlock(obj, &addr, w->queue, w->block) == noErr) {
        w->entries[w->count++] = (WatchedProp){ obj, addr };
    }
}

void *beep_macos_watch_start(void (*callback)(void *), void *ctx) {
    if (!callback) return NULL;
    BeepAudioWatcher *w = (BeepAudioWatcher *)calloc(1, sizeof(BeepAudioWatcher));
    if (!w) return NULL;

    w->callback = callback;
    w->ctx = ctx;
    w->queue = dispatch_queue_create("com.flashmind.beep.mic-media", DISPATCH_QUEUE_SERIAL);
    w->block = ^(UInt32 count, const AudioObjectPropertyAddress *addresses) {
        (void)count;
        (void)addresses;
        callback(ctx);
    };

    io_service_t pm_root = IOServiceGetMatchingService(MACH_PORT_NULL, IOServiceMatching("IOPMrootDomain"));
    if (pm_root != IO_OBJECT_NULL) {
        IONotificationPortRef port = IONotificationPortCreate(MACH_PORT_NULL);
        if (port) {
            IONotificationPortSetDispatchQueue(port, w->queue);
            io_object_t notifier = IO_OBJECT_NULL;
            if (IOServiceAddInterestNotification(port, pm_root, kIOGeneralInterest, clamshell_changed, w, &notifier) == KERN_SUCCESS) {
                w->io_port = port;
                w->clamshell_notifier = notifier;
            } else {
                IONotificationPortSetDispatchQueue(port, NULL);
                IONotificationPortDestroy(port);
            }
        }
        IOObjectRelease(pm_root);
    }

    watch_add(w, kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyScopeGlobal);
    watch_add(w, kAudioObjectSystemObject, kAudioHardwarePropertyDefaultInputDevice, kAudioObjectPropertyScopeGlobal);
    watch_add(w, kAudioObjectSystemObject, kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal);
    watch_add(w, kAudioObjectSystemObject, kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyScopeGlobal);

    AudioObjectPropertyAddress devs_addr = {
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &devs_addr, 0, NULL, &size) == noErr &&
        size > 0) {
        AudioObjectID *devs = (AudioObjectID *)malloc(size);
        if (devs) {
            if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &devs_addr, 0, NULL, &size, devs) == noErr) {
                size_t dev_count = size / sizeof(AudioObjectID);
                for (size_t i = 0; i < dev_count; i++) {
                    watch_add(w, devs[i], kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal);
                    watch_add(w, devs[i], kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeOutput);
                    watch_add(w, devs[i], kAudioDevicePropertyDeviceHasChanged, kAudioObjectPropertyScopeGlobal);
                    watch_add(w, devs[i], kAudioDevicePropertyDeviceIsAlive, kAudioObjectPropertyScopeGlobal);
                    watch_add(w, devs[i], kAudioDevicePropertyDeviceIsRunningSomewhere, kAudioObjectPropertyScopeGlobal);
                }
            }
            free(devs);
        }
    }

    size_t proc_count = 0;
    AudioObjectID *procs = copy_process_list(&proc_count);
    if (procs) {
        for (size_t i = 0; i < proc_count; i++) {
            watch_add(w, procs[i], kAudioProcessPropertyIsRunningInput, kAudioObjectPropertyScopeGlobal);
        }
        free(procs);
    }

    return w;
}

void beep_macos_watch_stop(void *raw) {
    if (!raw) return;
    BeepAudioWatcher *w = (BeepAudioWatcher *)raw;
    for (size_t i = 0; i < w->count; i++) {
        AudioObjectRemovePropertyListenerBlock(w->entries[i].object, &w->entries[i].addr, w->queue, w->block);
    }
    if (w->clamshell_notifier != IO_OBJECT_NULL) {
        IOObjectRelease(w->clamshell_notifier);
        w->clamshell_notifier = IO_OBJECT_NULL;
    }
    if (w->io_port) {
        IONotificationPortSetDispatchQueue(w->io_port, NULL);
        IONotificationPortDestroy(w->io_port);
        w->io_port = NULL;
    }
    // Drain any in-flight callback before returning so `ctx` can be freed safely.
    dispatch_sync(w->queue, ^{});
    free(w->entries);
    w->block = nil;
    w->queue = nil;
    free(w);
}
