/* Drives the bridge the way Soloist does, compiled against PulseAudio's own headers.
 *
 * usage: client <libpulse.so> <scenario>
 */
#include <dirent.h>
#include <dlfcn.h>
#include <malloc.h>
#include <math.h>
#include <pthread.h>
#include <pulse/pulseaudio.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define CHECK(ok) do { if (!(ok)) { fprintf(stderr, "failed at line %d: %s\n", __LINE__, #ok); exit(1); } } while (0)
#define FUNCTIONS(X) \
    X(pa_threaded_mainloop_new) X(pa_threaded_mainloop_start) X(pa_threaded_mainloop_stop) \
    X(pa_threaded_mainloop_free) X(pa_threaded_mainloop_lock) X(pa_threaded_mainloop_unlock) \
    X(pa_threaded_mainloop_wait) X(pa_threaded_mainloop_signal) X(pa_threaded_mainloop_get_api) \
    X(pa_context_new) X(pa_context_connect) X(pa_context_disconnect) X(pa_context_unref) X(pa_context_errno) \
    X(pa_context_get_state) X(pa_context_set_state_callback) X(pa_context_set_subscribe_callback) \
    X(pa_context_subscribe) X(pa_context_get_sink_input_info) X(pa_context_set_sink_input_volume) \
    X(pa_stream_new) X(pa_stream_new_with_proplist) X(pa_stream_connect_playback) \
    X(pa_stream_set_state_callback) X(pa_stream_set_started_callback) X(pa_stream_set_underflow_callback) \
    X(pa_stream_get_state) X(pa_stream_get_index) X(pa_stream_writable_size) X(pa_stream_write) \
    X(pa_stream_cork) X(pa_stream_is_corked) X(pa_stream_flush) X(pa_stream_update_timing_info) \
    X(pa_stream_get_timing_info) X(pa_stream_disconnect) X(pa_stream_unref) X(pa_operation_get_state) \
    X(pa_operation_unref) X(pa_proplist_new) X(pa_proplist_sets) X(pa_proplist_free) X(pa_cvolume_set) \
    X(pa_cvolume_avg) X(pa_gettimeofday) X(pa_timeval_diff) X(pa_usec_to_bytes) X(pa_strerror)
#define DECLARE(name) static typeof(&name) p_##name;
#define LOAD(name) CHECK(p_##name = (typeof(&name))dlsym(lib, #name));
FUNCTIONS(DECLARE)

static pa_threaded_mainloop *loop;
static int started, underflows, events, infos;
static pa_sink_input_info last;

static void on_context(pa_context *c, void *d) { (void)c; (void)d; p_pa_threaded_mainloop_signal(loop, 0); }
static void on_stream(pa_stream *s, void *d) { (void)s; (void)d; p_pa_threaded_mainloop_signal(loop, 0); }
static void on_started(pa_stream *s, void *d) { (void)s; (void)d; started++; p_pa_threaded_mainloop_signal(loop, 0); }
static void on_underflow(pa_stream *s, void *d) { (void)s; (void)d; underflows++; p_pa_threaded_mainloop_signal(loop, 0); }
static void on_done(pa_stream *s, int ok, void *d) { (void)s; CHECK(ok); (*(int *)d)++; p_pa_threaded_mainloop_signal(loop, 0); }
static void on_volume(pa_context *c, int ok, void *d) { (void)c; CHECK(ok); (*(int *)d)++; p_pa_threaded_mainloop_signal(loop, 0); }
static void on_event(pa_context *c, pa_subscription_event_type_t t, uint32_t i, void *d) {
    (void)c; (void)i; (void)d;
    CHECK((t & PA_SUBSCRIPTION_EVENT_FACILITY_MASK) == PA_SUBSCRIPTION_EVENT_SINK_INPUT);
    CHECK((t & PA_SUBSCRIPTION_EVENT_TYPE_MASK) == PA_SUBSCRIPTION_EVENT_CHANGE);
    events++; p_pa_threaded_mainloop_signal(loop, 0);
}
static void on_info(pa_context *c, const pa_sink_input_info *i, int eol, void *d) {
    (void)c; (void)d;
    if (!eol) last = *i;
    infos++; p_pa_threaded_mainloop_signal(loop, 0);
}

