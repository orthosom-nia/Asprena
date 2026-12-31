Texture2D tex : register(t0);
SamplerState samp : register(s0);
cbuffer BgParams : register(b0) {
    float brightness;
    float sharpness;
    float texel_x;
    float texel_y;
};
float4 ps_bg(float4 pos : SV_POSITION, float2 uv : TEXCOORD0, float4 color : COLOR0) : SV_Target {
    float4 c = tex.Sample(samp, uv);
    float4 n = tex.Sample(samp, uv + float2(0.0, -texel_y));
    float4 s = tex.Sample(samp, uv + float2(0.0,  texel_y));
    float4 e = tex.Sample(samp, uv + float2( texel_x, 0.0));
    float4 w = tex.Sample(samp, uv + float2(-texel_x, 0.0));
    float3 blur = (n.rgb + s.rgb + e.rgb + w.rgb) * 0.25;
    float3 sharp = c.rgb + (c.rgb - blur) * (sharpness * 2.2);
    c.rgb = saturate(sharp * brightness);
    c.a = 1.0;
    return c;
}
float4 ps_bg_plain(float4 pos : SV_POSITION, float2 uv : TEXCOORD0, float4 color : COLOR0) : SV_Target {
    float4 c = tex.Sample(samp, uv);
    c.rgb = saturate(c.rgb * brightness);
    c.a = 1.0;
    return c;
}
