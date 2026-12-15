#version 300 es
precision highp float;
out vec4 frag;
uniform vec3 size;     // drawing buffer width, height and aspect
uniform vec4 camera;   // pointer, normalised sky cycle and dolly progress
uniform vec2 state;    // progress into sunset and into night
uniform vec4 shutter;  // left and right cut, tilt, expansion
uniform vec3 hover;
uniform sampler2D L0;
uniform sampler2D L1;
uniform sampler2D L2;
uniform sampler2D L3;
uniform sampler2D L4;
uniform sampler2D L5;
uniform sampler2D L6;
uniform sampler2D dawn;
uniform sampler2D twilight;
uniform sampler2D fog;
const float TAU = 6.28318530718;
float sat(float a) { return clamp(a, 0., 1.); }
float sq(float a) { return a * a; }
float g(float a, float b) { return exp(-sq(a / b)); }
float e(float a, float b) { return exp(-abs(a) / b); }
float h(vec2 a) { return fract(52.98203 * fract(dot(a, vec2(.06711056, .00583715)))); }

// Two overlapping passes travel downwind. Each wraps while its weight
// is zero, so the wisps never need to reverse at the end of the shot.
float wind(vec2 uv, float phase, vec2 velocity) {
  float a = fract(phase);
  float b = fract(phase + .5);
  return mix(texture(fog, uv + (.5 - b) * velocity).r,
             texture(fog, uv + (.5 - a) * velocity).r, .5 - .5 * cos(TAU * a));
}

// Evaluate a tapered, fading tail in screen space to keep it hairline
// sharp on a portrait device as well as on a wide monitor.
float meteor(vec2 uv, vec2 start, vec2 end, float t) {
  if (t <= 0. || t >= 1.) return 0.;
  vec2 aspect = vec2(size.z, 1.);
  vec2 delta = (end - start) * aspect;
  vec2 dir = normalize(delta);
  vec2 d = (uv - start) * aspect - delta * t;
  float trail = min(.164, length(delta) * .54);
  float along = -dot(d, dir);
  float across = abs(dot(d, vec2(dir.y, -dir.x)));
  if (across > .036 || along < -.036 || along > trail) return 0.;
  float bright = smoothstep(0., .21, t) * (1. - smoothstep(.49, 1., t));
  float thickness = max(.00076, .92 / size.y);
  float streak = (g(across, thickness) + .215 * g(across, .004)) *
    smoothstep(-thickness, .0, along) * sq(1. - sat(along / trail));
  return bright * (streak + g(length(d), thickness * 2.4) + .47 * g(length(d), .011));
}

