// vrprobe: prints what a SteamVR client sees (devices, poses, legacy button state).
// Test tooling only. Usage: vrprobe <path-to-openvr_api.dll>
#include <openvr.h>
#include <windows.h>
#include <cstdio>

using namespace vr;

typedef uint32_t (*FnInit)(EVRInitError*, EVRApplicationType, const char*);
typedef void* (*FnGetIface)(const char*, EVRInitError*);
typedef void (*FnShutdown)();

int main(int argc, char** argv) {
    if (argc < 2) { printf("usage: vrprobe <openvr_api.dll>\n"); return 2; }
    HMODULE dll = LoadLibraryA(argv[1]);
    if (!dll) { printf("cannot load %s\n", argv[1]); return 1; }
    auto init = (FnInit)GetProcAddress(dll, "VR_InitInternal2");
    auto get = (FnGetIface)GetProcAddress(dll, "VR_GetGenericInterface");
    auto shutdown = (FnShutdown)GetProcAddress(dll, "VR_ShutdownInternal");
    EVRInitError err = VRInitError_None;
    init(&err, argc >= 3 ? VRApplication_Overlay : VRApplication_Background, nullptr);
    if (err != VRInitError_None) { printf("init error %d\n", err); return 1; }
    auto sys = (IVRSystem*)get(IVRSystem_Version, &err);
    if (!sys) { printf("no IVRSystem (%d)\n", err); return 1; }

    TrackedDevicePose_t poses[k_unMaxTrackedDeviceCount];
    sys->GetDeviceToAbsoluteTrackingPose(TrackingUniverseStanding, 0, poses, k_unMaxTrackedDeviceCount);
    for (uint32_t i = 0; i < k_unMaxTrackedDeviceCount; i++) {
        auto cls = sys->GetTrackedDeviceClass(i);
        if (cls == TrackedDeviceClass_Invalid) continue;
        char serial[128] = {};
        sys->GetStringTrackedDeviceProperty(i, Prop_SerialNumber_String, serial, sizeof(serial));
        auto& m = poses[i].mDeviceToAbsoluteTracking.m;
        VRControllerState_t st = {};
        bool has = sys->GetControllerState(i, &st, sizeof(st));
        printf("dev %u class=%d role=%d serial=%s valid=%d pos=(%.3f %.3f %.3f) buttons=%s0x%llx trigger=%.2f\n",
               i, cls, sys->GetControllerRoleForTrackedDeviceIndex(i), serial, poses[i].bPoseIsValid,
               m[0][3], m[1][3], m[2][3], has ? "" : "(n/a)", (unsigned long long)st.ulButtonPressed, st.rAxis[1].x);
    }
    // Optional: inspect another process's overlay. Usage: vrprobe <dll> --overlay <key>
    if (argc >= 4 && strcmp(argv[2], "--overlay") == 0) {
        auto ov = (IVROverlay*)get(IVROverlay_Version, &err);
        VROverlayHandle_t h = k_ulOverlayHandleInvalid;
        EVROverlayError e = ov->FindOverlay(argv[3], &h);
        if (e != VROverlayError_None) { printf("overlay %s: not found (%d)\n", argv[3], e); shutdown(); return 1; }
        uint32_t w = 0, hh = 0;
        e = ov->GetOverlayTextureSize(h, &w, &hh);
        float width = 0;
        ov->GetOverlayWidthInMeters(h, &width);
        VRTextureBounds_t b = {0, 0, 1, 1};
        ov->GetOverlayTextureBounds(h, &b);
        float curv = 0, alpha = 0, cr = 0, cg = 0, cb = 0;
        ov->GetOverlayCurvature(h, &curv);
        ov->GetOverlayAlpha(h, &alpha);
        ov->GetOverlayColor(h, &cr, &cg, &cb);
        printf("overlay %s: visible=%d texture=%ux%u (err %d) width=%.2fm bounds=%.2f,%.2f,%.2f,%.2f curvature=%.2f alpha=%.2f color=%.2f\n", argv[3], ov->IsOverlayVisible(h), w, hh, e, width, b.uMin, b.vMin, b.uMax, b.vMax, curv, alpha, cr);
        shutdown();
        return 0;
    }
    // Optional: follow another process's overlay for some seconds, one line per change, each with the
    // time in ms since 1970 (UTC). Usage: vrprobe <dll> --watch <key> <seconds>
    if (argc >= 5 && strcmp(argv[2], "--watch") == 0) {
        auto ov = (IVROverlay*)get(IVROverlay_Version, &err);
        auto now = [] { FILETIME t; GetSystemTimePreciseAsFileTime(&t); return (((uint64_t)t.dwHighDateTime << 32 | t.dwLowDateTime) - 116444736000000000ULL) / 10000; };
        const uint64_t end = now() + (uint64_t)(atof(argv[4]) * 1000);
        printf("watch start t=%llu hmd_activity=%d\n", (unsigned long long)now(), sys->GetTrackedDeviceActivityLevel(0));
        char was[400] = "";
        while (now() < end) {
            char is[400];
            VROverlayHandle_t h = k_ulOverlayHandleInvalid;
            uint32_t w = 0, hh = 0;
            if (ov->FindOverlay(argv[3], &h) != VROverlayError_None) {
                snprintf(is, sizeof(is), "none");
            } else if (!ov->IsOverlayVisible(h)) {
                snprintf(is, sizeof(is), "hidden");
            } else if (ov->GetOverlayTextureSize(h, &w, &hh) != VROverlayError_None || w == 0) {
                snprintf(is, sizeof(is), "empty");
            } else {
                float width = 0, alpha = 0;
                ETrackingUniverseOrigin origin = TrackingUniverseStanding;
                HmdMatrix34_t m = {};
                ov->GetOverlayWidthInMeters(h, &width);
                ov->GetOverlayAlpha(h, &alpha);
                ov->GetOverlayTransformAbsolute(h, &origin, &m);
                snprintf(is, sizeof(is), "shown size=%ux%u width=%.4f alpha=%.1f origin=%d m=%.5f,%.5f,%.5f,%.5f,%.5f,%.5f,%.5f,%.5f,%.5f,%.5f,%.5f,%.5f", w, hh, width, alpha, origin,
                         m.m[0][0], m.m[0][1], m.m[0][2], m.m[0][3], m.m[1][0], m.m[1][1], m.m[1][2], m.m[1][3], m.m[2][0], m.m[2][1], m.m[2][2], m.m[2][3]);
            }
            if (strcmp(is, was) != 0) {
                printf("t=%llu %s\n", (unsigned long long)now(), is);
                fflush(stdout);
                strcpy(was, is);
            }
            Sleep(5);
        }
        printf("watch end t=%llu hmd_activity=%d\n", (unsigned long long)now(), sys->GetTrackedDeviceActivityLevel(0));
        shutdown();
        return 0;
    }
    // Optional: read actions through SteamVR Input. Usage: vrprobe <dll> <actions.json> [frames]
    if (argc >= 3) {
        auto input = (IVRInput*)get(IVRInput_Version, &err);
        EVRInputError ie = input->SetActionManifestPath(argv[2]);
        printf("SetActionManifestPath -> %d\n", ie);
        VRActionSetHandle_t sets[2] = {};
        input->GetActionSetHandle("/actions/asprena_buttons", &sets[0]);
        input->GetActionSetHandle("/actions/asprena_stick", &sets[1]);
        const char* names[] = {"/actions/asprena_buttons/in/click_right", "/actions/asprena_buttons/in/grab_right",
                               "/actions/asprena_buttons/in/click_left", "/actions/asprena_stick/in/stick_right"};
        VRActionHandle_t h[4] = {};
        for (int i = 0; i < 4; i++) input->GetActionHandle(names[i], &h[i]);
        int frames = argc >= 4 ? atoi(argv[3]) : 20;
        for (int f = 0; f < frames; f++) {
            VRActiveActionSet_t active[2] = {};
            for (int i = 0; i < 2; i++) active[i].ulActionSet = sets[i];
            input->UpdateActionState(active, sizeof(active[0]), 2);
            InputDigitalActionData_t d[3] = {};
            for (int i = 0; i < 3; i++) input->GetDigitalActionData(h[i], &d[i], sizeof(d[i]), k_ulInvalidInputValueHandle);
            InputAnalogActionData_t a = {};
            input->GetAnalogActionData(h[3], &a, sizeof(a), k_ulInvalidInputValueHandle);
            if (f == frames - 1 || f % 10 == 0)
                printf("frame %d click_right=%d(active %d) grab_right=%d click_left=%d stick_right=(%.2f %.2f)\n", f,
                       d[0].bState, d[0].bActive, d[1].bState, d[2].bState, a.x, a.y);
            Sleep(50);
        }
    }
    shutdown();
    return 0;
}