static void tone(void) {
    CHECK(p_pa_strerror(PA_ERR_CONNECTIONREFUSED));
    pa_sample_spec spec = { .format = PA_SAMPLE_FLOAT32LE, .rate = 44100, .channels = 2 };
    CHECK(p_pa_usec_to_bytes(1000000, &spec) == 44100 * 8);

    loop = p_pa_threaded_mainloop_new();
    pa_context *context = p_pa_context_new(p_pa_threaded_mainloop_get_api(loop), "test");
    p_pa_context_set_state_callback(context, on_context, NULL);
    p_pa_context_set_subscribe_callback(context, on_event, NULL);
    CHECK(p_pa_context_connect(context, NULL, PA_CONTEXT_NOFLAGS, NULL) == 0);
    CHECK(p_pa_threaded_mainloop_start(loop) == 0);
    p_pa_threaded_mainloop_lock(loop);
    while (p_pa_context_get_state(context) != PA_CONTEXT_READY) p_pa_threaded_mainloop_wait(loop);
    p_pa_operation_unref(p_pa_context_subscribe(context, PA_SUBSCRIPTION_MASK_SINK_INPUT, NULL, NULL));

    pa_proplist *properties = p_pa_proplist_new();
    CHECK(p_pa_proplist_sets(properties, "media.role", "music") == 0);
    pa_stream *stream = p_pa_stream_new_with_proplist(context, "music", &spec, NULL, properties);
    p_pa_proplist_free(properties);
    CHECK(stream);
    p_pa_stream_set_state_callback(stream, on_stream, NULL);
    p_pa_stream_set_started_callback(stream, on_started, NULL);
    p_pa_stream_set_underflow_callback(stream, on_underflow, NULL);
    pa_buffer_attr buffer = { .maxlength = -1, .tlength = 44100 * 8 / 5, .prebuf = -1, .minreq = -1, .fragsize = -1 };
    CHECK(p_pa_stream_connect_playback(stream, NULL, &buffer, PA_STREAM_START_CORKED, NULL, NULL) == 0);
    while (p_pa_stream_get_state(stream) != PA_STREAM_READY) {
        CHECK(p_pa_stream_get_state(stream) == PA_STREAM_CREATING);
        p_pa_threaded_mainloop_wait(loop);
    }
    CHECK(p_pa_stream_is_corked(stream) == 1);
    int corks = 0;
    p_pa_operation_unref(p_pa_stream_cork(stream, 0, on_done, &corks));
    while (!corks) p_pa_threaded_mainloop_wait(loop);

    const int total = 44100;
    int sent = 0;
    while (sent < total) {
        size_t room = p_pa_stream_writable_size(stream);
        CHECK(room <= buffer.tlength && room % 8 == 0);
        int frames = room / 8 < 441 ? (int)(room / 8) : 441;
        if (frames > total - sent) frames = total - sent;
        if (frames == 0) {
            p_pa_threaded_mainloop_unlock(loop); usleep(2000); p_pa_threaded_mainloop_lock(loop);
            continue;
        }
        float block[882];
        for (int i = 0; i < frames; i++)
            block[2 * i] = block[2 * i + 1] = (float)(0.5 * sin(2 * M_PI * 441 * (sent + i) / 44100));
        CHECK(p_pa_stream_write(stream, block, frames * 8, NULL, 0, PA_SEEK_RELATIVE) == 0);
        sent += frames;
    }
    while (p_pa_stream_get_timing_info(stream)->read_index < total * 8 || !underflows)
        p_pa_threaded_mainloop_wait(loop);
    CHECK(started >= 1);

    int updates = 0;
    pa_operation *update = p_pa_stream_update_timing_info(stream, on_done, &updates);
    while (p_pa_operation_get_state(update) == PA_OPERATION_RUNNING && !updates) p_pa_threaded_mainloop_wait(loop);
    p_pa_operation_unref(update);
    const pa_timing_info *timing = p_pa_stream_get_timing_info(stream);
    CHECK(timing->write_index == total * 8 && timing->read_index == total * 8);
    CHECK(timing->sink_usec == 250000 && !timing->write_index_corrupt && !timing->read_index_corrupt);
    struct timeval clock;
    CHECK(p_pa_gettimeofday(&clock) == &clock);
    CHECK(p_pa_timeval_diff(&clock, &timing->timestamp) < 5000000);

    pa_cvolume volume;
    CHECK(p_pa_cvolume_set(&volume, 2, PA_VOLUME_NORM / 2) == &volume);
    CHECK(p_pa_cvolume_avg(&volume) == PA_VOLUME_NORM / 2);
    int changes = 0;
    p_pa_operation_unref(p_pa_context_set_sink_input_volume(context, p_pa_stream_get_index(stream), &volume, on_volume, &changes));
    while (!changes || !events) p_pa_threaded_mainloop_wait(loop);
    p_pa_operation_unref(p_pa_context_get_sink_input_info(context, p_pa_stream_get_index(stream), on_info, NULL));
    while (infos < 2) p_pa_threaded_mainloop_wait(loop);
    CHECK(p_pa_cvolume_avg(&last.volume) == PA_VOLUME_NORM / 2);
    CHECK(last.sample_spec.rate == 44100 && last.has_volume == 1 && last.volume_writable == 1 && last.corked == 0);
    CHECK(last.sink_usec == 250000);

    p_pa_operation_unref(p_pa_stream_cork(stream, 1, on_done, &corks));
    while (corks < 2) p_pa_threaded_mainloop_wait(loop);
    float unheard[882] = { 1 };
    CHECK(p_pa_stream_write(stream, unheard, sizeof unheard, NULL, 0, PA_SEEK_RELATIVE) == 0);
    int flushes = 0;
    p_pa_operation_unref(p_pa_stream_flush(stream, on_done, &flushes));
    while (!flushes) p_pa_threaded_mainloop_wait(loop);
    CHECK(p_pa_stream_get_timing_info(stream)->write_index == total * 8);

    CHECK(p_pa_stream_disconnect(stream) == 0);
    p_pa_stream_unref(stream);
    p_pa_context_disconnect(context);
    p_pa_context_unref(context);
    p_pa_threaded_mainloop_unlock(loop);
    p_pa_threaded_mainloop_stop(loop);
    p_pa_threaded_mainloop_free(loop);
    CHECK(p_pa_context_errno(NULL) != 0);
}

