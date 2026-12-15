#version 300 es
precision highp float;

uniform vec2 size;
uniform vec2 pointer;
uniform vec3 state; // API family, morph progress, travel direction
uniform highp sampler2D contours;
out vec4 color;

mat2 rotate(float angle) {
  float c = cos(angle), s = sin(angle);
  return mat2(c, s, -s, c);
}

vec4 shape(vec2 p) {
  return texture(contours, p / 320.0 + 0.5);
}

// Smooth the distance field during folds. The radius reaches zero at both
// ends, keeping the resting marks as sharp as the original SVGs.
vec4 contoursAt(vec2 p, float blur) {
  vec2 d = vec2(0.48, 0.88) * blur;
  vec2 e = vec2(-d.y, d.x);
  vec2 f = vec2(1.22, 0.0) * blur;
  return (shape(p) * 4. + shape(p + d) + shape(p - d) + shape(p + e) + shape(p - e)
    + shape(p + f) + shape(p - f) + shape(p + f.yx) + shape(p - f.yx)) / 12.0;
}

// Smoothly follow the two strokes as the silhouette fills or splits.
float join(float a, float b, float k) {
  float h = max(k - abs(a - b), 0.0) / k;
  return min(a, b) - h * h * 0.25 * k;
}
float cut(float a, float b, float k) { return -join(-a, b, k); }

float outline(vec2 p, float t, float lift) {
  if (t <= 0.0) return shape(p).r;
  if (t >= 1.0) return shape(p)[int(state.x) + 1];
  float radius = length(p);
  float wind = state.z * lift;
  float blur = 12.0 * lift;
  float r = smoothstep(0.0, 137.0, radius);
  if (state.x < 0.5) {
    float fold = smoothstep(0.0, 0.59, t);
    // Carry the arch into the outer curves before opening each fold.
    vec2 q = rotate(-wind * (0.83 - r * 0.62)) * p;
    vec2 u = q + fold * vec2(q.x * (smoothstep(0.0, 108.0, q.y) * 1.14 - 0.17), q.y * 0.08);
    float a = contoursAt(u, blur).r - 2.0 * lift;
    float ring = abs(radius - 66.0) - 18.0;
    float start = mix(a, ring, fold) - 12.0 * fold * (1.0 - fold);
    vec2 petals = rotate(0.2 * state.z * (1.0 - t)) * q;
    float b = contoursAt(petals, blur * 0.53).g;
    float growth = 83.0 * t - 17.0 + (0.085 * q.x - 0.05 * q.y) * lift;
    float wings = cut(b - 1.4 * lift, growth - abs(radius - 64.0), 12.0);
    return join(start + 24.0 * smoothstep(0.26, 0.98, t), wings, 7.0 * lift + 0.01);
  }
  if (state.x < 1.5) {
    // Extend the rays while the two ends of the A are still moving.
    vec2 q = rotate(wind * (0.075 + 0.51 * r)) * p;
    float fold = smoothstep(0.0, 0.94, t);
    float scale = 1.0 - 0.26 * fold - 0.09 * lift;
    float a = contoursAt(q / scale, blur).r * scale + 20.0 * fold * fold - lift;
    a = cut(a, 172.0 - 146.0 * smoothstep(0.03, 0.78, t) - radius, 18.0);
    float b = contoursAt(q, blur * 0.4).b;
    float reach = 116.0 * t + 24.0 * lift + 0.08 * lift * q.x - 2.0 * (1.0 - t);
    b -= 0.34 * lift;
    return join(a, cut(b, reach - radius, 15.0), 10.0 * lift + 0.05);
  }
  // Keep the hollow of the arch until the four tips pull into shape.
  vec2 q = rotate(-wind * (0.63 - 0.4 * r)) * p;
  float fold = smoothstep(0.0, 0.86, t);
  vec2 u = q + fold * vec2(q.x * smoothstep(-20.0, 98.0, q.y) * 1.04, q.y * 0.05);
  float a = contoursAt(u, blur).r - 1.8 * lift;
  float b = contoursAt(q, blur * 0.82).a;
  float shell = cut(b, b + 25.0 + 44.0 * smoothstep(0.21, 0.93, t), 9.0);
  return mix(a, shell, fold) - 4.7 * lift;
}

void main() {
  vec2 p = (gl_FragCoord.xy / size - 0.5) * vec2(340.0, -280.0);
  float t = state.y;
  float lift = 4.0 * t * (1.0 - t);
  p += pointer * (1.4 + lift * 1.5);
  float d = outline(p, t, lift);
  vec2 slope = vec2(dFdx(d), -dFdy(d));
  float aa = clamp(length(slope) * 0.65, 0.35, 2.0);
  float alpha = 1.0 - smoothstep(-aa, aa, d);
  vec3 tint = state.x < 0.5 ? vec3(0.60, 0.85, 1.0) :
              state.x < 1.5 ? vec3(1.0, 0.73, 0.52) : vec3(0.64, 0.72, 1.0);
  float edge = smoothstep(-2.0 - lift * 3.5, 0.0, d);
  vec3 normal = normalize(vec3(slope / max(0.01, length(slope)) * edge, 0.68));
  vec3 light = normalize(vec3(-0.48, -0.68, 0.66));
  float shine = clamp(dot(normal, light), 0.0, 1.0);
  float band = smoothstep(-70.0, 50.0, p.x * 0.67 + p.y - (t - 0.5) * state.z * 420.0);
  vec3 face = mix(vec3(1.0), tint, lift * (0.08 + 0.36 * band + 0.14 * edge));
  face *= 1.0 - edge * (0.07 + 0.12 * lift) * (1.0 - shine);
  face += vec3(0.48) * pow(shine, 12.0);
  color = vec4(min(face, vec3(1.0)) * alpha, alpha);
}