float star(vec2 p, float n, float life, float secs) {
  p *= n;
  vec2 xy = floor(p);
  float v = h(xy);
  if (v < .743) return 0.;
  vec2 axis = fract(p) - vec2(h(xy + 123.), h(xy - 78.));
  float bright = .15 + .735 * h(xy - vec2(1.));
  float r = .011 + bright * .048;
  float glow = g(length(axis), r);
  float ray =
      (g(axis.y, .008) * g(axis.x, .13) + g(axis.x, .009) * g(axis.y, .117)) * smoothstep(.72, .911, v);
  return (glow + .487 * ray) * (.676 + .332 * sin(secs + v * 38.)) * life * bright;
}
vec3 daylight(vec2 p, float tt, vec3 period, vec2 lens) {
  float u = p.x, y = p.y;
  vec3 skyColor = vec3(0.);
  vec3 c;
  float w = size.z;
  vec2 sky = vec2(.5 + (u - .5) * min(.915, .518 * w), .013 + .881 * y);
  vec3 a = texture(dawn, vec2(sky.x + .032 * sin(tt), .458 * sky.y)).rgb;
  vec3 b = texture(twilight, vec2(sky.x + .032, .032 + sky.y * .94)).rgb;
  float cloud = wind(vec2(.5 + (sky.x - .5) * .86, .054 + y * 1.153), camera.z, vec2(.27, -.028));
  float wisp = wind(vec2(.24 + .57 * u, .18 + .781 * y), camera.z + .28, vec2(.39, .031));
  if (period.x > 0.) {
    c = mix(vec3(.098, .271, .46), vec3(.504, .685, .79), smoothstep(-.05, .464, y));
    c = mix(c, vec3(.997, .83, .692), smoothstep(.371, .622, y));
    c += .419 * (a - .918);
    c += vec3(.926, .894, .812) * g(y - .398, .164) * (.275 * (cloud - .401) + .169 * (wisp - .415));
    c += vec3(.053, .049, .045) * g(y - .544, .025) * (cloud - .386);
    c += vec3(.064, .047, .025) * g(y - .54, .061);
    c += vec3(.041, .046, .058) * g(y - .402, .176);
    skyColor += c * period.x;
  }
  if (period.y > 0.) {
    c = mix(vec3(.092, .09, .17), vec3(.534, .333, .43), smoothstep(.021, .543, y));
    c = mix(c, vec3(.98, .518, .291), smoothstep(.423, .613, y));
    c = mix(c, b, .281);
    c += vec3(1., .725, .581) * g(y - .49, .093) * (.233 * (cloud - .462) + .166 * (wisp - .461));
    c += vec3(.864, .516, .435) * g(y - .536, .032) * (cloud - .451) * .082;
    c += vec3(.143, .104, .063) * g(y - .573, .056);
    skyColor += c * period.y;
  }
  if (period.z > 0.) {
    c = mix(vec3(.013, .025, .088), vec3(.067, .185, .381), smoothstep(-.106, .5, y));
    c = mix(c, vec3(.38, .389, .59), smoothstep(.331, .661, y));
    c += (b - .49) * .058;
    c += vec3(.104, .156, .227) * g(y - .21, .204) * (.411 * cloud + .245 * wisp - .281);
    c += vec3(.521, .662, 1.) * (star(lens, 53., .94, tt * 5.) + star(lens + 3.443, 107., .60, tt * 3.)) *
         (1. - smoothstep(.189, .672, y));
    float arc = y - .41 + .06 * sin(u * 6.3 + tt) + .033 * sin(u * 15. - tt * 2.);
    arc += .014 * (wisp - .49);
    float curtain = smoothstep(-.041, .019, -arc) * g(arc, .089);
    float line = sin((u + y * .083 + .016 * sin(u * 50. + tt * 2.)) * 213. + tt * 3.);
    float swell = .82 + .28 * cos(u * 19. + tt * 2.) + .19 * sin(tt * 3.);
    c += vec3(.041, .204, .163) * (.74 + line * .22 + .17 * sin(u * 117.)) * curtain * swell;
    c += vec3(.06, .095, .148) * g(arc, .087);
    if (state.x < .6 && shutter.w < .75) {
      float narrow = 1. - smoothstep(.66, 1.41, w);
      float shooting = meteor(p, vec2(.989, .105), vec2(.737 - .054 * narrow, .237 - .049 * narrow), (camera.z - .093) / .087);
      shooting += .72 * meteor(p, vec2(.986, .235), vec2(.842, .377) - narrow * vec2(.129, .083), (camera.z - .646) / .067);
      c += vec3(.74, .89, 1.) * shooting * (1. - smoothstep(.0, .6, max(state.x, shutter.w)));
    }
    skyColor += c * period.z;
  }
  return skyColor;
}