/* What the caller hands to every callback. Once `gone`, a callback would touch freed memory. */
struct owner { int gone, context, stream, started, underflows, done, events; };

static struct owner *living(void *data) {
    struct owner *owner = data;
    CHECK(!owner->gone);
    p_pa_threaded_mainloop_signal(loop, 0);
    return owner;
}
static void context_changed(pa_context *c, void *d) { (void)c; living(d)->context++; }
static void context_event(pa_context *c, pa_subscription_event_type_t t, uint32_t i, void *d) {
    (void)c; (void)t; (void)i; living(d)->events++;
}
static void context_done(pa_context *c, int ok, void *d) { (void)c; (void)ok; living(d)->done++; }
static void context_info(pa_context *c, const pa_sink_input_info *i, int eol, void *d) {
    (void)c; (void)i; (void)eol; living(d)->done++;
}
static void stream_changed(pa_stream *s, void *d) { (void)s; living(d)->stream++; }
static void stream_started(pa_stream *s, void *d) { (void)s; living(d)->started++; }
static void stream_underflow(pa_stream *s, void *d) { (void)s; living(d)->underflows++; }
static void stream_done(pa_stream *s, int ok, void *d) { (void)s; (void)ok; living(d)->done++; }

static const pa_sample_spec music = { .format = PA_SAMPLE_S16LE, .rate = 44100, .channels = 2 };
enum { FRAME = 4 };
static pa_context *context;
static pa_stream *stream;
static struct owner *owner;
static int frees;
static void freed(void *data) { (void)data; frees++; }

