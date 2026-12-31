// Asprena test driver: two virtual controllers that tests move over UDP.
// Test tooling only; never shipped. Enabled only in the isolated test SteamVR
// (default.vrsettings has enable=false).
//
// Commands (UTF-8 text, one per datagram, to 127.0.0.1:47800):
//   pose  <left|right> <x> <y> <z> <qw> <qx> <qy> <qz>     position in metres, rotation quaternion
//   button <left|right> <name> <0|1>                        name: trigger grip a b x y system joystick
//   value <left|right> <name> <0..1>                        name: trigger grip
//   axis  <left|right> joystick <x> <y>                     -1..1
//   connect <left|right> <0|1>
//   haptics <left|right>                                    replies "haptics <n> <s>/<hz>/<amp>..." (vibrations
//                                                           since the last call)
//   ping                                                    replies "pong" to the sender
// Every applied command is answered with "ok" (or "err <reason>") to the sender.

#include <openvr_driver.h>

#include <winsock2.h>
#include <ws2tcpip.h>

#include <atomic>
#include <cstdio>
#include <cstring>
#include <map>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

#pragma comment(lib, "ws2_32.lib")

using namespace vr;

static const int kPort = 47800;

struct ControllerState {
    double pos[3] = {0, 1.0, -0.3};
    double rot[4] = {1, 0, 0, 0};  // w x y z
    bool connected = true;
    std::map<std::string, bool> buttons;
    std::map<std::string, float> values;
    float joy[2] = {0, 0};
};

class Controller : public ITrackedDeviceServerDriver {
public:
    explicit Controller(ETrackedControllerRole role) : role_(role) {
        state_.pos[0] = role == TrackedControllerRole_LeftHand ? -0.2 : 0.2;
    }

