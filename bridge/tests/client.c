/* Drives the bridge the way Soloist does, compiled against PulseAudio's own headers. */
#include <dlfcn.h>
#include <math.h>
#include <pulse/pulseaudio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define CHECK(ok) do { if (!(ok)) { fprintf(stderr, "failed at line %d: %s\n", __LINE__, #ok); exit(1); } } while (0)
#define LOAD(name) typeof(&name) p_##name = (typeof(&name))dlsym(lib, #name); CHECK(p_##name)

static typeof(&pa_threaded_mainloop_signal) wake;
static pa_threaded_mainloop *loop;
static int started, underflows, events, infos;
static pa_sink_input_info last;

static void on_context(pa_context *c, void *d) { (void)c; (void)d; wake(loop, 0); }
static void on_stream(pa_stream *s, void *d) { (void)s; (void)d; wake(loop, 0); }
static void on_started(pa_stream *s, void *d) { (void)s; (void)d; started++; wake(loop, 0); }
static void on_underflow(pa_stream *s, void *d) { (void)s; (void)d; underflows++; wake(loop, 0); }
static void on_done(pa_stream *s, int ok, void *d) { (void)s; CHECK(ok); (*(int *)d)++; wake(loop, 0); }
static void on_volume(pa_context *c, int ok, void *d) { (void)c; CHECK(ok); (*(int *)d)++; wake(loop, 0); }
static void on_event(pa_context *c, pa_subscription_event_type_t t, uint32_t i, void *d) {
    (void)c; (void)i; (void)d;
    CHECK((t & PA_SUBSCRIPTION_EVENT_FACILITY_MASK) == PA_SUBSCRIPTION_EVENT_SINK_INPUT);
    CHECK((t & PA_SUBSCRIPTION_EVENT_TYPE_MASK) == PA_SUBSCRIPTION_EVENT_CHANGE);
    events++; wake(loop, 0);
}
static void on_info(pa_context *c, const pa_sink_input_info *i, int eol, void *d) {
    (void)c; (void)d;
    if (!eol) last = *i;
    infos++; wake(loop, 0);
}

int main(int argc, char **argv) {
    CHECK(argc == 2);
    void *lib = dlopen(argv[1], RTLD_NOW);
    if (!lib) { fprintf(stderr, "%s\n", dlerror()); return 1; }
    LOAD(pa_threaded_mainloop_new); LOAD(pa_threaded_mainloop_start); LOAD(pa_threaded_mainloop_stop);
    LOAD(pa_threaded_mainloop_free); LOAD(pa_threaded_mainloop_lock); LOAD(pa_threaded_mainloop_unlock);
    LOAD(pa_threaded_mainloop_wait); LOAD(pa_threaded_mainloop_signal); LOAD(pa_threaded_mainloop_get_api);
    LOAD(pa_context_new); LOAD(pa_context_connect); LOAD(pa_context_disconnect); LOAD(pa_context_unref);
    LOAD(pa_context_errno); LOAD(pa_context_get_state); LOAD(pa_context_set_state_callback);
    LOAD(pa_context_set_subscribe_callback); LOAD(pa_context_subscribe);
    LOAD(pa_context_get_sink_input_info); LOAD(pa_context_set_sink_input_volume);
    LOAD(pa_stream_new); LOAD(pa_stream_new_with_proplist); LOAD(pa_stream_connect_playback);
    LOAD(pa_stream_set_state_callback); LOAD(pa_stream_set_started_callback);
    LOAD(pa_stream_set_underflow_callback); LOAD(pa_stream_get_state); LOAD(pa_stream_get_index);
    LOAD(pa_stream_writable_size); LOAD(pa_stream_write); LOAD(pa_stream_cork); LOAD(pa_stream_is_corked);
    LOAD(pa_stream_flush); LOAD(pa_stream_update_timing_info); LOAD(pa_stream_get_timing_info);
    LOAD(pa_stream_disconnect); LOAD(pa_stream_unref); LOAD(pa_operation_get_state);
    LOAD(pa_operation_unref); LOAD(pa_proplist_new); LOAD(pa_proplist_sets); LOAD(pa_proplist_free);
    LOAD(pa_cvolume_set); LOAD(pa_cvolume_avg); LOAD(pa_gettimeofday); LOAD(pa_timeval_diff);
    LOAD(pa_usec_to_bytes); LOAD(pa_strerror);
    wake = p_pa_threaded_mainloop_signal;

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
    puts("ok");
    return 0;
}