// Each layer is a separate perspective plane. Anchor the focal zoom on
// the horizon, so the foreground moves faster than the distant skyline.
vec3 layer(vec3 c, sampler2D f, vec2 uv, float z, float width, float cy, float depth, vec3 period, float lift, float sunX) {
  float D = mix(7.64, 2.834, camera.w);
  if (z + D < .45) return c;
  float zoom = (D / (D + z)) / (7.64 / (7.64 + z));
  if (zoom > 5.25) return c;
  vec2 texels = vec2(textureSize(f, 0));
  float spanX = max(1.064, zoom * width) * max(1., 1.19 / size.z);
  vec2 span = vec2(spanX, spanX * size.z * texels.y / texels.x);
  // The side ridges frame the sunlit pass. Preserve their silhouettes by
  // varying the elevation across the view, independently of the sky color.
  float left = g(uv.x - .108, .132);
  float right = g(uv.x - .901, .126);
  float valley = g(uv.x - .401, .183);
  float terrain = -.063 * left - .086 * right + .033 * valley;
  terrain *= (.29 + .71 * g(depth - .311, .19));
  vec2 offset = vec2(.5, .573 + (cy + terrain - .573) * zoom + lift);
  offset += camera.xy * vec2(.029, .018) * (depth + .04) * min(zoom, 2.);
  // The camera banks right towards the pass, then turns back for moonrise.
  // Distant summits barely move while the near ridges sweep across the lens.
  offset.x += (.31 * state.x - .52 * state.y) * depth * depth * min(zoom, 2.);
  vec2 st = (uv - offset) / span + .5;
  if (st.y < 0.) return c;
  vec4 ridge = texture(f, clamp(st, .0, .999));

  float band = smoothstep(.325, .715, st.y);
  float intensity = (1. - depth) * (1. - depth * .75);
  vec3 ink = mat3(vec3(.017, .057, .097), vec3(.042, .035, .088), vec3(.016, .024, .067)) * period;
  vec3 haze = mat3(vec3(.636, .776, .814), vec3(.892, .511, .455), vec3(.313, .372, .553)) * period;
  vec3 light = mat3(vec3(.885, .871, .829), vec3(1.15, .721, .537), vec3(.438, .569, .863)) * period;
  vec3 rock = mix(ink, haze, intensity);
  rock += light * (ridge.r - .135) * (.295 + .227 * (1. - depth)) * (1. - band);
  rock += light * band * .249 * (1. - depth);
  float glow = g((uv.x - sunX) * size.z, .336) * g(uv.y - .592 - lift, .135);
  rock += period.y * light * glow * .44 * (1. - depth);
  return mix(c, rock, ridge.a * (1. - smoothstep(2.73, 5.25, zoom)));
}