static void lock(void) { p_pa_threaded_mainloop_lock(loop); }
static void unlock(void) { p_pa_threaded_mainloop_unlock(loop); }
static void wait(void) { p_pa_threaded_mainloop_wait(loop); }
static void pass(int milliseconds) { unlock(); usleep(milliseconds * 1000); lock(); }

static double seconds(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return now.tv_sec + now.tv_nsec / 1e9;
}

/* Waits for something the main loop brings about, for as long as a busy machine may need. */
#define EVENTUALLY(ok) do { double end = seconds() + 10; while (!(ok)) { CHECK(seconds() < end && #ok); pass(2); } } while (0)

static int entries(const char *folder) {
    int count = -2; /* "." and ".." */
    DIR *open = opendir(folder);
    CHECK(open);
    while (readdir(open)) count++;
    closedir(open);
    return count;
}

/* Leaves the lock held, with a ready and uncorked stream. */
static void begin(uint32_t target) {
    owner = calloc(1, sizeof *owner);
    loop = p_pa_threaded_mainloop_new();
    context = p_pa_context_new(p_pa_threaded_mainloop_get_api(loop), "test");
    p_pa_context_set_state_callback(context, context_changed, owner);
    p_pa_context_set_subscribe_callback(context, context_event, owner);
    CHECK(p_pa_context_connect(context, NULL, PA_CONTEXT_NOFLAGS, NULL) == 0);
    CHECK(p_pa_threaded_mainloop_start(loop) == 0);
    lock();
    while (p_pa_context_get_state(context) != PA_CONTEXT_READY) wait();
    stream = p_pa_stream_new(context, "music", &music, NULL);
    p_pa_stream_set_state_callback(stream, stream_changed, owner);
    p_pa_stream_set_started_callback(stream, stream_started, owner);
    p_pa_stream_set_underflow_callback(stream, stream_underflow, owner);
    pa_buffer_attr buffer = { .maxlength = -1, .tlength = target, .prebuf = 0, .minreq = -1, .fragsize = -1 };
    CHECK(p_pa_stream_connect_playback(stream, NULL, &buffer, 0, NULL, NULL) == 0);
    while (p_pa_stream_get_state(stream) != PA_STREAM_READY) wait();
}

static void end(void) {
    p_pa_context_unref(context);
    unlock();
    p_pa_threaded_mainloop_free(loop);
    free(owner);
}

static int play(int frames, int16_t sample) {
    static int16_t block[2 * 44100];
    CHECK(frames <= 44100);
    for (int i = 0; i < 2 * frames; i++) block[i] = sample;
    return p_pa_stream_write(stream, block, frames * FRAME, freed, 0, PA_SEEK_RELATIVE);
}

static void drop(pa_operation *operation) { CHECK(operation); p_pa_operation_unref(operation); }

/* Everything that can be waiting for the main loop. The pause lets the loop pick up the first one. */
static pa_operation *ask_for_everything(void) {
    pa_cvolume volume;
    p_pa_cvolume_set(&volume, 2, PA_VOLUME_NORM);
    uint32_t index = p_pa_stream_get_index(stream);
    pa_operation *first = p_pa_stream_cork(stream, 0, stream_done, owner);
    drop(p_pa_stream_update_timing_info(stream, stream_done, owner));
    drop(p_pa_context_subscribe(context, PA_SUBSCRIPTION_MASK_ALL, context_done, owner));
    drop(p_pa_context_set_sink_input_volume(context, index, &volume, context_done, owner));
    drop(p_pa_context_get_sink_input_info(context, index, context_info, owner));
    CHECK(play(441, 0) == 0);
    usleep(50000);
    CHECK(p_pa_operation_get_state(first) == PA_OPERATION_RUNNING);
    return first;
}

