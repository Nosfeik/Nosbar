//! The transitions as fragment shaders: the same text as the extension's
//! (`gnome/nosbar@nosfeik/modulos/fondo.js`), so both desktops draw the same.
//! What changes in one changes in the other, and in the preview of the
//! settings (`views/entrance.rs`); a test compares them.
//!
//! `p` is how far it is, with its curve; `uv` goes from 0 to 1; `tam` is the
//! monitor in logical pixels. The rest is documented there.

use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Sine,
    Smooth,
    Linear,
}

impl Curve {
    pub fn at(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Sine => (1.0 - (PI * t).cos()) / 2.0,
            Self::Smooth if t < 0.5 => 4.0 * t.powi(3),
            Self::Smooth => 1.0 - (2.0 - 2.0 * t).powi(3) / 2.0,
            Self::Linear => t,
        }
    }
}

/// One of them: its name in the settings, its curve and `entra`.
pub struct Kind {
    pub name: &'static str,
    pub curve: Curve,
    light: &'static str,
}

pub fn kind(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.name == name)
}

pub const VERTEX: &str = "#version 300 es
void main() {
    gl_Position = vec4(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0, 0.0, 1.0);
}
";

impl Kind {
    pub fn fragment(&self) -> String {
        format!("{HEAD}{COMMON}{}{MAIN}", self.light)
    }
}

/// `px`: the buffer in its own pixels. Its first row is the top one, as in
/// the pictures.
const HEAD: &str = "#version 300 es
precision highp float;
precision highp int;
uniform sampler2D antes, despues;
uniform vec2 px, tam, dir, centro;
uniform float p, semilla;
out vec4 color;
vec3 viejo(vec2 uv) { return texture(antes, uv).rgb; }
vec3 nuevo(vec2 uv) { return texture(despues, uv).rgb; }
";

const MAIN: &str = "
void main() { color = vec4(entra(gl_FragCoord.xy / px), 1.0); }
";

const COMMON: &str = "float avance(vec2 uv) { return dot(uv - 0.5, dir) + 0.5; }
float pasa(float t, float orilla) { return smoothstep(0.0, 1.0, (p * (1.0 + orilla) - t) / orilla); }
float azar(vec2 c) {
    vec3 q = fract(vec3(c.xyx) * 0.1031 + semilla);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}
";

