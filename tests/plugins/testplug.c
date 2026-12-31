/* Test plugin for the host's plugin loader. Built by tools/build-test-plugins.ps1.
 * Everything it learns is written to the host log as "testplug: ..." lines,
 * which tests/plugins.rs checks. Define REFUSE to build a plugin whose entry declines. */
#include <stdio.h>
#include <string.h>
#include "asprena_plugin.h"

static const AspHost* H;
static int frames;
static AspAction toggle;
#ifdef OVERLAY
static void make_overlay(void);
#endif

static AspStr S(const char* s) { AspStr r; r.ptr = s; r.len = strlen(s); return r; }

static void say(const char* fmt, long long a, const char* b) {
    char buf[256];
    snprintf(buf, sizeof buf, fmt, a, b ? b : "");
    H->log(H->host_data, ASP_LOG_INFO, S(buf));
}

static void posted(void* user) { say("testplug: posted ran %lld%s", (long long)(size_t)user, 0); }

static AspResult start(void* data) {
    (void)data;
    say("testplug: started host_size=%lld%s", (long long)H->size, 0);

    {
        char prev[64];
        size_t plen = sizeof prev;
        say("testplug: saved greeting result=%lld%s", (long long)H->setting_get(H->host_data, S("greeting"), prev, &plen), 0);
    }
    H->setting_set(H->host_data, S("greeting"), S("\xE3\x81\x93\xE3\x82\x93\xE3\x81\xAB\xE3\x81\xA1\xE3\x81\xAF")); /* konnichiwa */
    char small[4];
    size_t len = sizeof small;
    AspResult r = H->setting_get(H->host_data, S("greeting"), small, &len);
    say("testplug: small buffer result=%lld%s", (long long)(r * 1000 + (int)len), 0); /* TOO_SMALL(5), len 15 -> 5015 */
    char buf[64];
    len = sizeof buf - 1;
    r = H->setting_get(H->host_data, S("greeting"), buf, &len);
    buf[r == ASP_OK ? len : 0] = 0;
    say("testplug: setting result=%lld value=%s", (long long)r, buf);
    len = sizeof buf;
    say("testplug: missing setting result=%lld%s", (long long)H->setting_get(H->host_data, S("nope"), buf, &len), 0);

    toggle = H->action_register(H->host_data, S("toggle"), S("Toggle"), S("right/b/double"));
    say("testplug: action handle nonzero=%lld%s", (long long)(toggle != 0), 0);

    say("testplug: input_send_text result=%lld%s", (long long)H->input_send_text(H->host_data, S("x")), 0);
    say("testplug: input_send_key result=%lld%s", (long long)(H->input_send_key(H->host_data, 0x41, 1) * 10 + H->input_send_key(H->host_data, 0x41, 0)), 0);
    H->post(H->host_data, posted, (void*)(size_t)42);
#ifdef OVERLAY
    make_overlay();
    /* A plugin it runs, listed on the settings page. */
    say("testplug: hosted_set result=%lld%s", (long long)H->hosted_set(H->host_data, S(
        "id = 'test.inner'\nname = 'Inner'\ndescription = 'run by test.ok'\n"
        "[[setting]]\nkey = 'port'\nlabel = 'Port'\nkind = 'integer'\ndefault = '42069'\nstep = 1\n")), 0);
    H->hosted_state(H->host_data, S("test.inner"), 1, S(""));
    H->hosted_log(H->host_data, S("test.inner"), ASP_LOG_INFO, S("inner says hi"));
    /* Shows the keyboard (put away by the host when this plugin stops). */
    H->keyboard_show(H->host_data, 1);
#endif
    return ASP_OK;
}

static void stop(void* data) { (void)data; say("testplug: stopped after frames>=5:%lld%s", (long long)(frames >= 5), 0); }

static void frame(void* data, double dt) {
    (void)data;
    if (dt < 0) say("testplug: negative dt%lld%s", 0, 0);
    if (++frames == 5) say("testplug: five frames%lld%s", 0, 0);
}