/* Real libpulse returns an error before it takes ownership of the data. */
static void refused_write(void) {
    begin(44100);
    CHECK(play(441, 0) == 0 && frees == 1);
    int16_t block[4] = { 0 };
    CHECK(p_pa_stream_write(stream, block, 3, freed, 0, PA_SEEK_RELATIVE) == -PA_ERR_INVALID);
    CHECK(p_pa_context_errno(context) == PA_ERR_INVALID && frees == 1);
    CHECK(p_pa_stream_write(stream, block, 4, freed, 0, 99) == -PA_ERR_INVALID && frees == 1);
    pa_stream *early = p_pa_stream_new(context, "early", &music, NULL);
    CHECK(p_pa_stream_write(early, block, 4, freed, 0, PA_SEEK_RELATIVE) == -PA_ERR_BADSTATE);
    CHECK(p_pa_context_errno(context) == PA_ERR_BADSTATE && frees == 1);
    CHECK(!p_pa_stream_cork(early, 1, NULL, NULL) && !p_pa_stream_flush(early, NULL, NULL));
    p_pa_stream_unref(early);
    p_pa_context_disconnect(context);
    CHECK(play(441, 0) < 0 && frees == 1);
    p_pa_stream_unref(stream);
    end();
}

/* Disconnecting reports the end at once and cancels the rest. */
static void context_ends(void) {
    begin(44100);
    struct owner before = *owner;
    pa_operation *first = ask_for_everything();
    p_pa_context_disconnect(context);
    CHECK(owner->context == before.context + 1 && p_pa_context_get_state(context) == PA_CONTEXT_TERMINATED);
    CHECK(owner->stream == before.stream + 1 && p_pa_stream_get_state(stream) == PA_STREAM_TERMINATED);
    CHECK(owner->done == before.done && p_pa_operation_get_state(first) == PA_OPERATION_CANCELED);
    owner->gone = 1;
    p_pa_operation_unref(first);
    p_pa_context_disconnect(context);
    CHECK(!p_pa_stream_cork(stream, 1, stream_done, owner));
    CHECK(!p_pa_context_subscribe(context, PA_SUBSCRIPTION_MASK_ALL, context_done, owner));
    CHECK(p_pa_stream_disconnect(stream) < 0);
    pass(50);
    p_pa_stream_unref(stream);
    end();
}

/* A stream's own end is only reported from the main loop. */
static void stream_ends(void) {
    begin(44100);
    struct owner before = *owner;
    pa_operation *first = ask_for_everything();
    CHECK(p_pa_stream_disconnect(stream) == 0);
    CHECK(p_pa_operation_get_state(first) == PA_OPERATION_CANCELED);
    CHECK(owner->stream == before.stream);
    EVENTUALLY(p_pa_stream_get_state(stream) == PA_STREAM_TERMINATED);
    pass(50);
    CHECK(owner->stream == before.stream + 1 && owner->started == before.started);
    CHECK(owner->done > before.done);
    p_pa_operation_unref(first);
    p_pa_stream_unref(stream);
    p_pa_context_disconnect(context);
    end();
}

/* The caller lets go without disconnecting anything. */
static void unref_ends(void) {
    begin(44100);
    int threads = entries("/proc/self/task"), files = entries("/proc/self/fd");
    p_pa_context_set_state_callback(context, NULL, NULL);
    p_pa_context_set_subscribe_callback(context, NULL, NULL);
    p_pa_operation_unref(p_pa_stream_update_timing_info(stream, stream_done, owner));
    CHECK(play(441, 0) == 0);
    usleep(50000);
    p_pa_stream_unref(stream);
    owner->gone = 1;
    pass(50);
    EVENTUALLY(entries("/proc/self/task") == threads - 1 && entries("/proc/self/fd") == files - 1);
    owner->gone = 0;
    drop(p_pa_context_subscribe(context, PA_SUBSCRIPTION_MASK_ALL, context_done, owner));
    owner->gone = 1;
    p_pa_context_unref(context);
    pass(50);
    unlock();
    p_pa_threaded_mainloop_free(loop);
    free(owner);
}

