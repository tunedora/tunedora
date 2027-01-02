// 네모, 둥근 네모, 테두리를 한 번에 많이 그린다. 단위는 모두 픽셀이다.

cbuffer Size : register(b0) { float2 size; float2 unused; };

struct Quad {
    float4 rect : RECT;     // 왼쪽, 위, 오른쪽, 아래
    float4 clip : CLIP;
    float2 shape : SHAPE;   // 모서리의 반지름, 테두리의 두께(0이면 채운다)
    float4 color : COLOR;
};

struct Dot {
    float4 at : SV_Position;
    nointerpolation float4 rect : RECT;
    nointerpolation float2 shape : SHAPE;
    nointerpolation float4 color : COLOR;
};

Dot corner(Quad q, uint n : SV_VertexID) {
    // 자를 곳 밖은 아예 만들지 않는다
    float4 seen = float4(max(q.rect.xy, q.clip.xy), min(q.rect.zw, q.clip.zw));
    seen.zw = max(seen.xy, seen.zw);
    float2 at = float2(n & 1 ? seen.z : seen.x, n & 2 ? seen.w : seen.y);
    Dot d;
    d.at = float4(at / size * float2(2, -2) + float2(-1, 1), 0, 1);
    d.rect = q.rect;
    d.shape = q.shape;
    d.color = q.color;
    return d;
}

float4 fill(Dot d) : SV_Target {
    // 둥근 네모의 가장자리까지의 거리. 안쪽이 음수다
    float2 half_size = (d.rect.zw - d.rect.xy) * 0.5;
    float2 from = abs(d.at.xy - d.rect.xy - half_size) - half_size + d.shape.x;
    float away = length(max(from, 0)) + min(max(from.x, from.y), 0) - d.shape.x;
    float cover = saturate(0.5 - away);
    if (d.shape.y > 0) {
        cover *= saturate(0.5 + away + d.shape.y);
    }
    return float4(d.color.rgb, d.color.a * cover);
}