#ifdef OVERLAY
/* One 64x64 screen, 0.3 m wide, standing 0.8 m ahead and 0.5 m to the left at 1 m height. */
static void make_overlay(void) {
    static uint8_t px[64 * 64 * 4];
    for (int i = 0; i < 64 * 64; i++) { px[i * 4] = 40; px[i * 4 + 1] = 160; px[i * 4 + 2] = 220; px[i * 4 + 3] = 255; }
    AspOverlay o = H->overlay_create(H->host_data, S("panel"), S("Test panel"));
    AspPlacement p;
    memset(&p, 0, sizeof p);
    p.anchor = ASP_ANCHOR_SPACE;
    p.offset.position.x = -0.5f; p.offset.position.y = 1.0f; p.offset.position.z = -0.8f;
    p.offset.rotation.w = 1.0f;
    p.width_m = 0.3f;
    say("testplug: overlay nonzero=%lld%s", (long long)(o != 0), 0);
    say("testplug: set_pixels result=%lld%s", (long long)H->overlay_set_pixels(H->host_data, o, px, 64, 64, 64 * 4), 0);
    say("testplug: placement result=%lld%s", (long long)H->overlay_request_placement(H->host_data, o, &p), 0);
    say("testplug: show result=%lld%s", (long long)H->overlay_show(H->host_data, o, 1), 0);
    /* A desktop panel far to the side (x = 5 m), out of the way of the ray tests. */
    p.offset.position.x = 5.0f;
    p.width_m = 1.0f;
    uint32_t panel = 0;
    AspResult r = H->desktop_open_panel(H->host_data, 0, &p, &panel);
    say("testplug: desktop_open_panel result=%lld id=%s", (long long)r, panel == 1000000 ? "1000000" : "other");
    say("testplug: crop result=%lld%s", (long long)H->desktop_crop_panel(H->host_data, panel, 0.25f, 0, 0, 0), 0);
    say("testplug: bad crop result=%lld%s", (long long)H->desktop_crop_panel(H->host_data, panel, 0.5f, 0, 0.5f, 0), 0);
    say("testplug: lock result=%lld%s", (long long)H->desktop_lock_panel(H->host_data, panel, 1), 0);
    say("testplug: lock other result=%lld%s", (long long)H->desktop_lock_panel(H->host_data, 7, 1), 0);
}
#endif

static void pointer(void* data, AspOverlay o, const AspPointerEvent* e) {
    static const char* kinds[] = {"enter", "move", "leave", "down", "up", "scroll"};
    char buf[200];
    (void)data; (void)o;
    if (e->kind == ASP_POINTER_MOVE) return; /* too many */
    snprintf(buf, sizeof buf, "testplug: pointer %s hand=%d button=%u u=%.2f v=%.2f scroll=%.2f",
             kinds[e->kind], (int)e->hand, e->button, e->u, e->v, e->scroll_y);
    H->log(H->host_data, ASP_LOG_INFO, S(buf));
}

static void action(void* data, AspAction a, int pressed) {
    (void)data;
    say("testplug: action pressed=%lld %s", (long long)pressed, a == toggle ? "toggle" : "unknown");
}

static void hosted_changed(void* data, AspStr id, int what) {
    char buf[64];
    (void)data;
    snprintf(buf, sizeof buf, "%.*s", (int)id.len, id.ptr);
    say("testplug: hosted_changed what=%lld id=%s", (long long)what, buf);
}

static const AspPlugin PLUGIN = {
    sizeof(AspPlugin), 0, start, stop, frame, action, pointer, 0,
    0, 0, hosted_changed,
};

__declspec(dllexport) const AspPlugin* asprena_plugin_entry(const AspHost* host, uint32_t abi_version) {
#ifdef REFUSE
    (void)host; (void)abi_version;
    return 0;
#else
    if (abi_version != ASP_ABI_VERSION || host->size < sizeof(AspHost)) return 0;
    H = host;
    return &PLUGIN;
#endif
}