    EVRInitError Activate(uint32_t id) override {
        id_ = id;
        auto props = VRProperties()->TrackedDeviceToPropertyContainer(id);
        bool left = role_ == TrackedControllerRole_LeftHand;
        VRProperties()->SetInt32Property(props, Prop_ControllerRoleHint_Int32, role_);
        VRProperties()->SetStringProperty(props, Prop_ControllerType_String, "oculus_touch");
        VRProperties()->SetStringProperty(props, Prop_InputProfilePath_String, "{oculus}/input/touch_profile.json");
        VRProperties()->SetStringProperty(props, Prop_ModelNumber_String, left ? "Asprena Test (Left)" : "Asprena Test (Right)");
        VRProperties()->SetStringProperty(props, Prop_ManufacturerName_String, "Asprena Test");
        VRProperties()->SetStringProperty(props, Prop_RenderModelName_String, left ? "oculus_cv1_controller_left" : "oculus_cv1_controller_right");
        VRProperties()->SetInt32Property(props, Prop_DeviceClass_Int32, TrackedDeviceClass_Controller);
        // Fixed battery levels, so tests can tell the hands apart.
        VRProperties()->SetBoolProperty(props, Prop_DeviceProvidesBatteryStatus_Bool, true);
        VRProperties()->SetFloatProperty(props, Prop_DeviceBatteryPercentage_Float, left ? 0.8f : 0.55f);

        auto in = VRDriverInput();
        auto btn = [&](const char* name, const char* path) {
            VRInputComponentHandle_t h; in->CreateBooleanComponent(props, path, &h); bools_[name] = h;
        };
        auto scl = [&](const char* name, const char* path, EVRScalarUnits u) {
            VRInputComponentHandle_t h; in->CreateScalarComponent(props, path, &h, VRScalarType_Absolute, u); scalars_[name] = h;
        };
        btn("system", "/input/system/click");
        btn("trigger", "/input/trigger/click");
        btn("trigger_touch", "/input/trigger/touch");
        btn("grip", "/input/grip/click");
        btn("grip_touch", "/input/grip/touch");
        btn("joystick", "/input/joystick/click");
        btn("joystick_touch", "/input/joystick/touch");
        if (left) { btn("x", "/input/x/click"); btn("y", "/input/y/click"); }
        else { btn("a", "/input/a/click"); btn("b", "/input/b/click"); }
        scl("trigger", "/input/trigger/value", VRScalarUnits_NormalizedOneSided);
        scl("grip", "/input/grip/value", VRScalarUnits_NormalizedOneSided);
        scl("joy_x", "/input/joystick/x", VRScalarUnits_NormalizedTwoSided);
        scl("joy_y", "/input/joystick/y", VRScalarUnits_NormalizedTwoSided);
        in->CreateHapticComponent(props, "/output/haptic", &haptic_);
        return VRInitError_None;
    }
    void Deactivate() override { id_ = k_unTrackedDeviceIndexInvalid; }
    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*, char* resp, uint32_t size) override { if (size) resp[0] = 0; }

    DriverPose_t GetPose() override {
        std::lock_guard<std::mutex> lk(mu_);
        DriverPose_t p = {};
        p.poseIsValid = state_.connected;
        p.result = state_.connected ? TrackingResult_Running_OK : TrackingResult_Running_OutOfRange;
        p.deviceIsConnected = state_.connected;
        p.qWorldFromDriverRotation.w = 1;
        p.qDriverFromHeadRotation.w = 1;
        for (int i = 0; i < 3; i++) p.vecPosition[i] = state_.pos[i];
        p.qRotation.w = state_.rot[0]; p.qRotation.x = state_.rot[1];
        p.qRotation.y = state_.rot[2]; p.qRotation.z = state_.rot[3];
        return p;
    }

    void Update() {
        if (id_ == k_unTrackedDeviceIndexInvalid) return;
        VRServerDriverHost()->TrackedDevicePoseUpdated(id_, GetPose(), sizeof(DriverPose_t));
        std::lock_guard<std::mutex> lk(mu_);
        auto in = VRDriverInput();
        for (auto& [name, h] : bools_) {
            auto it = state_.buttons.find(name);
            in->UpdateBooleanComponent(h, it != state_.buttons.end() && it->second, 0);
        }
        auto val = [&](const char* n) { auto it = state_.values.find(n); return it == state_.values.end() ? 0.f : it->second; };
        if (scalars_.count("trigger")) in->UpdateScalarComponent(scalars_["trigger"], val("trigger"), 0);
        if (scalars_.count("grip")) in->UpdateScalarComponent(scalars_["grip"], val("grip"), 0);
        in->UpdateScalarComponent(scalars_["joy_x"], state_.joy[0], 0);
        in->UpdateScalarComponent(scalars_["joy_y"], state_.joy[1], 0);
    }

    std::string Apply(const std::string& cmd, std::istringstream& args) {
        std::lock_guard<std::mutex> lk(mu_);
        if (cmd == "pose") {
            for (double& d : state_.pos) if (!(args >> d)) return "err pose needs x y z qw qx qy qz";
            for (double& d : state_.rot) if (!(args >> d)) return "err pose needs x y z qw qx qy qz";
            return "ok";
        }
        std::string name;
        if (cmd == "connect") { int v; if (!(args >> v)) return "err connect 0|1"; state_.connected = v != 0; return "ok"; }
        if (!(args >> name)) return "err missing name";
        if (cmd == "button") {
            int v; if (!(args >> v)) return "err button <name> 0|1";
            state_.buttons[name] = v != 0;
            // A pressed trigger/grip also reads as fully pulled and touched.
            if (name == "trigger" || name == "grip") { state_.values[name] = v ? 1.f : 0.f; state_.buttons[name + "_touch"] = v != 0; }
            return "ok";
        }
        if (cmd == "value") { float v; if (!(args >> v)) return "err value <name> 0..1"; state_.values[name] = v; return "ok"; }
        if (cmd == "axis") {
            if (!(args >> state_.joy[0] >> state_.joy[1])) return "err axis joystick x y";
            state_.buttons["joystick_touch"] = state_.joy[0] != 0 || state_.joy[1] != 0;
            return "ok";
        }
        return "err unknown command";
    }

    /// A vibration SteamVR asked for (RunFrame's events).
    void Haptic(const VREvent_HapticVibration_t& h) {
        if (h.componentHandle != haptic_) return;
        std::lock_guard<std::mutex> lk(mu_);
        haptics_.push_back(h);
    }
    /// "haptics <n>" then " <seconds>/<hz>/<amplitude>" per vibration since the last call.
    std::string TakeHaptics() {
        std::lock_guard<std::mutex> lk(mu_);
        std::ostringstream o;
        o << "haptics " << haptics_.size();
        for (auto& h : haptics_) o << " " << h.fDurationSeconds << "/" << h.fFrequency << "/" << h.fAmplitude;
        haptics_.clear();
        return o.str();
    }
    std::vector<VREvent_HapticVibration_t> haptics_;

    ETrackedControllerRole role_;
    uint32_t id_ = k_unTrackedDeviceIndexInvalid;
    std::mutex mu_;
    ControllerState state_;
    std::map<std::string, VRInputComponentHandle_t> bools_, scalars_;
    VRInputComponentHandle_t haptic_ = 0;
};