void main() {
  vec2 uv = gl_FragCoord.xy / size.xy;
  uv.y = 1. - uv.y;
  float w = size.z;
  vec2 mouse = camera.xy;
  float tt = camera.z * TAU;
  float k = camera.w;
  float a = state.x;
  float b = state.y;
  float portrait = 1. - smoothstep(.69, 1.19, w);
  float cut1 = shutter.x;
  float cut2 = shutter.y;
  float x = uv.x + shutter.z * (uv.y - .5);
  float whole = shutter.w;
  // At rest the light changes gradually across the same landscape. On
  // interaction the targeted time of day comes into sharper focus.
  float attention = sat(hover.x + hover.y + hover.z);
  float edge = mix(.251, .152, attention);
  edge = mix(edge, .035, smoothstep(.0, .77, whole));
  float dusk = smoothstep(cut1 - edge, cut1 + edge, x);
  float night = smoothstep(cut2 - edge, cut2 + edge, x);
  vec3 period = vec3(1. - dusk, dusk - night, night);
  // The three times of day converge into a continuous orange horizon.
  // As the camera clears the foreground, the shadow rolls in from the left.
  float shadow = smoothstep(.0, 1., b + (1. - 2. * uv.x) * b * (1. - b));
  period = mix(period, vec3(.06, .94, 0.), a);
  period = mix(period, vec3(0., 0., 1.), shadow);
  vec2 p = uv - .002 * mouse;
  // In portrait, frame the sunset below the copy instead of beside it.
  float reframe = .118 * portrait * a * (1. - b);
  p.y += .056 * k + .021 * a - .145 * b - reframe;
  vec2 lens = vec2(w * p.x, p.y);
  vec3 c = daylight(p, tt, period, lens);
  float opening = (1. - a) * (1. - whole);
  float shine = sin(tt - .41);
  float sunX = mix(.385 + .115 * whole, .727 + .066 * portrait, a) + .083 * b;
  float sunY = mix(.571 - .064 * whole - .013 * shine * opening, .492 + .038 * portrait, a);
  vec2 center = vec2(sunX, sunY + .25 * b);
  vec2 v = (p - center) * vec2(w, 1.);
  float dist = length(v);
  float radius = min(.048, w * .073) * (.51 + .196 * whole + .48 * a);
  if (period.y > 0.) {
    vec3 beforeSun = c;
    c += vec3(1., .485, .152) * (.174 + .04 * shine * opening) * g(dist, .245);
    c += vec3(1., .66, .23) * (.243 + .036 * sin(2. * tt) * opening) * g(dist, radius * 2.21);
    c = mix(c, vec3(1.08, .999, .863), 1. - smoothstep(radius, radius + .0014, dist));
    c += vec3(.976, .725, .592) * (.088 + .05 * cos(tt * 2.) * opening) * e(v.y, .003) * e(v.x, .377);
    c = mix(beforeSun, c, smoothstep(.0, .471, period.y));
  }
  if (period.z > 0.) {
    vec3 beforeMoon = c;
    // Leave the crescent in the strip of sky between the guide and its files.
    vec2 point = vec2(.792 - .292 * whole, .218 + .047 * whole + .054 * smoothstep(.66, 1.5, w));
    vec2 rise = vec2(mix(.42, .235, b), .462 - .245 * b);
    rise = mix(rise, vec2(.86, .33 - .235 * b), portrait);
    point = mix(point, rise, a);
    vec2 d = (p - point) * vec2(w, 1.);
    float r = min(.028, w * .041) * (.56 + .251 * whole + .48 * a);
    float moon = 1. - smoothstep(r, r + .001, length(d));
    float dark = 1. - smoothstep(.96 * r, r, length(d + r * vec2(-.34, .14)));
    c = mix(c, vec3(.879, .971, 1.), moon * (1. - .872 * dark));
    c += vec3(.489, .663, 1.) * .314 * g(length(d), r * 1.883);
    c += vec3(.219, .449, 1.) * .138 * g(length(d), .144);
    c = mix(beforeMoon, c, smoothstep(.0, .74, period.z));
  }
  if (period.x > 0.) {
    float d = length((p - vec2(.171 + .231 * whole, .571 - .081 * whole)) * vec2(w, 1.));
    c += period.x * vec3(.958, .751, .442) * .061 * e(d, .214);
  }

  // The horizon stays visible across all three slices of the landscape.
  float lev = -.125 * k - .018 * a + .162 * b - .003 * whole + reframe;
  c = layer(c, L0, uv, 24., 1.1, .614, .03, period, lev, sunX);
  c = layer(c, L1, uv, 16., 1.09, .641, .149, period, lev, sunX);
  c = layer(c, L2, uv, 8.1, 1.09, .664, .27, period, lev, sunX);
  // A moving gap in the clouds lights the back ranges. The closer
  // ridges occlude it, giving the sunbeams a place in the valley.
  if (b < 1. && period.y > .0 && v.y > -.04) {
    float gap = v.x - v.y * (.78 + .76 * cos(tt)) + .098 * sin(tt);
    float shafts = .58 * g(gap, .06) + .31 * g(gap + .086, .015) + .41 * g(gap - .121, .031);
    c += vec3(1., .763, .421) * .14 * shafts * g(v.y - .092, .075) * period.y * (opening + a * (1. - b));
  }
  c = layer(c, L3, uv, 3.78, 1.12, .697, .444, period, lev, sunX);
  float floorY = uv.y - lev;
  if (abs(floorY - .7) < .154) {
    vec2 here = vec2(.13 + .74 * uv.x - .12 * a + .19 * b, (floorY - .7) * 2.24 + .49);
    float fog1 = wind(here, camera.z, vec2(.37, -.087));
    float fog2 = wind(vec2(.86 - .73 * here.x, .957 - .851 * here.y), camera.z + .27, vec2(-.53, .162));
    float band = g(floorY - .703 + .013 * sin(10. * uv.x - tt) + .021 * (fog1 - .51), .037);
    band *= .46 + .73 * g((uv.x - .422) * w, .379);
    vec3 mist = mat3(vec3(.94, .879, .768), vec3(1., .678, .504), vec3(.355, .413, .655)) * period;
    c = mix(c, mist, min(.82, band * (.064 + .451 * fog1 + .414 * fog2)));
  }
  c = layer(c, L4, uv, -1.46, 1.14, .724, .661, period, lev, sunX);
  c = layer(c, L5, uv, -2.96, 1.12, .805, .824, period, lev, sunX);
  c = layer(c, L6, uv, -4.16, 1.15, .892, .981, period, lev, sunX);
  c *= 1. - smoothstep(.632, 1.08, uv.y) * .533;

  // Atmospheric exposure and the luminous seams between adjacent skies.
  float join = min(abs(x - cut1), abs(x - cut2)) * w;
  float selected = dot(period, hover);
  c *= 1. - .134 * (attention - selected) + .055 * selected;
  c += vec3(.641, .697, .782) * e(join, .0011) * .067 * attention;
  c *= 1. - .223 * smoothstep(.265, .715, length(uv - .5));
  c += vec3(.16, .21, .28) * g(join, .022) * g(whole - .43, .165);
  c += .019 * (h(gl_FragCoord.xy) - .5);
  frag = vec4(c, 1.);
}