pub const KINDS: [Kind; 9] = [
    Kind {
        name: "fade",
        curve: Curve::Sine,
        light: "
vec3 entra(vec2 uv) { return mix(viejo(uv), nuevo(uv), p); }",
    },
    Kind {
        name: "wipe",
        curve: Curve::Smooth,
        light: "
vec3 entra(vec2 uv) { return mix(viejo(uv), nuevo(uv), pasa(avance(uv), 0.16)); }",
    },
    Kind {
        name: "wave",
        curve: Curve::Smooth,
        light: "
vec3 entra(vec2 uv) {
    float a = avance(uv), b = dot(uv - 0.5, vec2(-dir.y, dir.x));
    a += 0.05 * sin(b * 8.0 + p * 6.0) + 0.012 * sin(b * 19.0 - p * 9.0);
    return mix(viejo(uv), nuevo(uv), pasa(mix(0.062, 0.938, a), 0.05));
}",
    },
    Kind {
        name: "circle",
        curve: Curve::Smooth,
        light: "
vec3 entra(vec2 uv) {
    float cerca = length(max(max(-centro, centro - tam), 0.0));
    float lejos = length(max(abs(centro), abs(centro - tam)));
    float t = (distance(uv * tam, centro) - cerca) / (lejos - cerca);
    return mix(viejo(uv), nuevo(uv), pasa(t, 0.09));
}",
    },
    Kind {
        name: "slide",
        curve: Curve::Smooth,
        light: "
vec3 entra(vec2 uv) {
    float a = avance(uv), largo = abs(dot(tam, dir));
    vec3 atras = viejo(uv - dir * p * 0.3);
    atras *= 1.0 - 0.45 * exp(-max(a - p, 0.0) * largo / 90.0) * min(1.0, (1.0 - p) * 8.0) * min(1.0, p * 8.0);
    return mix(atras, nuevo(uv + dir * (1.0 - p)), clamp(p * (largo + 1.0) - a * largo, 0.0, 1.0));
}",
    },
    Kind {
        name: "blinds",
        curve: Curve::Smooth,
        light: "
vec3 entra(vec2 uv) {
    float a = clamp(avance(uv), 0.0, 0.9999) * 12.0;
    float q = clamp(p * 1.7 - 0.7 * floor(a) / 11.0, 0.0, 1.0);
    return mix(viejo(uv), nuevo(uv), smoothstep(0.0, 1.0, (q * 1.3 - fract(a)) / 0.3));
}",
    },
    Kind {
        name: "pixels",
        curve: Curve::Linear,
        light: "
vec3 cuadro(vec2 uv, float lado, bool es_nuevo) {
    if (lado < 1.5)
        return es_nuevo ? nuevo(uv) : viejo(uv);
    vec2 c = floor((uv * tam - centro) / lado) * lado + centro;
    vec3 s = vec3(0.0);
    for (int i = 0; i < 4; i++) {
        vec2 m = (c + lado * (vec2(mod(float(i), 2.0), floor(float(i) / 2.0)) * 0.5 + 0.25)) / tam;
        s += es_nuevo ? nuevo(m) : viejo(m);
    }
    return s * 0.25;
}
vec3 entra(vec2 uv) {
    float nivel = 6.0 * smoothstep(0.0, 0.42, p) * (1.0 - smoothstep(0.58, 1.0, p));
    float lado = exp2(floor(nivel));
    bool ya = p > 0.34 + 0.32 * azar(floor((uv * tam - centro) / 64.0));
    return mix(cuadro(uv, lado, ya), cuadro(uv, lado * 2.0, ya), fract(nivel));
}",
    },
    Kind {
        name: "dissolve",
        curve: Curve::Sine,
        light: "
float ruido(vec2 x) {
    vec2 i = floor(x), f = fract(x);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(azar(i), azar(i + vec2(1.0, 0.0)), f.x),
               mix(azar(i + vec2(0.0, 1.0)), azar(i + vec2(1.0, 1.0)), f.x), f.y);
}
vec3 entra(vec2 uv) {
    vec2 x = uv * tam / tam.y * 2.6;
    float n = 0.55 * ruido(x) + 0.27 * ruido(x * 2.1 + 7.0) + 0.18 * ruido(x * 4.3 + 19.0);
    return mix(viejo(uv), nuevo(uv), pasa(clamp((n - 0.2) / 0.6, 0.0, 1.0), 0.3));
}",
    },
    Kind {
        name: "zoom",
        curve: Curve::Smooth,
        light: "
vec2 lejos(vec2 uv, float escala) { return 1.0 - abs(1.0 - abs(0.5 + (uv - 0.5) / escala)); }
vec3 entra(vec2 uv) {
    float m = smoothstep(0.2, 0.75, p), barrido = 0.14 * p * (1.0 - p), al_azar = azar(uv * tam) - 0.5;
    vec3 a = vec3(0.0), b = vec3(0.0);
    for (int i = 0; i < 6; i++) {
        float e = 1.0 + barrido * ((float(i) + al_azar) / 2.5 - 1.0);
        a += viejo(lejos(uv, (1.0 + 0.5 * p) * e));
        b += nuevo(lejos(uv, (0.75 + 0.25 * p) * e));
    }
    return mix(a, b, m) / 6.0;
}",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn squeezed(s: &str) -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn they_are_the_extension_s() {
        let js = include_str!("../../../../../gnome/nosbar@nosfeik/modulos/fondo.js");
        let js = squeezed(js);
        assert!(js.contains(&squeezed(COMMON)), "what they share");
        for k in &KINDS {
            let curve = match k.curve {
                Curve::Sine => "seno",
                Curve::Smooth => "suave",
                Curve::Linear => "t => t",
            };
            let theirs = format!("{}: {{curva: {curve}, luz: ` {}`}}", k.name, squeezed(k.light));
            assert!(js.contains(&theirs), "{} is not the same there", k.name);
        }
        assert_eq!(js.matches("{curva: ").count(), KINDS.len());
    }

    #[test]
    fn every_one_of_the_settings_is_here() {
        let named: Vec<_> = crate::settings::WALL_TRANSITIONS.iter().filter(|n| !["random", "none"].contains(n)).collect();
        assert_eq!(named.len(), KINDS.len());
        assert!(named.iter().all(|n| kind(n).is_some()));
        assert!(kind("random").is_none() && kind("none").is_none());
    }

    #[test]
    fn the_curves_go_from_nothing_to_all() {
        for c in [Curve::Sine, Curve::Smooth, Curve::Linear] {
            assert!(c.at(0.0).abs() < 1e-9 && (c.at(1.0) - 1.0).abs() < 1e-9 && (c.at(0.5) - 0.5).abs() < 1e-9);
            assert_eq!((c.at(-3.0), c.at(9.0)), (c.at(0.0), c.at(1.0)));
            assert!((1..=100).all(|i| c.at(i as f64 / 100.0) >= c.at((i - 1) as f64 / 100.0)), "{c:?} goes back");
        }
    }
}