class Provider : public IServerTrackedDeviceProvider {
public:
    EVRInitError Init(IVRDriverContext* ctx) override {
        VR_INIT_SERVER_DRIVER_CONTEXT(ctx);
        left_ = new Controller(TrackedControllerRole_LeftHand);
        right_ = new Controller(TrackedControllerRole_RightHand);
        VRServerDriverHost()->TrackedDeviceAdded("asprena_test_left", TrackedDeviceClass_Controller, left_);
        VRServerDriverHost()->TrackedDeviceAdded("asprena_test_right", TrackedDeviceClass_Controller, right_);
        running_ = true;
        net_ = std::thread([this] { Listen(); });
        return VRInitError_None;
    }
    void Cleanup() override {
        running_ = false;
        if (sock_ != INVALID_SOCKET) closesocket(sock_);
        if (net_.joinable()) net_.join();
        WSACleanup();
        VR_CLEANUP_SERVER_DRIVER_CONTEXT();
    }
    const char* const* GetInterfaceVersions() override { return k_InterfaceVersions; }
    void RunFrame() override {
        left_->Update();
        right_->Update();
        VREvent_t ev;
        while (VRServerDriverHost()->PollNextEvent(&ev, sizeof(ev))) {
            if (ev.eventType == VREvent_Input_HapticVibration) {
                left_->Haptic(ev.data.hapticVibration);
                right_->Haptic(ev.data.hapticVibration);
            }
        }
    }
    bool ShouldBlockStandbyMode() override { return false; }
    void EnterStandby() override {}
    void LeaveStandby() override {}

private:
    void Listen() {
        WSADATA wsa;
        WSAStartup(MAKEWORD(2, 2), &wsa);
        sock_ = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
        sockaddr_in addr = {};
        addr.sin_family = AF_INET;
        addr.sin_port = htons(kPort);
        inet_pton(AF_INET, "127.0.0.1", &addr.sin_addr);
        if (bind(sock_, (sockaddr*)&addr, sizeof(addr)) != 0) {
            VRDriverLog()->Log("asprena_test: bind 127.0.0.1:47800 failed");
            return;
        }
        VRDriverLog()->Log("asprena_test: listening on 127.0.0.1:47800");
        char buf[512];
        while (running_) {
            sockaddr_in from = {};
            int fromlen = sizeof(from);
            int n = recvfrom(sock_, buf, sizeof(buf) - 1, 0, (sockaddr*)&from, &fromlen);
            if (n <= 0) continue;
            buf[n] = 0;
            std::string reply = Handle(buf);
            sendto(sock_, reply.c_str(), (int)reply.size(), 0, (sockaddr*)&from, fromlen);
        }
    }
    std::string Handle(const std::string& line) {
        std::istringstream args(line);
        std::string cmd, side;
        args >> cmd;
        if (cmd == "ping") return "pong";
        if (!(args >> side)) return "err missing side";
        Controller* c = side == "left" ? left_ : side == "right" ? right_ : nullptr;
        if (!c) return "err side must be left or right";
        if (cmd == "haptics") return c->TakeHaptics();
        return c->Apply(cmd, args);
    }

    Controller* left_ = nullptr;
    Controller* right_ = nullptr;
    std::thread net_;
    std::atomic<bool> running_{false};
    SOCKET sock_ = INVALID_SOCKET;
};

static Provider g_provider;

extern "C" __declspec(dllexport) void* HmdDriverFactory(const char* name, int* ret) {
    if (std::strcmp(name, IServerTrackedDeviceProvider_Version) == 0) return &g_provider;
    if (ret) *ret = VRInitError_Init_InterfaceNotFound;
    return nullptr;
}