/* A stopped main loop runs nothing more. What was still to happen is not left behind either. */
static void loop_stops(void) {
    begin(44100);
    unlock();
    p_pa_threaded_mainloop_stop(loop);
    lock();
    drop(p_pa_stream_update_timing_info(stream, stream_done, owner));
    drop(p_pa_context_subscribe(context, PA_SUBSCRIPTION_MASK_ALL, context_done, owner));
    pass(50);
    CHECK(owner->done == 0);
    p_pa_context_disconnect(context);
    owner->gone = 1;
    p_pa_stream_unref(stream);
    end();
}

/* The app takes the last sound only after the pause. Resuming has to report that it ran out. */
static void runs_out_while_paused(void) {
    begin(44100);
    CHECK(play(441, 0) == 0);
    pass(50);
    drop(p_pa_stream_cork(stream, 1, NULL, NULL));
    EVENTUALLY(p_pa_stream_get_timing_info(stream)->read_index == 441 * FRAME);
    pass(20);
    CHECK(owner->underflows == 0);
    drop(p_pa_stream_cork(stream, 0, NULL, NULL));
    EVENTUALLY(owner->underflows == 1);
    CHECK(owner->started == 1);
    p_pa_context_disconnect(context);
    p_pa_stream_unref(stream);
    end();
}

/* run.py checks that no sound follows a pause and that none from before a flush follows it. */
static void pauses_and_flushes(void) {
    begin(4096 * FRAME);
    for (int round = 0; round < 400; round++) {
        drop(p_pa_stream_cork(stream, 0, NULL, NULL));
        while (p_pa_stream_writable_size(stream) < 1024 * FRAME) pass(1);
        CHECK(play(1024, round) == 0);
        if (round % 4) pass(0);
        if (round % 3) {
            drop(p_pa_stream_cork(stream, 1, NULL, NULL));
            CHECK(play(512, round) == 0);
        }
        drop(p_pa_stream_flush(stream, NULL, NULL));
        const pa_timing_info *timing = p_pa_stream_get_timing_info(stream);
        CHECK(timing->read_index <= timing->write_index);
    }
    p_pa_context_disconnect(context);
    p_pa_stream_unref(stream);
    end();
}

/* The app closes the connection in the middle of a block. */
static void app_dies(void) {
    signal(SIGPIPE, SIG_DFL);
    begin(44100 * FRAME);
    int threads = entries("/proc/self/task"), files = entries("/proc/self/fd"), before = owner->stream;
    while (p_pa_stream_get_state(stream) == PA_STREAM_READY) {
        size_t room = p_pa_stream_writable_size(stream);
        if (room != (size_t)-1 && room >= 441 * FRAME) play(441, 0);
        pass(1);
    }
    CHECK(p_pa_stream_get_state(stream) == PA_STREAM_FAILED && owner->stream == before + 1);
    int accepted = frees;
    CHECK(play(441, 0) == -PA_ERR_BADSTATE && frees == accepted);
    EVENTUALLY(entries("/proc/self/task") == threads - 1 && entries("/proc/self/fd") == files - 1);
    p_pa_stream_unref(stream);
    p_pa_context_disconnect(context);
    end();
}

/* The app stops reading. Sound stays bounded, and neither closing nor pausing hangs for good. */
static void app_hangs(void) {
    for (int attempt = 0; attempt < 2; attempt++) {
        begin(44100);
        size_t room;
        while ((room = p_pa_stream_writable_size(stream)) > 0) CHECK(play(room / FRAME, 0) == 0);
        pass(50);
        CHECK(p_pa_stream_writable_size(stream) == 0);
        for (int i = 0; attempt && p_pa_stream_get_state(stream) == PA_STREAM_READY; i++) {
            CHECK(i < 100000);
            pa_operation *operation = p_pa_stream_cork(stream, i % 2, NULL, NULL);
            if (operation) p_pa_operation_unref(operation);
            pass(0);
        }
        double start = seconds();
        p_pa_context_disconnect(context);
        p_pa_stream_unref(stream);
        CHECK(seconds() - start < 1);
        end();
    }
}

