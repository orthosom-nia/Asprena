// Everything asprena-gui draws, one instance (four corners) per shape or letter. How much of
// a pixel a shape covers is worked out here; asprena-gui's quads.rs says what the numbers
// mean, and its Shader does the same sums on the CPU. Keep both the same.
Texture2D<float> atlas : register(t0);
Buffer<float2> points : register(t1);
Texture2D image : register(t2);

cbuffer View : register(b0) {
    float2 to_clip; // 2 / size of the surface in pixels
    float2 unused;
};

static const uint GLYPH = 0, BOX = 1, IMAGE = 2, LINE_ = 3, LOOP = 4, GRADIENT = 5;

struct VSIn {
    uint4 cover : COVER;
    float4 body : BODY;
    float4 more : MORE;
    float4 fill : FILL;
    float4 edge : EDGE;
    float2 widths : WIDTHS; // width, soft
    uint kind : KIND;
    uint corner : SV_VertexID;
};

struct VSOut {
    float4 pos : SV_POSITION;
    nointerpolation float4 color : COLOR0;
    nointerpolation float4 body : BODY;
    nointerpolation float4 more : MORE;
    nointerpolation float4 edge : EDGE;
    nointerpolation float2 widths : WIDTHS;
    nointerpolation uint kind : KIND;
};

VSOut vs_quad(VSIn i) {
    VSOut o;
    float2 p = float2(i.corner & 1 ? i.cover.z : i.cover.x, i.corner & 2 ? i.cover.w : i.cover.y);
    o.pos = float4(p.x * to_clip.x - 1.0, 1.0 - p.y * to_clip.y, 0.0, 1.0);
    o.color = i.fill;
    o.body = i.body;
    o.more = i.more;
    o.edge = i.edge;
    o.widths = i.widths;
    o.kind = i.kind;
    return o;
}

// Raises the half covered pixels of light letters (see thicken in quads.rs).
static const float THICKEN = 0.8;

float thicken(float a, float4 color) {
    float light = dot(color.rgb, float3(0.3, 0.6, 0.1)) / max(color.a, 1.0 / 255.0);
    return a + THICKEN * light * a * (1.0 - a);
}

float box_cover(float2 p, float4 b, float4 radii, float soft) {
    float2 from = p - (b.xy + b.zw) * 0.5;
    float2 r2 = from.y > 0 ? radii.zw : radii.xy;
    float r = from.x > 0 ? r2.y : r2.x;
    float2 q = abs(from) - (b.zw - b.xy) * 0.5 + r;
    float dist = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
    float rounded = saturate(0.5 - dist / soft);
    if (soft > 1.0)
        return rounded;
    float2 side = saturate(min(p + 0.5, b.zw) - max(p - 0.5, b.xy));
    float square = side.x * side.y;
    return r > 0 ? min(rounded, square) : square;
}

// The two bytes in a number.
float2 unpair(float v) {
    float a = floor(v / 256.0);
    return float2(a, v - 256.0 * a);
}

float across(float u, float half_width) {
    return saturate(min(u + 0.5, half_width) - max(u - 0.5, -half_width));
}

// x: inside of the loop, y: on its line.
float2 path_cover(float2 p, uint first, uint n, bool closed, float half_width) {
    float on_line = 0.0, nearest = 1e30;
    bool inside = false;
    uint edges = closed ? n : n - 1;
    float2 a = points[first];
    float2 b = points[first + 1];
    [loop] for (uint i = 0; i < edges; i++) {
        float2 d = b - a;
        float len = length(d);
        d /= len;
        float2 v = p - a;
        float t = dot(v, d);
        float side = v.x * d.y - v.y * d.x;
        float2 beside = v - d * clamp(t, 0.0, len);
        nearest = min(nearest, dot(beside, beside));
        if ((a.y > p.y) != (b.y > p.y)) {
            if (p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x)
                inside = !inside;
        }
        bool starts = !closed && i == 0;
        bool ends = !closed && i + 1 == edges;
        float from = starts ? saturate(t + 0.5) : (t >= 0.0 ? 1.0 : 0.0);
        float to = ends ? saturate(len - t + 0.5) : (t <= len ? 1.0 : 0.0);
        on_line = max(on_line, across(abs(side), half_width) * min(from, to));
        float2 c = points[first + (i + 2) % n];
        if (!ends && t > len) {
            float2 next = normalize(c - b);
            float2 w = p - b;
            if (dot(w, next) < 0.0) {
                float u = dot(d, next) >= 0.0 ? max(abs(side), abs(w.x * next.y - w.y * next.x)) : length(w);
                on_line = max(on_line, across(u, half_width));
            }
        }
        a = b;
        b = c;
    }
    float dist = sqrt(nearest);
    return float2(closed ? saturate(0.5 + (inside ? dist : -dist)) : 0.0, on_line);
}

float4 ps_quad(VSOut i) : SV_Target {
    float2 p = i.pos.xy;
    float4 fill = i.color;
    [branch] if (i.kind == GLYPH) {
        return fill * thicken(atlas.Load(int3(i.body.zw + p - i.body.xy, 0)), fill);
    }
    [branch] if (i.kind == BOX) {
        float inner = box_cover(p, i.body, i.more, i.widths.y);
        float w = i.widths.x;
        if (w <= 0.0)
            return fill * inner;
        float4 radii = i.more > 0.0 ? i.more + w : 0.0;
        float outer = box_cover(p, i.body + float4(-w, -w, w, w), radii, i.widths.y);
        return fill * inner + i.edge * max(outer - inner, 0.0);
    }
    [branch] if (i.kind == IMAGE) {
        float c = box_cover(p, i.body, i.edge * 127.5, 1.0);
        float2 uv = lerp(i.more.xy, i.more.zw, saturate((p - i.body.xy) / (i.body.zw - i.body.xy)));
        uint w, h;
        image.GetDimensions(w, h);
        // The nearest texel.
        int2 at = clamp(int2(uv * float2(w, h)), int2(0, 0), int2(int(w) - 1, int(h) - 1));
        return image.Load(int3(at, 0)) * fill * c;
    }
    [branch] if (i.kind == GRADIENT) {
        float4 radii = float4(unpair(i.widths.x), unpair(i.widths.y)) * 0.5;
        float2 t = saturate((p - i.body.xy) / (i.body.zw - i.body.xy));
        float4 left = float4(unpair(i.more.x), unpair(i.more.y)) / 255.0;
        float4 right = float4(unpair(i.more.z), unpair(i.more.w)) / 255.0;
        return lerp(lerp(fill, i.edge, t.x), lerp(left, right, t.x), t.y) * box_cover(p, i.body, radii, 1.0);
    }
    float2 c = path_cover(p, uint(i.body.x), uint(i.body.y), i.kind == LOOP, i.widths.x * 0.5);
    float4 on_line = i.edge * c.y;
    return on_line + fill * c.x * (1.0 - on_line.a);
}