/* PulseAudio keeps at most 4 MB for a caller that ignores the writable size. */
static void too_much(void) {
    begin(44100);
    drop(p_pa_stream_cork(stream, 1, NULL, NULL));
    for (int i = 0; i < 100; i++) CHECK(play(44100, 0) == 0);
    CHECK(frees == 100);
    CHECK(p_pa_stream_get_timing_info(stream)->write_index == 4 << 20);
    p_pa_context_disconnect(context);
    p_pa_stream_unref(stream);
    end();
}

/* Many short songs, ended in every order, leave nothing behind. */
static void churn(void) {
    int threads = 0, files = 0, resident = 0;
    size_t heap = 0;
    for (int cycle = 0; cycle < 500; cycle++) {
        begin(44100);
        for (int i = 0; i < 4; i++) CHECK(play(441, 0) == 0);
        pass(cycle % 3);
        drop(p_pa_stream_cork(stream, 1, stream_done, owner));
        drop(p_pa_stream_flush(stream, stream_done, owner));
        if (cycle % 5 == 0) p_pa_stream_disconnect(stream);
        if (cycle % 5 == 1) p_pa_context_disconnect(context);
        if (cycle % 5 == 2) { unlock(); p_pa_threaded_mainloop_stop(loop); lock(); }
        if (cycle % 5 == 3) p_pa_stream_set_state_callback(stream, NULL, NULL);
        if (cycle % 5 == 4) { p_pa_stream_disconnect(stream); pass(1); }
        p_pa_stream_unref(stream);
        end();
        if (cycle != 99 && cycle != 499) continue;
        usleep(200000);
        FILE *memory = fopen("/proc/self/statm", "r");
        int pages = 0;
        CHECK(memory && fscanf(memory, "%*d %d", &pages) == 1);
        fclose(memory);
        if (cycle == 499) {
            size_t used = mallinfo2().uordblks;
            int grown = (pages - resident) * (int)(sysconf(_SC_PAGESIZE) / 1024);
            fprintf(stderr, "400 cycles: threads %d to %d, files %d to %d, heap %zu to %zu bytes, resident %+d KB\n",
                threads, entries("/proc/self/task"), files, entries("/proc/self/fd"), heap, used, grown);
            CHECK(threads == entries("/proc/self/task") && files == entries("/proc/self/fd"));
            CHECK(used < heap + 4096);
#ifndef __arm__ /* The emulator itself keeps memory for every thread that ever ran. */
            CHECK(grown < 512);
#endif
        }
        threads = entries("/proc/self/task");
        files = entries("/proc/self/fd");
        resident = pages;
        heap = mallinfo2().uordblks;
    }
}

/* How often the bridge's own threads went to sleep, which is how often they woke up. */
static long wakeups(void) {
    long total = 0;
    DIR *tasks = opendir("/proc/self/task");
    CHECK(tasks);
    for (struct dirent *task; (task = readdir(tasks));) {
        char path[300], line[100];
        snprintf(path, sizeof path, "/proc/self/task/%s/status", task->d_name);
        FILE *status = fopen(path, "r");
        int ours = 0;
        long switches;
        while (status && fgets(line, sizeof line, status)) {
            if (!strncmp(line, "Name:\tspindle-", 14)) ours = 1;
            if (ours && sscanf(line, "voluntary_ctxt_switches: %ld", &switches) == 1) total += switches;
        }
        if (status) fclose(status);
    }
    closedir(tasks);
    return total;
}

/* Whoever waits for an answer gets it without waking the bridge. Others are still answered in order. */
static void asking(void) {
    begin(44100);
    drop(p_pa_stream_cork(stream, 1, stream_done, owner));
    pass(100);
    long before = wakeups();
    for (int i = 0; i < 300; i++) {
        int done = owner->done;
        pa_operation *later = p_pa_stream_update_timing_info(stream, stream_done, owner);
        pa_operation *update = p_pa_context_subscribe(context, PA_SUBSCRIPTION_MASK_ALL, context_done, owner);
        CHECK(owner->done == done && p_pa_operation_get_state(update) == PA_OPERATION_RUNNING);
        while (p_pa_operation_get_state(update) == PA_OPERATION_RUNNING) wait();
        CHECK(owner->done == done + 2 && p_pa_operation_get_state(later) == PA_OPERATION_DONE);
        p_pa_operation_unref(later);
        p_pa_operation_unref(update);
        pass(2);
    }
    long asked = wakeups() - before;
    before = wakeups();
    for (int i = 0; i < 100; i++) {
        int done = owner->done;
        drop(p_pa_stream_update_timing_info(stream, stream_done, owner));
        EVENTUALLY(owner->done == done + 1);
    }
    fprintf(stderr, "bridge wakeups: %ld for 300 answers that were waited for, %ld for 100 others\n", asked, wakeups() - before);
    CHECK(asked < 30);
    p_pa_context_disconnect(context);
    p_pa_stream_unref(stream);
    end();
}

static volatile int inside, finished;
static void slowly(pa_context *c, int ok, void *d) {
    (void)c; (void)ok;
    living(d);
    inside = 1;
    usleep(100000);
    finished = 1;
}
static void *waits(void *data) {
    (void)data;
    lock();
    drop(p_pa_context_subscribe(context, PA_SUBSCRIPTION_MASK_ALL, slowly, owner));
    wait();
    unlock();
    return NULL;
}

/* Once the main loop has stopped, no callback is still running, whoever runs it. */
static void stops_while_waiting(void) {
    begin(44100);
    unlock();
    pthread_t other;
    CHECK(pthread_create(&other, NULL, waits, NULL) == 0);
    while (!inside) usleep(1000);
    p_pa_threaded_mainloop_stop(loop);
    CHECK(finished);
    CHECK(pthread_join(other, NULL) == 0);
    lock();
    p_pa_context_disconnect(context);
    p_pa_stream_unref(stream);
    end();
}

static void resting(void) {
    begin(44100 * FRAME / 2);
    long before = 0, playing, paused;
    for (int tick = 0; tick < 200; tick++) {
        if (tick == 50) before = wakeups();
        size_t room = p_pa_stream_writable_size(stream);
        if (room > 0) CHECK(play(room / FRAME, 0) == 0);
        pass(20);
    }
    playing = wakeups() - before;
    CHECK(owner->started == 1 && owner->underflows == 0);
    drop(p_pa_stream_cork(stream, 1, stream_done, owner));
    pass(500);
    before = wakeups();
    pass(3000);
    paused = wakeups() - before;
    fprintf(stderr, "bridge wakeups: %.0f a second playing, %.0f a second paused\n", playing / 3.0, paused / 3.0);
    CHECK(paused == 0 && playing / 3.0 < 30);
    p_pa_context_disconnect(context);
    p_pa_stream_unref(stream);
    end();
}

int main(int argc, char **argv) {
    CHECK(argc == 3);
    void *lib = dlopen(argv[1], RTLD_NOW);
    if (!lib) { fprintf(stderr, "%s\n", dlerror()); return 1; }
    FUNCTIONS(LOAD)
#define SCENARIO(name) if (!strcmp(argv[2], #name)) name(); else
    SCENARIO(tone) SCENARIO(refused_write) SCENARIO(context_ends) SCENARIO(stream_ends) SCENARIO(unref_ends)
    SCENARIO(loop_stops) SCENARIO(runs_out_while_paused) SCENARIO(pauses_and_flushes) SCENARIO(app_dies)
    SCENARIO(app_hangs) SCENARIO(too_much) SCENARIO(churn) SCENARIO(resting)
    SCENARIO(asking) SCENARIO(stops_while_waiting)
    CHECK(!"a known scenario");
    return 0;
}
